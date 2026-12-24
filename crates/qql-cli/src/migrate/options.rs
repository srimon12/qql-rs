//! Migration options, quantization overrides, and progress/stats types.

use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::filter::where_predicate;
pub use crate::bulk::DEFAULT_BULK_INDEXING_THRESHOLD;

/// Default upsert batch size (Qdrant bulk-upload guidance: 64–256).
pub const DEFAULT_BATCH_SIZE: u32 = 128;
/// Default concurrent upsert window. Official guidance is 2–4 upload streams.
pub const DEFAULT_WORKERS: usize = 2;
/// Default pause between ingest windows (ms). Zero means no throttle.
pub const DEFAULT_BATCH_DELAY_MS: u64 = 0;

/// What to do when `--shard-key-field` is missing on a point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissingShardKey {
    /// Abort the migration (default).
    Error,
    /// Skip the point and count it as skipped.
    Skip,
    /// Route the point to this key instead.
    Default(qql_core::ast::ShardKey),
}

impl MissingShardKey {
    /// Parse `error`, `skip`, or `default=<key>` (`101` is numeric).
    pub fn parse(raw: &str) -> Result<Self, String> {
        let raw = raw.trim();
        if raw.eq_ignore_ascii_case("error") {
            return Ok(Self::Error);
        }
        if raw.eq_ignore_ascii_case("skip") {
            return Ok(Self::Skip);
        }
        if let Some((prefix, value)) = raw.split_once('=')
            && prefix.trim().eq_ignore_ascii_case("default")
        {
            return Ok(Self::Default(parse_shard_key_literal(value)));
        }
        Err("expected error, skip, or default=<key> (e.g. default=unknown or default=0)".into())
    }
}

impl fmt::Display for MissingShardKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Error => f.write_str("error"),
            Self::Skip => f.write_str("skip"),
            Self::Default(key) => write!(f, "default={key}"),
        }
    }
}

/// Parse a CLI shard-key literal: all-digit → Number, otherwise Keyword.
pub fn parse_shard_key_literal(raw: &str) -> qql_core::ast::ShardKey {
    let raw = raw.trim();
    if !raw.is_empty()
        && raw.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = raw.parse::<u64>()
    {
        return qql_core::ast::ShardKey::Number(n);
    }
    qql_core::ast::ShardKey::Keyword(raw.to_string())
}

/// Typed identity of a migrate endpoint (checkpoint + same-backend checks).
///
/// A remote endpoint is its normalized URL (trimmed, no trailing slash, ASCII
/// lower-case); an edge endpoint is the local data directory. Keeping the two
/// apart means `--source-edge --target-url <url>` never collides with the
/// global `--url` default.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointId {
    /// Remote Qdrant (REST/gRPC) by normalized URL.
    Remote(String),
    /// Local qql-edge data directory.
    Edge(PathBuf),
}

impl EndpointId {
    /// Remote endpoint from a user URL. Trailing slashes and case are ignored.
    pub fn remote(url: &str) -> Self {
        Self::Remote(url.trim().trim_end_matches('/').to_ascii_lowercase())
    }

    /// Edge endpoint from a data directory (canonicalized when it exists).
    pub fn edge(dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        Self::Edge(std::fs::canonicalize(&dir).unwrap_or(dir))
    }
}

impl fmt::Display for EndpointId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Remote(url) => f.write_str(url),
            Self::Edge(dir) => write!(f, "edge:{}", dir.display()),
        }
    }
}

/// In-flight quantization applied to `CREATE COLLECTION` on the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuantizeKind {
    /// Scalar int8 quantization.
    Scalar,
    /// Binary quantization.
    Binary,
    /// Product quantization.
    Product,
    /// Turbo quantization.
    Turbo,
}

impl QuantizeKind {
    /// Canonical name used in QQL `type = '…'`.
    #[cfg(test)]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Scalar => "scalar",
            Self::Binary => "binary",
            Self::Product => "product",
            Self::Turbo => "turbo",
        }
    }
}

/// Product quantization compression ratio (`--quantize-compression`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, clap::ValueEnum)]
pub enum ProductCompression {
    /// 4x compression.
    #[value(name = "x4")]
    #[serde(rename = "x4")]
    X4,
    /// 8x compression.
    #[value(name = "x8")]
    #[serde(rename = "x8")]
    X8,
    /// 16x compression (default).
    #[default]
    #[value(name = "x16")]
    #[serde(rename = "x16")]
    X16,
    /// 32x compression.
    #[value(name = "x32")]
    #[serde(rename = "x32")]
    X32,
}

impl ProductCompression {
    /// OpenAPI `CompressionRatio` label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::X4 => "x4",
            Self::X8 => "x8",
            Self::X16 => "x16",
            Self::X32 => "x32",
        }
    }
}

/// Binary quantization storage encoding (`--quantize-encoding`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
#[value(rename_all = "snake_case")]
pub enum BinaryEncoding {
    /// One bit per dimension (default).
    #[default]
    OneBit,
    /// Two bits per dimension.
    TwoBits,
    /// One and a half bits per dimension.
    OneAndHalfBits,
}

