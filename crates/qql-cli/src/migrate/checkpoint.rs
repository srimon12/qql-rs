//! Atomic, fsynced JSON checkpoint for crash-safe resume.

use std::error::Error;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::options::{EndpointId, MigrateOptions};
use crate::dump::ScrollCursor;

/// On-disk format version. v2: typed endpoints, canonical JSON fingerprint,
/// explicit last-seen scroll cursor.
pub const CHECKPOINT_VERSION: u32 = 2;

/// Durable migrator phases. Resume picks up at the stored phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Create collection, indexes, and known shard keys.
    Schema,
    /// Scroll source and upsert to target.
    Ingest,
    /// Restore optimizer `indexing_threshold` after bulk load.
    Optimize,
    /// Exact count comparison.
    Verify,
    /// Point an alias at the target collection.
    Cutover,
    /// Terminal success.
    Done,
}

impl Phase {
    /// Human-readable label for progress output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Schema => "schema",
            Self::Ingest => "ingest",
            Self::Optimize => "optimize",
            Self::Verify => "verify",
            Self::Cutover => "cutover",
            Self::Done => "done",
        }
    }
}

/// On-disk resume state. Written atomically (fsynced tmp + rename) after each window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Checkpoint {
    /// Format version ([`CHECKPOINT_VERSION`]).
    pub version: u32,
    /// Source collection.
    pub source_collection: String,
    /// Target collection.
    pub target_collection: String,
    /// Source endpoint identity.
    pub source: EndpointId,
    /// Target endpoint identity.
    pub target: EndpointId,
    /// Canonical JSON of [`MigrateOptions::fingerprint`].
    pub fingerprint: String,
    /// Current phase.
    pub phase: Phase,
    /// Where the next scroll resumes. Every point up to and including the
    /// cursor is durably written; `None` means start-of-collection.
    pub cursor: Option<ScrollCursor>,
    /// Points upserted so far.
    pub written: usize,
    /// Points skipped so far.
    pub skipped: usize,
    /// Batches submitted so far.
    pub batches: usize,
    /// Exact source count captured at start.
    pub source_count: u64,
    /// Optimizer threshold to restore after bulk load.
    pub original_indexing_threshold: Option<u64>,
    /// Whether fast-bulk suppression was applied.
    pub fast_bulk: bool,
}

impl Checkpoint {
    /// Fresh checkpoint at the schema phase.
    pub fn new(opts: &MigrateOptions, source_count: u64) -> Self {
        Self {
            version: CHECKPOINT_VERSION,
            source_collection: opts.source_collection.clone(),
            target_collection: opts.target_collection.clone(),
            source: opts.source.clone(),
            target: opts.target.clone(),
            fingerprint: opts.fingerprint(),
            phase: Phase::Schema,
            cursor: None,
            written: 0,
            skipped: 0,
            batches: 0,
            source_count,
            original_indexing_threshold: None,
            fast_bulk: opts.fast_bulk,
        }
    }
}

#[derive(Deserialize)]
struct VersionProbe {
    version: u32,
}

/// Load a checkpoint if the file exists.
pub fn load(path: &str) -> Result<Option<Checkpoint>, Box<dyn Error>> {
    let data = match fs::read_to_string(path) {
        Ok(data) => data,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("failed to read checkpoint '{path}': {err}").into()),
    };
    let probe: VersionProbe = serde_json::from_str(&data)
        .map_err(|err| format!("checkpoint '{path}' is not valid JSON: {err}"))?;
    if probe.version != CHECKPOINT_VERSION {
        return Err(format!(
            "unsupported checkpoint version {} at '{path}' (this qql writes v{CHECKPOINT_VERSION}); pass --restart to start over",
            probe.version
        )
        .into());
    }
    let cp: Checkpoint = serde_json::from_str(&data)
        .map_err(|err| format!("checkpoint '{path}' is malformed: {err}"))?;
    Ok(Some(cp))
}

/// Durably persist a checkpoint: write `.tmp`, `fsync` it, rename over the
/// target, then `fsync` the directory so the rename itself survives a crash.
pub fn save(path: &str, cp: &Checkpoint) -> Result<(), Box<dyn Error>> {
    let data = serde_json::to_vec_pretty(cp)?;
    write_atomic(Path::new(path), &data)
        .map_err(|err| format!("failed to persist checkpoint at '{path}': {err}").into())
}

/// Atomic, durable file replace shared by checkpoints.
pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let result = (|| {
        let mut file = File::create(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        sync_dir(parent.unwrap_or(Path::new(".")))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(unix)]
pub(crate) fn sync_dir(dir: &Path) -> std::io::Result<()> {
    File::open(dir)?.sync_all()
}

#[cfg(not(unix))]
pub(crate) fn sync_dir(_dir: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Remove a checkpoint file. Missing files are ignored.
pub fn remove(path: &str) -> Result<(), Box<dyn Error>> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn path_hash(parts: [&str; 4]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for part in parts {
        for byte in part.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash ^= 0xff;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{:08x}", (hash >> 32) ^ (hash & 0xffff_ffff))
}

/// Default checkpoint path includes both endpoint identities to avoid collisions.
pub fn default_path(
    source: &EndpointId,
    source_collection: &str,
    target: &EndpointId,
    target_collection: &str,
) -> String {
    let source_id = source.to_string();
    let target_id = target.to_string();
    format!(
        ".qql-migrate/{}__{}__{}__{}__{}.json",
        sanitize(&source_id),
        sanitize(source_collection),
        sanitize(&target_id),
        sanitize(target_collection),
        path_hash([&source_id, source_collection, &target_id, target_collection])
    )
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Validate that a loaded checkpoint matches this run's identity.
pub fn compatible(cp: &Checkpoint, opts: &MigrateOptions) -> Result<(), Box<dyn Error>> {
    if cp.source_collection != opts.source_collection {
        return Err(format!(
            "checkpoint source collection '{}' does not match '{}'",
            cp.source_collection, opts.source_collection
        )
        .into());
    }
    if cp.target_collection != opts.target_collection {
        return Err(format!(
            "checkpoint target collection '{}' does not match '{}'",
            cp.target_collection, opts.target_collection
        )
        .into());
    }
    if cp.source != opts.source || cp.target != opts.target {
        return Err(format!(
            "checkpoint endpoints do not match this run (stored '{}→{}', current '{}→{}'); pass --restart or a different --checkpoint",
            cp.source, cp.target, opts.source, opts.target
        )
        .into());
    }
    let current = opts.fingerprint();
    if cp.fingerprint != current {
        return Err(format!(
            "checkpoint options do not match this run (stored {}, current {current}); pass --restart to start over",
            cp.fingerprint
        )
        .into());
    }
    Ok(())
}
