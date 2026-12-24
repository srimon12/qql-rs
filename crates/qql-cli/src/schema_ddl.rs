//! Collection metadata → canonical QQL DDL, built through the AST.
//!
//! `qql dump` and `qql migrate` both rebuild `CREATE COLLECTION` /
//! `CREATE INDEX` from a source [`CollectionSchema`]. The pipeline is:
//!
//! ```text
//! CollectionSchema (typed qql_plan configs)
//!   -> OpenAPI CreateCollection / CreateFieldIndex body (serde of the same types)
//!   -> qql_convert fail-closed decoder -> qql_core::ast::{CreateCollectionStmt, CreateIndexStmt}
//!   -> qql_core::fmt::format_stmt (the `qql fmt` emitter)
//! ```
//!
//! so dumps and migrate plans re-parse byte-stably and every option the
//! converter knows (Qdrant 1.20.3 / QQL 1.9) round-trips. Anything QQL cannot
//! express exactly — an unknown or missing distance, an unknown index type,
//! tokenizer, stemmer language, or config key — is an error, never a guessed
//! default.

use std::error::Error;

use qql::backend::{CollectionSchema, PayloadIndexSpec, SparseVectorSpec, VectorSpec};
use qql_core::ast::{CreateCollectionStmt, CreateIndexStmt, Stmt};
use qql_core::fmt::format_stmt;
use qql_plan::{HnswConfig, OptimizersConfig};
use serde::Serialize;
use serde_json::{Map, Value};

type DdlResult<T> = Result<T, Box<dyn Error>>;

/// `CREATE COLLECTION` AST for `schema` under `collection`.
pub(crate) fn create_collection_ast(
    collection: &str,
    schema: &CollectionSchema,
) -> DdlResult<CreateCollectionStmt> {
    let body = create_collection_body(schema)
        .map_err(|err| format!("cannot emit CREATE COLLECTION for '{collection}': {err}"))?;
    qql_convert::create_collection_stmt(collection, &body)
        .map_err(|err| format!("cannot emit CREATE COLLECTION for '{collection}': {err}").into())
}

/// Canonical `CREATE COLLECTION` text (no trailing `;`).
pub(crate) fn create_collection_sql(
    collection: &str,
    schema: &CollectionSchema,
) -> DdlResult<String> {
    let stmt = create_collection_ast(collection, schema)?;
    Ok(format_stmt(&Stmt::CreateCollection(Box::new(stmt))))
}

/// `CREATE INDEX` AST for one payload index.
pub(crate) fn create_index_ast(
    collection: &str,
    index: &PayloadIndexSpec,
) -> DdlResult<CreateIndexStmt> {
    let field = &index.field;
    let body = create_index_body(index)
        .map_err(|err| format!("cannot emit CREATE INDEX for '{collection}.{field}': {err}"))?;
    qql_convert::create_index_stmt(collection, &body)
        .map_err(|err| format!("cannot emit CREATE INDEX for '{collection}.{field}': {err}").into())
}

/// Canonical `CREATE INDEX` text (no trailing `;`) for one payload index.
pub(crate) fn create_index_sql(collection: &str, index: &PayloadIndexSpec) -> DdlResult<String> {
    let stmt = create_index_ast(collection, index)?;
    Ok(format_stmt(&Stmt::CreateIndex(Box::new(stmt))))
}

/// Canonical `CREATE INDEX` statements, ordered by field.
pub(crate) fn create_index_sqls(
    collection: &str,
    indexes: &[PayloadIndexSpec],
) -> DdlResult<Vec<String>> {
    let mut sorted: Vec<&PayloadIndexSpec> = indexes.iter().collect();
    sorted.sort_by(|a, b| a.field.cmp(&b.field));
    sorted
        .into_iter()
        .map(|index| create_index_sql(collection, index))
        .collect()
}

/// Whether the index is (or will be) a tenant index.
pub(crate) fn is_tenant_index(index: &PayloadIndexSpec) -> bool {
    index.is_tenant == Some(true) || index.params.get("is_tenant") == Some(&Value::Bool(true))
}