impl BinaryEncoding {
    /// OpenAPI `BinaryQuantizationEncoding` label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OneBit => "one_bit",
            Self::TwoBits => "two_bits",
            Self::OneAndHalfBits => "one_and_half_bits",
        }
    }
}

/// Turbo quantization bit width (`--quantize-bits`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, clap::ValueEnum)]
pub enum TurboBits {
    /// 1 bit.
    #[value(name = "1")]
    #[serde(rename = "1")]
    One,
    /// 1.5 bits.
    #[value(name = "1.5")]
    #[serde(rename = "1.5")]
    OneAndHalf,
    /// 2 bits (default).
    #[default]
    #[value(name = "2")]
    #[serde(rename = "2")]
    Two,
    /// 4 bits.
    #[value(name = "4")]
    #[serde(rename = "4")]
    Four,
}

impl TurboBits {
    /// OpenAPI `bitsN` label the plan serializes.
    pub fn as_label(self) -> &'static str {
        match self {
            Self::One => "bits1",
            Self::OneAndHalf => "bits1_5",
            Self::Two => "bits2",
            Self::Four => "bits4",
        }
    }
}

/// Target `sharding_method` override (`--sharding-method`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum ShardingMethod {
    /// Qdrant-managed hash sharding.
    Auto,
    /// User-defined shard keys.
    Custom,
}

impl ShardingMethod {
    /// Collection-params label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Custom => "custom",
        }
    }
}

/// Quantization parameters applied during schema creation.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QuantizeSpec {
    /// Quantization family.
    pub kind: QuantizeKind,
    /// Keep quantized vectors in RAM.
    pub always_ram: bool,
    /// Scalar quantile (default 0.99).
    pub quantile: f64,
    /// Product compression ratio.
    pub compression: ProductCompression,
    /// Binary encoding.
    pub encoding: BinaryEncoding,
    /// Turbo bit width.
    pub bits: TurboBits,
}

impl QuantizeSpec {
    /// Defaults matching Qdrant's recommended starting points per family.
    pub fn new(kind: QuantizeKind) -> Self {
        Self {
            kind,
            always_ram: true,
            quantile: 0.99,
            compression: ProductCompression::default(),
            encoding: BinaryEncoding::default(),
            bits: TurboBits::default(),
        }
    }
}

/// User-facing migration configuration.
#[derive(Debug, Clone)]
pub struct MigrateOptions {
    /// Source collection name.
    pub source_collection: String,
    /// Target collection name.
    pub target_collection: String,
    /// Source endpoint identity (checkpoint + same-backend checks).
    pub source: EndpointId,
    /// Target endpoint identity (checkpoint + same-backend checks).
    pub target: EndpointId,
    /// Scroll / upsert batch size.
    pub batch_size: u32,
    /// Concurrent upsert window size.
    pub workers: usize,
    /// Override target `shard_number`.
    pub shard_number: Option<u64>,
    /// Override target `replication_factor`.
    pub replication_factor: Option<u64>,
    /// Override target `sharding_method`.
    pub sharding_method: Option<ShardingMethod>,
    /// In-flight quantization. `None` copies the source config.
    pub quantize: Option<QuantizeSpec>,
    /// Fixed custom-shard key applied to every upsert.
    pub shard_key: Option<String>,
    /// Payload field used as the per-point custom shard key.
    pub shard_key_field: Option<String>,
    /// Policy when `--shard-key-field` is absent on a point.
    pub missing_shard_key: MissingShardKey,
    /// Optimizer indexing threshold (KB) used during bulk load.
    pub bulk_indexing_threshold: u64,
    /// After verify, point this alias at the target collection.
    pub cutover_alias: Option<String>,
    /// After a successful cutover, drop the source collection.
    pub drop_source_after_cutover: bool,
    /// Optional QQL `WHERE` clause restricting the source scroll.
    pub where_clause: Option<String>,
    /// Checkpoint file path.
    pub checkpoint_path: String,
    /// Resume from an existing checkpoint.
    pub resume: bool,
    /// Ignore any existing checkpoint and start over.
    pub restart: bool,
    /// Print the plan and exit without writing.
    pub dry_run: bool,
    /// Temporarily raise `indexing_threshold` during ingest.
    pub fast_bulk: bool,
    /// Compare exact source vs target counts after ingest.
    pub verify: bool,
    /// `WAIT true` on every upsert (durable default).
    pub wait: bool,
    /// Drop the target collection before creating it.
    pub recreate: bool,
    /// Pause between ingest windows (ms) to spare a loaded cluster.
    pub batch_delay_ms: u64,
    /// Maximum upsert batch requests per second across all workers in this
    /// process (0 = unlimited). Concurrent migrates do not share the budget.
    pub max_rps: u64,
}

