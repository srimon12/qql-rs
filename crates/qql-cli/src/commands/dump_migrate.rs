//! `qql dump` and `qql migrate` handlers.

use super::runtime::{Backend, executor, executor_for};
use crate::dump;
use crate::migrate;
use crate::restore;

pub async fn handle_dump(
    backend: Backend<'_>,
    opts: &dump::DumpOptions<'_>,
    progress: Option<&(dyn Fn(dump::DumpProgress) + Sync)>,
) -> Result<dump::DumpStats, Box<dyn std::error::Error>> {
    let executor = executor(backend)?;
    let result = dump::dump_collection(&executor, opts, progress).await;
    executor.close().await?;
    result
}

pub async fn handle_restore(
    backend: Backend<'_>,
    opts: &restore::RestoreOptions,
    progress: Option<restore::RestoreProgress<'_>>,
) -> Result<restore::RestoreStats, Box<dyn std::error::Error>> {
    let executor = executor(backend)?;
    let result = restore::restore(&executor, opts, progress).await;
    executor.close().await?;
    result
}

#[allow(clippy::too_many_arguments)]
pub async fn handle_migrate(
    source_url: &str,
    source_edge: bool,
    source_api_key: Option<String>,
    target_url: &str,
    target_edge: bool,
    target_api_key: Option<String>,
    opts: migrate::MigrateOptions,
    progress: Option<&(dyn Fn(migrate::MigrateProgress) + Sync)>,
) -> Result<migrate::MigrateStats, Box<dyn std::error::Error>> {
    migrate::validate_endpoints(source_edge, target_edge)?;
    let source = executor_for(source_url, source_edge, source_api_key)?;
    let target = executor_for(target_url, target_edge, target_api_key)?;
    let result = migrate::migrate_collection(&source, &target, opts, progress).await;
    let close_source = source.close().await;
    let close_target = target.close().await;
    let stats = result?;
    close_source?;
    close_target?;
    Ok(stats)
}
