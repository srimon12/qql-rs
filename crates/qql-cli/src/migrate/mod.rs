//! Cluster-to-cluster collection migrator.
//!
//! Copies **schema + points** (not RocksDB snapshots), so the target can be
//! any Qdrant minor version, any shard count, and any quantization config.
//!
//! End-to-end demo (berlin, sharded): `examples/migrate/berlin_shard_migration.py`,
//! run from the workspace root. It drives the `qql` CLI through create, ingest,
//! migrate, verify, and a sharded dump round-trip.
//!
//! Protocol (Qdrant bulk-load guidance):
//! 1. `CREATE COLLECTION` with optional in-flight overrides
//! 2. `CREATE INDEX` before points (filterable HNSW links)
//! 3. `CREATE SHARD KEY` for every discovered key (FACET, then payload scroll)
//! 4. Suppress `indexing_threshold` during ingest
//! 5. Stream scroll → `:rows` upsert with an atomic checkpoint
//! 6. Restore optimizer threshold and verify exact counts

mod checkpoint;
mod cutover;
pub(crate) mod discover;
mod errors;
pub(crate) mod filter;
mod options;
pub(crate) mod pacer;
mod pipeline;
pub(crate) mod retry;
mod schema;
mod verify;

#[cfg(test)]
pub(crate) mod mem_fake;
#[cfg(test)]
mod tests;

use std::error::Error;
use std::future::Future;

use qql::executor::Executor;

use checkpoint::Phase;
use options::MigratePlan;
use schema::build_plan;

pub use checkpoint::default_path as default_checkpoint_path;
pub(crate) use checkpoint::{sync_dir, write_atomic};
pub(crate) use options::parse_shard_key_literal;
pub use options::{
    BinaryEncoding, DEFAULT_BATCH_DELAY_MS, DEFAULT_BATCH_SIZE, DEFAULT_BULK_INDEXING_THRESHOLD,
    DEFAULT_WORKERS, EndpointId, MigrateOptions, MigrateProgress, MigrateStats, MissingShardKey,
    ProductCompression, QuantizeKind, QuantizeSpec, ShardingMethod, TurboBits,
};

/// Fail closed for an edge → edge migration before any executor is built.
///
/// A qql-edge "collection" is a local directory, not a server; `migrate` is a
/// client-server copy pipeline. Publish edge data to a remote target
/// (`--target-url`) and seed other devices from a remote shard snapshot
/// (`qql edge bootstrap`) instead. Continuous sync is intentionally not
/// provided — the documented pattern is dual-write plus partial snapshots
/// (see the edge synchronization guide).
pub fn validate_endpoints(source_edge: bool, target_edge: bool) -> Result<(), String> {
    if source_edge && target_edge {
        return Err(
            "edge → edge migration is not supported: a qql-edge collection is a local \
             directory, not a server. Publish to a remote Qdrant with `migrate \
             --target-url <url>` (edge source), then seed the second device with \
             `qql edge bootstrap --from <url>`. Continuous sync uses the documented \
             dual-shard / dual-write pattern."
                .to_string(),
        );
    }
    Ok(())
}

/// Run a collection migration from `source` to `target`.
pub async fn migrate_collection(
    source: &Executor,
    target: &Executor,
    opts: MigrateOptions,
    progress: Option<&(dyn Fn(MigrateProgress) + Sync)>,
) -> Result<MigrateStats, Box<dyn Error>> {
    validate_options(&opts)?;
    run(source, target, &opts, progress).await
}

/// Run one phase, cancelling it on Ctrl+C. Phases only persist progress at
/// checkpointed boundaries, so a cancelled phase resumes cleanly. Ingest has
/// its own handler (it must restore the optimizer threshold first) and the
/// optimizer restore itself is never cancelled.
async fn interruptible<T>(
    phase: Phase,
    fut: impl Future<Output = Result<T, Box<dyn Error>>>,
) -> Result<T, Box<dyn Error>> {
    tokio::select! {
        result = fut => result,
        _ = tokio::signal::ctrl_c() => Err(format!(
            "migration interrupted (Ctrl+C) during {}; progress is checkpointed, resume with the same command",
            phase.as_str()
        )
        .into()),
    }
}

