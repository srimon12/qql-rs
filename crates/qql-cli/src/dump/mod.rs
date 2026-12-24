//! First-class collection dump → `.qql` script exporter.
//!
//! Emits:
//! 1. `CREATE COLLECTION` from typed vector schema (sizes, distances, sparse)
//! 2. `CREATE INDEX` from typed payload index specs
//! 3. `CREATE SHARD KEY` for every custom shard key (sharded collections only)
//! 4. `ALTER COLLECTION` raising `indexing_threshold` so replay does not build
//!    HNSW segment-by-segment (same handshake as `qql migrate`)
//! 5. Batched `UPSERT` with real `vector:` values (not re-embed stubs),
//!    each batch carrying its `SHARD` key on custom-sharded collections
//! 6. A trailing `ALTER COLLECTION` restoring the source `indexing_threshold`
//!
//! Scroll uses cursor pagination and `with_vector: true` so every page
//! includes stored vectors. Output is streamed to disk to bound memory.

mod cursor;
mod escape;
mod indexes;
mod point;
mod quant;
mod schema;
mod script;
#[cfg(test)]
pub(crate) mod scroll_fake;

use std::error::Error;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

use qql::client::QdrantOps;
use qql::executor::Executor;
use qql_core::ast::ShardKey;
use qql_plan::PlannedOperation;
use qql_plan::semantic::{PlanPointId, PlanShardKey};
use qql_plan::types::{FilterExpression, PayloadSelectorReq, ScrollRequest, VectorSelectorReq};
use serde::{Deserialize, Serialize};

use crate::bulk::restore_optimizers_statement;
use point::write_upsert_batch;

pub(crate) use cursor::{extract_scroll_page, json_to_plan_point_id};
pub(crate) use escape::format_ident;
pub(crate) use indexes::generate_index_statements;
pub(crate) use point::point_to_upsert_object;
pub(crate) use schema::generate_create_statement;
pub(crate) use script::generate_prelude;
// ── Public API ──────────────────────────────────────────────────

/// Result summary of a dump run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpStats {
    pub written: usize,
    pub skipped: usize,
    pub batches: usize,
}

/// Progress details emitted after each batch during dump execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpProgress {
    pub collection: String,
    pub written: usize,
    pub skipped: usize,
    pub batches: usize,
}

/// Dump a collection to a `.qql` script file atomically.
///
/// Output is streamed to a temporary file (`.tmp`) and renamed to `output_path`
/// on successful completion. If an error occurs, any pre-existing file at `output_path`
/// is preserved untouched, and the temporary file is removed.
pub async fn dump_collection(
    executor: &Executor,
    collection: &str,
    output_path: &str,
    batch_size: u32,
    bulk_threshold_kb: u64,
    progress: Option<&(dyn Fn(DumpProgress) + Sync)>,
) -> Result<DumpStats, Box<dyn Error>> {
    let tmp_path = format!("{}.tmp", output_path);
    let res = dump_collection_inner(
        executor,
        collection,
        &tmp_path,
        batch_size,
        bulk_threshold_kb,
        progress,
    )
    .await;
    match res {
        Ok(stats) => {
            // The .tmp sits next to the output, so rename is atomic. A failed
            // rename keeps the fsynced .tmp for recovery instead of falling
            // back to a non-atomic copy.
            fs::rename(&tmp_path, output_path).map_err(|err| {
                format!(
                    "failed to finalize dump at '{output_path}': {err}; the complete dump is kept at '{tmp_path}'"
                )
            })?;
            if let Some(parent) = Path::new(output_path).parent() {
                let dir = if parent.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    parent
                };
                crate::migrate::sync_dir(dir)?;
            }
            Ok(stats)
        }
        Err(err) => {
            if Path::new(&tmp_path).exists() {
                let _ = fs::remove_file(&tmp_path);
            }
            Err(err)
        }
    }
}

