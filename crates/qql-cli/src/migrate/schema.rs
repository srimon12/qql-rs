//! Target schema construction: overrides, bulk-load handshake, and DDL apply.

use std::collections::HashMap;
use std::error::Error;
use std::time::Duration;

use qql::backend::CollectionInfo;
use qql::executor::{Executor, OnError};
use qql_core::ast::ShardKey;
use qql_plan::{
    BinaryQuantization, ProductQuantization, QuantizationConfig, ScalarQuantization,
    TurboQuantization,
};
use serde_json::Value;

use super::discover::create_shard_key_sql;
use super::errors::{Class, classify, classify_message};
use super::options::{MigrateOptions, MigratePlan, PlannedIndex, QuantizeKind, QuantizeSpec};
use crate::dump::{format_ident, generate_create_statement, generate_index_statements};

pub use crate::bulk::{restore_optimizers_statement, suppress_indexing};

/// Standalone Qdrant rejects `CreateShardKey` but the RPC can stall the ingest
/// pipeline; fail closed well before that.
const SHARD_KEY_RPC_TIMEOUT: Duration = Duration::from_secs(15);
const PROBE_SHARD_KEY: &str = "__qql_migrate_probe__";

/// Apply reshard / quantize / custom-sharding overrides onto a cloned schema.
pub fn apply_overrides(info: &mut CollectionInfo, opts: &MigrateOptions) {
    if let Some(n) = opts.shard_number {
        info.schema.params.shard_number = Some(n);
    }
    if let Some(r) = opts.replication_factor {
        info.schema.params.replication_factor = Some(r);
    }
    if let Some(method) = opts.sharding_method {
        info.schema.params.sharding_method = Some(method.as_str().into());
    } else if opts.uses_custom_sharding() {
        info.schema.params.sharding_method = Some("custom".into());
    }
    if let Some(ref spec) = opts.quantize {
        let q = quantize_config(spec);
        let q_value = serde_json::to_value(&q).unwrap_or(Value::Null);
        info.schema.quantization = Some(q);
        for vector in &mut info.schema.vectors {
            vector.quantization = Some(q_value.clone());
        }
    }
}

/// Typed quantization config for a migrate `--quantize` override.
pub fn quantize_config(spec: &QuantizeSpec) -> QuantizationConfig {
    let always_ram = Some(spec.always_ram);
    match spec.kind {
        QuantizeKind::Scalar => QuantizationConfig::Scalar {
            scalar: ScalarQuantization {
                qtype: "int8".into(),
                quantile: Some(spec.quantile),
                always_ram,
                memory: None,
            },
        },
        QuantizeKind::Binary => QuantizationConfig::Binary {
            binary: BinaryQuantization {
                always_ram,
                encoding: Some(spec.encoding.as_str().into()),
                query_encoding: None,
                memory: None,
            },
        },
        QuantizeKind::Product => QuantizationConfig::Product {
            product: ProductQuantization {
                compression: spec.compression.as_str().into(),
                always_ram,
                memory: None,
            },
        },
        QuantizeKind::Turbo => QuantizationConfig::Turbo {
            turbo: TurboQuantization {
                bits: Some(spec.bits.as_label().into()),
                always_ram,
                memory: None,
            },
        },
    }
}