async fn run(
    source: &Executor,
    target: &Executor,
    opts: &MigrateOptions,
    progress: Option<&(dyn Fn(MigrateProgress) + Sync)>,
) -> Result<MigrateStats, Box<dyn Error>> {
    let filter =
        filter::optional_where_filter(&opts.source_collection, opts.where_clause.as_deref())?;
    let (plan, discovered, source_count) = interruptible(
        Phase::Schema,
        discover_source(source, opts, filter.as_ref()),
    )
    .await?;

    if opts.dry_run {
        return Ok(MigrateStats {
            written: 0,
            skipped: 0,
            batches: 0,
            source_count,
            target_count: None,
            verified: false,
            resumed: false,
            dry_run: true,
            cutover_alias: None,
            source_dropped: false,
            plan,
        });
    }

    let (mut checkpoint, resumed) = load_or_init(opts, source_count)?;
    checkpoint.source_count = source_count;

    if checkpoint.phase == Phase::Schema {
        emit(
            progress,
            Phase::Schema,
            &opts.target_collection,
            &checkpoint,
        );
        interruptible(Phase::Schema, async {
            if !opts.recreate && !opts.resume && !resumed {
                verify::ensure_target_empty(target, opts).await?;
            }
            schema::prepare_target(target, &plan, opts).await
        })
        .await?;
        checkpoint.original_indexing_threshold = plan.original_indexing_threshold;
        checkpoint.phase = Phase::Ingest;
        checkpoint::save(&opts.checkpoint_path, &checkpoint)?;
    }

    let restore_needed = opts.fast_bulk;
    let ingest = async {
        if checkpoint.phase == Phase::Ingest {
            tokio::select! {
                result = pipeline::stream_points(
                    source,
                    target,
                    opts,
                    filter,
                    &discovered,
                    &mut checkpoint,
                    progress,
                ) => result,
                _ = tokio::signal::ctrl_c() => {
                    Err("migration interrupted (Ctrl+C); optimizer threshold will be restored; resume with the same command".into())
                }
            }?;
            checkpoint.phase = if restore_needed {
                Phase::Optimize
            } else {
                Phase::Verify
            };
            checkpoint::save(&opts.checkpoint_path, &checkpoint)?;
        }
        Ok::<(), Box<dyn Error>>(())
    }
    .await;

    if restore_needed && matches!(checkpoint.phase, Phase::Ingest | Phase::Optimize) {
        emit(
            progress,
            Phase::Optimize,
            &opts.target_collection,
            &checkpoint,
        );
        let restored = schema::restore_optimizers(
            target,
            &opts.target_collection,
            checkpoint.original_indexing_threshold,
        )
        .await;
        match (restored, &ingest) {
            (Err(restore_err), Err(ingest_err)) => {
                return Err(combine_ingest_restore_errors(ingest_err, &restore_err).into());
            }
            (Err(restore_err), Ok(())) => return Err(restore_err),
            // Ingest failed: keep the Ingest phase so resume finishes the copy
            // instead of jumping straight to verify.
            (Ok(()), Err(_)) => {}
            (Ok(()), Ok(())) => {
                checkpoint.phase = Phase::Verify;
                checkpoint::save(&opts.checkpoint_path, &checkpoint)?;
            }
        }
    }
    ingest?;

    let mut target_count = None;
    let mut verified = false;
    if checkpoint.phase == Phase::Verify {
        emit(
            progress,
            Phase::Verify,
            &opts.target_collection,
            &checkpoint,
        );
        if opts.verify {
            target_count = Some(
                interruptible(
                    Phase::Verify,
                    verify::verify_counts(target, opts, source_count, checkpoint.skipped),
                )
                .await?,
            );
            verified = true;
        } else {
            target_count = interruptible(
                Phase::Verify,
                verify::exact_count(target, &opts.target_collection, None),
            )
            .await
            .ok();
        }
        checkpoint.phase = if opts.cutover_alias.is_some() {
            Phase::Cutover
        } else {
            Phase::Done
        };
        checkpoint::save(&opts.checkpoint_path, &checkpoint)?;
    }

    let mut cutover_alias = None;
    let mut source_dropped = false;
    if checkpoint.phase == Phase::Cutover {
        if let Some(alias) = opts.cutover_alias.as_deref() {
            emit(
                progress,
                Phase::Cutover,
                &opts.target_collection,
                &checkpoint,
            );
            interruptible(Phase::Cutover, cutover::cutover_alias(target, opts, alias)).await?;
            cutover_alias = Some(alias.to_string());
            if opts.drop_source_after_cutover {
                interruptible(
                    Phase::Cutover,
                    cutover::drop_source(source, &opts.source_collection),
                )
                .await?;
                source_dropped = true;
            }
        }
        checkpoint.phase = Phase::Done;
        checkpoint::save(&opts.checkpoint_path, &checkpoint)?;
    }

    checkpoint::remove(&opts.checkpoint_path)?;

    Ok(MigrateStats {
        written: checkpoint.written,
        skipped: checkpoint.skipped,
        batches: checkpoint.batches,
        source_count,
        target_count,
        verified,
        resumed,
        dry_run: false,
        cutover_alias,
        source_dropped,
        plan,
    })
}