/// Make `field` a tenant index on the typed schema: upgrade an existing index
/// in place or add a `keyword` tenant index.
pub(crate) fn promote_tenant_index(schema: &mut CollectionSchema, field: &str) {
    match schema
        .payload_indexes
        .iter_mut()
        .find(|index| index.field == field)
    {
        Some(index) => {
            index.is_tenant = Some(true);
            index.params.insert("is_tenant".into(), Value::Bool(true));
        }
        None => {
            let mut params = Map::new();
            params.insert("is_tenant".into(), Value::Bool(true));
            schema.payload_indexes.push(PayloadIndexSpec {
                field: field.to_string(),
                data_type: "keyword".into(),
                params,
                is_tenant: Some(true),
            });
            schema.payload_indexes.sort_by(|a, b| a.field.cmp(&b.field));
        }
    }
}

// ── OpenAPI body projection ─────────────────────────────────────

/// OpenAPI `CreateCollection` body for `schema`.
fn create_collection_body(schema: &CollectionSchema) -> DdlResult<Value> {
    let mut body = Map::new();
    match schema.vectors.as_slice() {
        [] => {}
        [single] if single.name.is_none() => {
            body.insert("vectors".into(), vector_params(single)?);
        }
        many => {
            let mut named = Map::new();
            for vector in many {
                let name = vector
                    .name
                    .clone()
                    .ok_or("an unnamed vector cannot be mixed with named vectors")?;
                named.insert(name, vector_params(vector)?);
            }
            body.insert("vectors".into(), Value::Object(named));
        }
    }
    if !schema.sparse_vectors.is_empty() {
        let mut sparse = Map::new();
        for vector in &schema.sparse_vectors {
            sparse.insert(vector.name.clone(), sparse_vector_params(vector)?);
        }
        body.insert("sparse_vectors".into(), Value::Object(sparse));
    }

    let params = &schema.params;
    insert_opt(&mut body, "shard_number", params.shard_number)?;
    insert_opt(
        &mut body,
        "sharding_method",
        params.sharding_method.as_ref(),
    )?;
    insert_opt(&mut body, "replication_factor", params.replication_factor)?;
    insert_opt(
        &mut body,
        "write_consistency_factor",
        params.write_consistency_factor,
    )?;
    insert_opt(&mut body, "read_fan_out_factor", params.read_fan_out_factor)?;
    insert_opt(
        &mut body,
        "read_fan_out_delay_ms",
        params.read_fan_out_delay_ms,
    )?;
    if let Some(strategy) = params.rescoring_strategy.as_deref() {
        body.insert(
            "rescoring_strategy".into(),
            Value::String(strategy.to_string()),
        );
    }
    insert_opt(&mut body, "on_disk_payload", params.on_disk_payload)?;
    if let Some(memory) = &params.payload_memory {
        body.insert("payload".into(), memory_object(memory));
    }
    if let Some(memory) = &params.id_tracker_memory {
        body.insert("id_tracker".into(), memory_object(memory));
    }

    insert_opt(
        &mut body,
        "hnsw_config",
        schema.hnsw.as_ref().map(without_auto_zero_hnsw).as_ref(),
    )?;
    insert_opt(
        &mut body,
        "optimizers_config",
        schema
            .optimizers
            .as_ref()
            .map(without_auto_zero_optimizers)
            .as_ref(),
    )?;
    insert_opt(
        &mut body,
        "quantization_config",
        schema.quantization.as_ref(),
    )?;
    insert_opt(&mut body, "wal_config", schema.wal.as_ref())?;
    insert_opt(&mut body, "strict_mode_config", schema.strict_mode.as_ref())?;
    if let Some(metadata) = schema.metadata.as_ref().filter(|m| !m.is_empty()) {
        body.insert("metadata".into(), Value::Object(metadata.clone()));
    }
    Ok(Value::Object(body))
}