/// Build the declarative target plan from source info + overrides.
///
/// `--dry-run` prints exactly this plan and [`prepare_target`] executes exactly
/// this plan, so the two cannot drift.
pub fn build_plan(info: &CollectionInfo, opts: &MigrateOptions) -> MigratePlan {
    let mut info = info.clone();
    apply_overrides(&mut info, opts);
    let original_indexing_threshold = info
        .schema
        .optimizers
        .as_ref()
        .and_then(|optimizers| optimizers.indexing_threshold);
    if opts.fast_bulk {
        suppress_indexing(&mut info, opts.bulk_indexing_threshold);
    }
    let create = generate_create_statement(&opts.target_collection, &info);
    let mut indexes: Vec<PlannedIndex> = info
        .schema
        .payload_indexes
        .iter()
        .flat_map(|spec| {
            let tenant = spec.is_tenant == Some(true)
                || spec.params.get("is_tenant") == Some(&Value::Bool(true));
            generate_index_statements(&opts.target_collection, std::slice::from_ref(spec))
                .into_iter()
                .map(move |statement| PlannedIndex {
                    field: spec.field.clone(),
                    statement,
                    tenant,
                })
        })
        .collect();
    if let Some(field) = opts.shard_key_field.as_deref() {
        promote_tenant_index(&mut indexes, &opts.target_collection, field);
    }
    indexes.sort_by(|a, b| a.statement.cmp(&b.statement));
    let shard_keys = opts
        .shard_key
        .as_deref()
        .map(|key| {
            create_shard_key_sql(
                &opts.target_collection,
                &super::options::parse_shard_key_literal(key),
            )
        })
        .into_iter()
        .collect();
    let restore_optimizers = opts.fast_bulk.then(|| {
        restore_optimizers_statement(&opts.target_collection, original_indexing_threshold)
    });
    MigratePlan {
        create,
        indexes,
        shard_keys,
        restore_optimizers,
        original_indexing_threshold,
    }
}

/// Apply `plan` to the target: collection, payload indexes, shard keys.
///
/// Idempotent across resumes. An index already present on the target is
/// skipped unless the plan upgrades it to `is_tenant`, the same statement
/// `--dry-run` lists.
pub async fn prepare_target(
    target: &Executor,
    plan: &MigratePlan,
    opts: &MigrateOptions,
) -> Result<(), Box<dyn Error>> {
    let ops = target.ops();
    let exists = ops.collection_exists(&opts.target_collection).await?;
    if opts.recreate && exists {
        run_sql(
            target,
            &format!("DROP COLLECTION {};", format_ident(&opts.target_collection)),
        )
        .await?;
    }
    if opts.recreate || !exists {
        run_sql(target, &format!("{};", plan.create)).await?;
    }

    let target_info = ops.get_collection_info(&opts.target_collection).await?;
    if opts.uses_custom_sharding() {
        let method = target_info
            .schema
            .params
            .sharding_method
            .as_deref()
            .unwrap_or("auto");
        if !method.eq_ignore_ascii_case("custom") {
            return Err(format!(
                "target collection '{}' must use sharding_method = 'custom' when a shard key is configured (got '{method}')",
                opts.target_collection
            )
            .into());
        }
        // Empty discovery still probes so standalone fails in schema, not ingest.
        if plan.shard_keys.is_empty() {
            probe_custom_sharding(target, &opts.target_collection).await?;
        }
    }

    let existing: HashMap<&str, bool> = target_info
        .schema
        .payload_indexes
        .iter()
        .map(|idx| {
            let tenant = idx.is_tenant == Some(true)
                || idx.params.get("is_tenant") == Some(&Value::Bool(true));
            (idx.field.as_str(), tenant)
        })
        .collect();
    for index in &plan.indexes {
        if index_needs_apply(index, existing.get(index.field.as_str()).copied()) {
            run_sql(target, &format!("{};", index.statement)).await?;
        }
    }

    for stmt in &plan.shard_keys {
        ensure_shard_key(target, stmt).await?;
    }
    Ok(())
}

/// Whether a planned index must run given the target's current index on
/// that field (`None` = not indexed, `Some(is_tenant)` otherwise).
pub(crate) fn index_needs_apply(index: &PlannedIndex, existing: Option<bool>) -> bool {
    match existing {
        None => true,
        Some(existing_tenant) => index.tenant && !existing_tenant,
    }
}