/// Canonical, serializable identity of everything that decides what the
/// target must contain. Stored in the checkpoint; resume refuses a mismatch.
#[derive(Serialize)]
struct Fingerprint<'a> {
    source: &'a EndpointId,
    target: &'a EndpointId,
    source_collection: &'a str,
    target_collection: &'a str,
    shard_number: Option<u64>,
    replication_factor: Option<u64>,
    sharding_method: Option<ShardingMethod>,
    quantize: Option<&'a QuantizeSpec>,
    shard_key: Option<&'a str>,
    shard_key_field: Option<&'a str>,
    missing_shard_key: String,
    bulk_indexing_threshold: u64,
    where_clause: Option<&'a str>,
    fast_bulk: bool,
    recreate: bool,
}

impl MigrateOptions {
    /// Canonical JSON identity of schema/data-affecting options.
    ///
    /// Tuning flags (`batch_size`, `workers`, `wait`, `verify`, `checkpoint_path`,
    /// `batch_delay_ms`, `max_rps`) are intentionally excluded: they change speed
    /// or durability, not what the target must contain. `cutover_alias` is also
    /// excluded: the alias swap reads the current flags when the Cutover phase
    /// runs, so adding or dropping `--cutover` across a resume is safe.
    pub fn fingerprint(&self) -> String {
        let fp = Fingerprint {
            source: &self.source,
            target: &self.target,
            source_collection: &self.source_collection,
            target_collection: &self.target_collection,
            shard_number: self.shard_number,
            replication_factor: self.replication_factor,
            sharding_method: self.sharding_method,
            quantize: self.quantize.as_ref(),
            shard_key: self.shard_key.as_deref(),
            shard_key_field: self.shard_key_field.as_deref(),
            missing_shard_key: self.missing_shard_key.to_string(),
            bulk_indexing_threshold: self.bulk_indexing_threshold,
            where_clause: self
                .where_clause
                .as_deref()
                .map(where_predicate)
                .filter(|clause| !clause.is_empty()),
            fast_bulk: self.fast_bulk,
            recreate: self.recreate,
        };
        // Strings, integers, finite floats, and unit enums only: cannot fail.
        serde_json::to_string(&fp).unwrap_or_default()
    }

    /// True when the target uses custom sharding (explicit or implied by shard keys).
    pub fn uses_custom_sharding(&self) -> bool {
        self.shard_key.is_some()
            || self.shard_key_field.is_some()
            || self.sharding_method == Some(ShardingMethod::Custom)
    }

    /// True when source and target are the same backend (same URL or edge dir).
    pub fn same_backend(&self) -> bool {
        self.source == self.target
    }
}

/// Result summary of a migrate run.
#[derive(Debug, Clone, PartialEq)]
pub struct MigrateStats {
    /// Points successfully upserted.
    pub written: usize,
    /// Points not written: missing `id`, or skipped by `--on-missing-shard-key skip`.
    pub skipped: usize,
    /// Number of upsert batches submitted.
    pub batches: usize,
    /// Exact source count (with `--where`, if any).
    pub source_count: u64,
    /// Exact target count after verify, when run.
    pub target_count: Option<u64>,
    /// Whether count verification ran and passed.
    pub verified: bool,
    /// Whether this run continued from a checkpoint.
    pub resumed: bool,
    /// Whether this was a dry-run (no writes).
    pub dry_run: bool,
    /// Alias that now points at the target, when `--cutover` ran.
    pub cutover_alias: Option<String>,
    /// Whether the source collection was dropped after cutover.
    pub source_dropped: bool,
    /// Schema plan (always filled; used by `--dry-run` and JSON output).
    pub plan: MigratePlan,
}

/// Declarative target schema the migrator will (or did) apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigratePlan {
    /// `CREATE COLLECTION` statement.
    pub create: String,
    /// `CREATE INDEX` steps, sorted by statement.
    pub indexes: Vec<PlannedIndex>,
    /// `CREATE SHARD KEY` statements (fixed `--shard-key` or FACET-discovered).
    pub shard_keys: Vec<String>,
    /// `ALTER COLLECTION` restoring optimizer indexing after bulk load.
    pub restore_optimizers: Option<String>,
    /// Source `indexing_threshold` (after overrides) restored after bulk load.
    pub original_indexing_threshold: Option<u64>,
}

/// One `CREATE INDEX` step of a [`MigratePlan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedIndex {
    /// Indexed payload field.
    pub field: String,
    /// QQL `CREATE INDEX` statement (no trailing `;`).
    pub statement: String,
    /// Whether the statement creates a tenant (`is_tenant = true`) index.
    pub tenant: bool,
}

impl fmt::Display for PlannedIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.statement)
    }
}

/// Progress emitted after each ingest window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrateProgress {
    /// Current phase label (`schema`, `ingest`, `optimize`, `verify`).
    pub phase: String,
    /// Target collection.
    pub collection: String,
    /// Points upserted so far.
    pub written: usize,
    /// Points skipped so far.
    pub skipped: usize,
    /// Batches submitted so far.
    pub batches: usize,
    /// Exact source count when known.
    pub source_count: u64,
}
