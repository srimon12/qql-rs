//! Exact counts and post-ingest verification.

use std::error::Error;

use qql::executor::Executor;
use qql_plan::PlannedOperation;
use qql_plan::types::{CountRequest, FilterExpression};

use super::options::MigrateOptions;

/// Exact `COUNT` through the typed plan IR, optionally restricted by a parsed
/// `--where` filter.
pub async fn exact_count(
    exec: &Executor,
    collection: &str,
    filter: Option<&FilterExpression>,
) -> Result<u64, Box<dyn Error>> {
    let op = PlannedOperation::Count {
        collection: collection.to_string(),
        request: CountRequest {
            filter: filter.cloned(),
            shard_key: None,
            exact: Some(true),
        },
    };
    let response = exec.ops().execute_planned(&op).await?;
    match response.data {
        qql::executor::ExecData::Count(count) => Ok(count),
        _ => Err(format!("COUNT on '{collection}' returned no count").into()),
    }
}

/// Points the target must hold after ingest: the filtered source count minus
/// points deliberately not written (missing id, `--on-missing-shard-key skip`).
pub fn expected_target_count(source_count: u64, skipped: usize) -> u64 {
    source_count.saturating_sub(u64::try_from(skipped).unwrap_or(u64::MAX))
}

/// Compare the expected count to the target count. The target is unfiltered:
/// a migration writes only the selected points into a dedicated collection
/// (a non-empty target is refused up front unless `--recreate`/`--resume`).
pub async fn verify_counts(
    target: &Executor,
    opts: &MigrateOptions,
    source_count: u64,
    skipped: usize,
) -> Result<u64, Box<dyn Error>> {
    let expected = expected_target_count(source_count, skipped);
    // `--no-wait` returns before WAL apply; poll briefly so verify is not a race.
    let attempts = if opts.wait { 1 } else { 40 };
    let mut target_count = 0;
    for i in 0..attempts {
        target_count = exact_count(target, &opts.target_collection, None).await?;
        if target_count == expected {
            return Ok(target_count);
        }
        if i + 1 < attempts {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }
    Err(format!(
        "count mismatch after migrate: expected {expected} in target '{}' (source '{}' = {source_count}, skipped {skipped}), found {target_count}",
        opts.target_collection, opts.source_collection
    )
    .into())
}

/// Refuse to merge into a target that already holds points: verification
/// would compare against foreign data and the merge is silent.
pub async fn ensure_target_empty(
    target: &Executor,
    opts: &MigrateOptions,
) -> Result<(), Box<dyn Error>> {
    if !target
        .ops()
        .collection_exists(&opts.target_collection)
        .await?
    {
        return Ok(());
    }
    let existing = exact_count(target, &opts.target_collection, None).await?;
    if existing > 0 {
        return Err(format!(
            "target collection '{}' already contains {existing} points; pass --recreate to drop it first, --resume to continue a checkpointed run, or choose another --to",
            opts.target_collection
        )
        .into());
    }
    Ok(())
}