/// OpenAPI `VectorParams` for one dense vector.
fn vector_params(vector: &VectorSpec) -> DdlResult<Value> {
    let label = vector.name.as_deref().unwrap_or("<unnamed>");
    if vector.distance.trim().is_empty() {
        return Err(format!(
            "vector '{label}' has no distance metric in the source collection info"
        )
        .into());
    }
    let mut params = Map::new();
    params.insert("size".into(), Value::from(vector.size));
    params.insert("distance".into(), Value::String(vector.distance.clone()));
    insert_opt(
        &mut params,
        "hnsw_config",
        vector.hnsw.as_ref().map(without_auto_zero_hnsw).as_ref(),
    )?;
    insert_opt(
        &mut params,
        "quantization_config",
        vector.quantization.as_ref(),
    )?;
    if let Some(multivector) = vector.multivector.as_ref().filter(|m| !m.is_empty()) {
        params.insert(
            "multivector_config".into(),
            Value::Object(multivector.clone()),
        );
    }
    insert_opt(&mut params, "on_disk", vector.on_disk)?;
    // `default` is the proto's "unset" datatype, not a storage choice.
    insert_opt(
        &mut params,
        "datatype",
        vector
            .datatype
            .as_ref()
            .filter(|dt| !dt.eq_ignore_ascii_case("default")),
    )?;
    insert_opt(&mut params, "memory", vector.memory.as_ref())?;
    Ok(Value::Object(params))
}

/// OpenAPI `SparseVectorParams` for one sparse vector.
fn sparse_vector_params(vector: &SparseVectorSpec) -> DdlResult<Value> {
    let mut params = Map::new();
    insert_opt(&mut params, "index", vector.index.as_ref())?;
    insert_opt(&mut params, "modifier", vector.modifier.as_ref())?;
    Ok(Value::Object(params))
}

/// OpenAPI `CreateFieldIndex` body for one payload index.
fn create_index_body(index: &PayloadIndexSpec) -> DdlResult<Value> {
    if index.data_type.trim().is_empty() {
        return Err("payload index has no data type in the source collection info".into());
    }
    let mut schema = Map::new();
    schema.insert("type".into(), Value::String(index.data_type.clone()));
    for (key, value) in &index.params {
        if key != "type" && !value.is_null() {
            schema.insert(key.clone(), value.clone());
        }
    }
    if let Some(tenant) = index.is_tenant {
        schema.entry("is_tenant").or_insert(Value::Bool(tenant));
    }
    let mut body = Map::new();
    body.insert("field_name".into(), Value::String(index.field.clone()));
    body.insert("field_schema".into(), Value::Object(schema));
    Ok(Value::Object(body))
}

/// `{"memory": …}` storage section.
fn memory_object(memory: &str) -> Value {
    let mut section = Map::new();
    section.insert("memory".into(), Value::String(memory.to_string()));
    Value::Object(section)
}

/// Insert a serialized value unless it is absent or an empty object.
fn insert_opt<T: Serialize>(
    target: &mut Map<String, Value>,
    key: &str,
    value: Option<T>,
) -> DdlResult<()> {
    let Some(value) = value else {
        return Ok(());
    };
    let value = serde_json::to_value(value)?;
    let empty = match &value {
        Value::Null => true,
        Value::Object(map) => map.is_empty(),
        _ => false,
    };
    if !empty {
        target.insert(key.to_string(), value);
    }
    Ok(())
}

/// Qdrant reports `0` for "auto" on keys QQL only accepts as positive.
fn positive(value: Option<u64>) -> Option<u64> {
    value.filter(|v| *v > 0)
}

fn without_auto_zero_hnsw(config: &HnswConfig) -> HnswConfig {
    HnswConfig {
        ef_construct: positive(config.ef_construct),
        max_indexing_threads: positive(config.max_indexing_threads),
        payload_m: positive(config.payload_m),
        ..config.clone()
    }
}

fn without_auto_zero_optimizers(config: &OptimizersConfig) -> OptimizersConfig {
    OptimizersConfig {
        vacuum_min_vector_number: positive(config.vacuum_min_vector_number),
        default_segment_number: positive(config.default_segment_number),
        max_segment_size: positive(config.max_segment_size),
        flush_interval_sec: positive(config.flush_interval_sec),
        ..config.clone()
    }
}