/// Source-side preflight: existence, plan, shard-key discovery, exact count.
async fn discover_source(
    source: &Executor,
    opts: &MigrateOptions,
    filter: Option<&qql_plan::types::FilterExpression>,
) -> Result<(MigratePlan, Vec<qql_core::ast::ShardKey>, u64), Box<dyn Error>> {
    let source_ops = source.ops();
    if !source_ops
        .collection_exists(&opts.source_collection)
        .await?
    {
        return Err(format!(
            "source collection '{}' does not exist",
            opts.source_collection
        )
        .into());
    }
    let source_info = source_ops
        .get_collection_info(&opts.source_collection)
        .await?;
    let mut plan = build_plan(&source_info, opts)?;
    let discovered = discover::discover_shard_keys(source, opts, filter.cloned()).await?;
    plan.shard_keys =
        discover::merge_shard_key_statements(plan.shard_keys, &opts.target_collection, &discovered);
    let source_count = verify::exact_count(source, &opts.source_collection, filter).await?;
    Ok((plan, discovered, source_count))
}

/// Reject unsafe or contradictory flag combinations before any I/O.
pub(crate) fn validate_options(opts: &MigrateOptions) -> Result<(), Box<dyn Error>> {
    if opts.batch_size == 0 {
        return Err("batch_size must be >= 1".into());
    }
    if opts.workers == 0 {
        return Err("workers must be >= 1".into());
    }
    if opts.shard_key.is_some() && opts.shard_key_field.is_some() {
        return Err("--shard-key and --shard-key-field cannot be used together".into());
    }
    if opts.same_backend() && opts.source_collection == opts.target_collection {
        return Err(
            "source and target collections must differ when migrating on the same cluster".into(),
        );
    }
    if opts.resume && opts.restart {
        return Err("--resume and --restart cannot be used together".into());
    }
    if opts.bulk_indexing_threshold == 0 {
        return Err("bulk-threshold-kb must be >= 1".into());
    }
    if opts.drop_source_after_cutover && opts.cutover_alias.is_none() {
        return Err("--drop-source-after-cutover requires --cutover".into());
    }
    if opts.drop_source_after_cutover && !opts.verify {
        return Err(
            "--drop-source-after-cutover cannot be combined with --no-verify: the source is only dropped after exact count verification passes"
                .into(),
        );
    }
    Ok(())
}

/// Both ingest and optimizer restore failed. Keep both messages so the
/// operator sees the root cause first and the follow-on damage second.
fn combine_ingest_restore_errors(
    ingest_err: &dyn std::fmt::Display,
    restore_err: &dyn std::fmt::Display,
) -> String {
    format!("{ingest_err}; optimizer restore also failed: {restore_err}")
}

fn load_or_init(
    opts: &MigrateOptions,
    source_count: u64,
) -> Result<(checkpoint::Checkpoint, bool), Box<dyn Error>> {
    if opts.restart {
        checkpoint::remove(&opts.checkpoint_path)?;
        return Ok((checkpoint::Checkpoint::new(opts, source_count), false));
    }
    if let Some(cp) = checkpoint::load(&opts.checkpoint_path)? {
        checkpoint::compatible(&cp, opts)?;
        return Ok((cp, true));
    }
    if opts.resume {
        return Err(format!(
            "no checkpoint found at '{}'; nothing to resume",
            opts.checkpoint_path
        )
        .into());
    }
    Ok((checkpoint::Checkpoint::new(opts, source_count), false))
}

fn emit(
    progress: Option<&(dyn Fn(MigrateProgress) + Sync)>,
    phase: Phase,
    collection: &str,
    checkpoint: &checkpoint::Checkpoint,
) {
    if let Some(cb) = progress {
        cb(MigrateProgress {
            phase: phase.as_str().into(),
            collection: collection.to_string(),
            written: checkpoint.written,
            skipped: checkpoint.skipped,
            batches: checkpoint.batches,
            source_count: checkpoint.source_count,
        });
    }
}