async fn dump_collection_inner(
    executor: &Executor,
    collection: &str,
    output_path: &str,
    batch_size: u32,
    bulk_threshold_kb: u64,
    progress: Option<&(dyn Fn(DumpProgress) + Sync)>,
) -> Result<DumpStats, Box<dyn Error>> {
    if batch_size == 0 {
        return Err("batch_size must be >= 1".into());
    }
    if bulk_threshold_kb == 0 {
        return Err("bulk-threshold-kb must be >= 1".into());
    }

    let ops = executor.ops();

    let exists = ops.collection_exists(collection).await?;
    if !exists {
        return Err(format!("collection '{}' does not exist", collection).into());
    }

    let info = ops.get_collection_info(collection).await?;
    let original_threshold = info
        .schema
        .optimizers
        .as_ref()
        .and_then(|optimizers| optimizers.indexing_threshold);

    // Every batch on a custom-sharded collection carries its `SHARD` key:
    // an unrouted replay against a `custom` collection fails with
    // "Shard key not specified". Auto-sharded collections dump as one stream.
    let shard_keys = list_shard_keys(ops, collection).await?;

    if let Some(parent) = Path::new(output_path).parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let file = File::create(output_path)?;
    let mut out = BufWriter::new(file);

    write!(
        out,
        "{}",
        generate_prelude(collection, &info, &shard_keys, bulk_threshold_kb)
    )?;

    let shards: Vec<Option<&ShardKey>> = if shard_keys.is_empty() {
        vec![None]
    } else {
        shard_keys.iter().map(Some).collect()
    };

    let mut written = 0usize;
    let mut skipped = 0usize;
    let mut batches = 0usize;

    for shard in shards {
        let mut pages =
            ScrollPages::new(ops, collection, batch_size).shard(shard.map(PlanShardKey::from));
        while let Some(points) = pages.next().await? {
            let mut records = Vec::with_capacity(points.len());
            for point in &points {
                match point_to_upsert_object(point) {
                    Some(rec) => records.push(rec),
                    None => skipped += 1,
                }
            }

            if !records.is_empty() {
                write_upsert_batch(&mut out, collection, &records, shard)?;
                written += records.len();
                batches += 1;

                if let Some(cb) = progress {
                    cb(DumpProgress {
                        collection: collection.to_string(),
                        written,
                        skipped,
                        batches,
                    });
                }
            }
        }
    }

    writeln!(out)?;
    writeln!(out, "-- Written: {}", written)?;
    writeln!(out, "-- Skipped: {}", skipped)?;
    writeln!(out, "-- Batches: {}", batches)?;
    writeln!(out)?;
    writeln!(
        out,
        "-- Replay stopped early? Run the next line manually to restore the source indexing threshold."
    )?;
    writeln!(
        out,
        "{};",
        restore_optimizers_statement(collection, original_threshold)
    )?;
    out.flush()?;
    out.get_ref().sync_all()?;

    Ok(DumpStats {
        written,
        skipped,
        batches,
    })
}

/// Custom shard keys on the collection, sorted and deduplicated.
///
/// Empty for auto-sharded collections. Reads the typed
/// [`ExecData::ShardKeys`](qql::executor::ExecData::ShardKeys) payload — both
/// transports produce the same `PlanShardKey` values.
pub(crate) async fn list_shard_keys(
    ops: &dyn QdrantOps,
    collection: &str,
) -> Result<Vec<ShardKey>, Box<dyn Error>> {
    let op = PlannedOperation::ListShardKeys {
        collection: collection.to_string(),
    };
    let response = ops.execute_planned(&op).await?;
    Ok(response
        .data
        .shard_keys()
        .map(parse_shard_key_list)
        .unwrap_or_default())
}

/// Sorted, deduplicated shard keys from a typed `ListShardKeys` payload.
pub(crate) fn parse_shard_key_list(keys: &[PlanShardKey]) -> Vec<ShardKey> {
    let mut deduped: std::collections::HashMap<String, ShardKey> = std::collections::HashMap::new();
    for key in keys {
        let key = match key {
            PlanShardKey::Keyword(text) => ShardKey::Keyword(text.clone()),
            PlanShardKey::Number(number) => ShardKey::Number(*number),
        };
        deduped.insert(key.to_string(), key);
    }
    let mut out: Vec<(String, ShardKey)> = deduped.into_iter().collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.into_iter().map(|(_, k)| k).collect()
}

/// Resume position of a [`ScrollPages`] stream.
///
/// Qdrant scroll `offset` is inclusive. A server `next_page_offset` already
/// points past the page, while a last-seen id repeats on the next fetch, so
/// the two must never be confused (doing so re-upserts and double-counts the
/// boundary point on resume).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollCursor {
    /// Server cursor: the next fetch starts *at* this id (inclusive, no repeat).
    NextOffset(PlanPointId),
    /// Last point already emitted: the next fetch skips this id.
    LastSeen(PlanPointId),
}

impl ScrollCursor {
    fn offset(&self) -> &PlanPointId {
        match self {
            Self::NextOffset(id) | Self::LastSeen(id) => id,
        }
    }
}