/// Create a custom shard key, treating "already exists" as success.
pub async fn ensure_shard_key(target: &Executor, stmt: &str) -> Result<(), Box<dyn Error>> {
    let sql = if stmt.trim_end().ends_with(';') {
        stmt.to_string()
    } else {
        format!("{};", stmt)
    };
    let result = match tokio::time::timeout(
        SHARD_KEY_RPC_TIMEOUT,
        target.execute(&sql, OnError::Stop),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => {
            return Err(format!(
                "CREATE SHARD KEY timed out after {}s; {}",
                SHARD_KEY_RPC_TIMEOUT.as_secs(),
                CUSTOM_SHARD_KEY_HINT
            )
            .into());
        }
    };
    match result {
        Ok(report) if report.ok => Ok(()),
        Ok(report) => {
            let msg = report
                .results
                .iter()
                .find(|r| !r.ok)
                .map(|r| r.message.as_str())
                .unwrap_or("CREATE SHARD KEY failed");
            match classify_message(msg) {
                Class::AlreadyExists => Ok(()),
                Class::ShardKeyUnsupported => Err(CUSTOM_SHARD_KEY_HINT.into()),
                _ => Err(msg.into()),
            }
        }
        Err(err) => match classify(&err) {
            Class::AlreadyExists => Ok(()),
            Class::ShardKeyUnsupported => Err(CUSTOM_SHARD_KEY_HINT.into()),
            _ => Err(err.into()),
        },
    }
}

const CUSTOM_SHARD_KEY_HINT: &str = "custom shard keys require Qdrant distributed mode; \
     this target is standalone. Remove --shard-key / --shard-key-field, \
     or point --target-url at a clustered Qdrant";

/// True when the backend cannot create custom shard keys (standalone Qdrant).
#[cfg(test)]
pub(crate) fn shard_key_backend_unsupported(msg: &str) -> bool {
    classify_message(msg) == Class::ShardKeyUnsupported
}

#[cfg(test)]
pub(crate) fn map_shard_key_error(msg: &str) -> String {
    if shard_key_backend_unsupported(msg) {
        CUSTOM_SHARD_KEY_HINT.to_string()
    } else {
        msg.to_string()
    }
}

async fn probe_custom_sharding(target: &Executor, collection: &str) -> Result<(), Box<dyn Error>> {
    let probe = ShardKey::Keyword(PROBE_SHARD_KEY.into());
    ensure_shard_key(target, &create_shard_key_sql(collection, &probe)).await?;
    let drop = format!(
        "DROP SHARD KEY {probe} ON COLLECTION {};",
        format_ident(collection)
    );
    let _ = run_sql(target, &drop).await;
    Ok(())
}

/// Restore optimizer indexing after ingest.
pub async fn restore_optimizers(
    target: &Executor,
    collection: &str,
    original: Option<u64>,
) -> Result<(), Box<dyn Error>> {
    let sql = format!("{};", restore_optimizers_statement(collection, original));
    run_sql(target, &sql).await
}

pub(crate) async fn run_sql(exec: &Executor, sql: &str) -> Result<(), Box<dyn Error>> {
    let report = exec.execute(sql, OnError::Stop).await?;
    if report.ok {
        return Ok(());
    }
    let msg = report
        .results
        .iter()
        .find(|r| !r.ok)
        .map(|r| r.message.clone())
        .unwrap_or_else(|| format!("statement failed: {sql}"));
    Err(msg.into())
}

fn tenant_index_statement(collection: &str, field: &str) -> String {
    format!(
        "CREATE INDEX ON COLLECTION {} FOR {} TYPE keyword WITH (is_tenant = true)",
        format_ident(collection),
        format_ident(field)
    )
}

fn promote_tenant_index(indexes: &mut Vec<PlannedIndex>, collection: &str, field: &str) {
    if let Some(existing) = indexes.iter_mut().find(|idx| idx.field == field) {
        if !existing.tenant {
            existing.statement = if existing.statement.contains("is_tenant = false") {
                existing
                    .statement
                    .replacen("is_tenant = false", "is_tenant = true", 1)
            } else if existing.statement.contains(" WITH (") {
                existing
                    .statement
                    .replacen(" WITH (", " WITH (is_tenant = true, ", 1)
            } else {
                format!("{} WITH (is_tenant = true)", existing.statement)
            };
            existing.tenant = true;
        }
    } else {
        indexes.push(PlannedIndex {
            field: field.to_string(),
            statement: tenant_index_statement(collection, field),
            tenant: true,
        });
    }
}