/// Sequential scroll stream shared by dump and migrate.
///
/// Each page returns at most `batch_size` points. After a last-seen cursor
/// the fetch asks for one extra point because inclusive-offset backends
/// repeat the cursor first; the repeat is dropped. For exclusive-offset
/// backends the drop is a no-op and the surplus point is truncated (it is
/// re-fetched next page).
pub(crate) struct ScrollPages<'a> {
    ops: &'a dyn QdrantOps,
    collection: String,
    batch_size: u32,
    filter: Option<FilterExpression>,
    shard_key: Option<PlanShardKey>,
    with_payload: PayloadSelectorReq,
    with_vector: VectorSelectorReq,
    cursor: Option<ScrollCursor>,
    done: bool,
}

impl<'a> ScrollPages<'a> {
    pub(crate) fn new(ops: &'a dyn QdrantOps, collection: &str, batch_size: u32) -> Self {
        Self {
            ops,
            collection: collection.to_string(),
            batch_size,
            filter: None,
            shard_key: None,
            with_payload: PayloadSelectorReq::All(true),
            with_vector: VectorSelectorReq::All(true),
            cursor: None,
            done: false,
        }
    }

    pub(crate) fn filter(mut self, filter: Option<FilterExpression>) -> Self {
        self.filter = filter;
        self
    }

    pub(crate) fn shard(mut self, shard_key: Option<PlanShardKey>) -> Self {
        self.shard_key = shard_key;
        self
    }

    /// Continue from a stored checkpoint cursor with its original semantics.
    pub(crate) fn resume(mut self, cursor: Option<ScrollCursor>) -> Self {
        self.cursor = cursor;
        self
    }

    pub(crate) fn select(
        mut self,
        with_payload: PayloadSelectorReq,
        with_vector: VectorSelectorReq,
    ) -> Self {
        self.with_payload = with_payload;
        self.with_vector = with_vector;
        self
    }

    /// Cursor the next page resumes from.
    pub(crate) fn cursor(&self) -> Option<&ScrollCursor> {
        self.cursor.as_ref()
    }

    /// Next page (at most `batch_size` points), or `None` when exhausted.
    pub(crate) async fn next(&mut self) -> Result<Option<Vec<serde_json::Value>>, Box<dyn Error>> {
        if self.done {
            return Ok(None);
        }
        let batch = u64::from(self.batch_size);
        let repeat = match &self.cursor {
            Some(ScrollCursor::LastSeen(id)) => Some(id.clone()),
            _ => None,
        };
        let limit = batch + u64::from(repeat.is_some());
        let op = PlannedOperation::Scroll {
            collection: self.collection.clone(),
            request: ScrollRequest {
                filter: self.filter.clone(),
                offset: self.cursor.as_ref().map(|c| c.offset().clone()),
                limit: Some(limit),
                with_payload: Some(self.with_payload.clone()),
                with_vector: Some(self.with_vector.clone()),
                order_by: None,
                shard_key: self.shard_key.clone(),
            },
        };
        let response = self.ops.execute_planned(&op).await?;
        let mut points = extract_scroll_page(&response)?;
        // A full page proves more points may follow; a short page ends the stream.
        let full = points.len() as u64 >= limit;
        if repeat.is_some() {
            points = drop_resumed_point(points, repeat.as_ref());
        }
        points.truncate(self.batch_size as usize);
        let Some(last) = points.last() else {
            self.done = true;
            return Ok(None);
        };
        let last_id = last
            .get("id")
            .and_then(json_to_plan_point_id)
            .ok_or_else(|| {
                format!(
                    "scroll on '{}' returned a point without a usable id; cannot advance the cursor",
                    self.collection
                )
            })?;
        self.cursor = Some(ScrollCursor::LastSeen(last_id));
        if !full {
            self.done = true;
        }
        Ok(Some(points))
    }
}

/// Drop the last-seen point Qdrant repeats at page boundaries.
///
/// Scroll `offset` is inclusive, so resuming from the previous page's last id
/// re-emits that point first. Point ids are unique per page, so the drop is a
/// no-op for exclusive-offset backends.
pub(crate) fn drop_resumed_point(
    mut points: Vec<serde_json::Value>,
    after: Option<&PlanPointId>,
) -> Vec<serde_json::Value> {
    let duplicate = match (after, points.first()) {
        (Some(cursor), Some(first)) => {
            first.get("id").and_then(json_to_plan_point_id).as_ref() == Some(cursor)
        }
        _ => false,
    };
    if duplicate {
        points.remove(0);
    }
    points
}

#[cfg(test)]
mod tests;
