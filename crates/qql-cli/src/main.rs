//! `qql` — Qdrant Query Language CLI: query runs, scripts, explain, REPL,
//! REST→QQL conversion, collection dump, cluster migrate, formatting, and
//! edge configuration.
use clap::Parser;
use std::path::PathBuf;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod bulk;
mod commands;
mod config;
mod dump;
#[cfg(test)]
mod fmt_tests;
mod input;
mod migrate;
mod output;
mod params;
mod progress;
mod record;
#[cfg(test)]
mod record_tests;
mod repl;
mod restore;
mod schema_ddl;
mod script;
mod table;

#[derive(Parser)]
#[command(name = "qql", about = "Qdrant Query Language CLI", version)]
struct Cli {
    /// Qdrant REST URL. Overrides QDRANT_URL when supplied.
    #[arg(long, global = true)]
    url: Option<String>,
    /// Qdrant API key. Overrides QDRANT_API_KEY when supplied.
    #[arg(long, global = true, env = "QDRANT_API_KEY")]
    api_key: Option<String>,
    /// Execute supported commands against the configured in-process edge backend.
    #[arg(long, global = true)]
    edge: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Interactive onboarding setup wizard for Qdrant connection and embeddings
    Setup {
        /// OpenAI-compatible embedding endpoint URL
        #[arg(long)]
        embed_url: Option<String>,
        /// Embedding model name
        #[arg(long)]
        embed_model: Option<String>,
        /// Embedding dimension
        #[arg(long)]
        embed_dim: Option<usize>,
        /// Run non-interactively without prompting
        #[arg(long, short = 'y', visible_alias = "yes")]
        non_interactive: bool,
    },
    /// Lint QQL source files or statements (offline: syntax recovery, plan check, autofix)
    Lint {
        /// Path to .qql file, directory, or inline statement (working tree when
        /// interactive with no target, stdin when piped)
        file: Option<String>,
        /// Automatically apply safe fixes (duplicate clauses, redundant payload, canonical formatting)
        #[arg(long, aliases = ["write"])]
        fix: bool,
        /// Parameter in key=value format (can be specified multiple times)
        #[arg(long = "param", short = 'p')]
        params: Vec<String>,
        /// Path to JSON file containing parameter map or positional array
        #[arg(long = "params-file")]
        params_file: Option<PathBuf>,
        /// Output diagnostics as JSON
        #[arg(long)]
        json: bool,
        /// Quiet mode
        #[arg(long, short)]
        quiet: bool,
    },
    /// Run a QQL query string or script file against the backend
    Run {
        /// QQL query string or path to .qql script file
        query: String,
        /// Parameter in key=value format (can be specified multiple times)
        #[arg(long = "param", short = 'p')]
        params: Vec<String>,
        /// Path to JSON file containing parameter map or positional array
        #[arg(long = "params-file")]
        params_file: Option<PathBuf>,
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Quiet mode
        #[arg(long, short)]
        quiet: bool,
        /// Stop on first error when executing a script file
        #[arg(long)]
        stop_on_error: bool,
    },
    /// Explain a QQL query (offline plan, or live timings with --analyze)
    Explain {
        /// QQL statement(s), a path to a .qql file, or `-` for stdin
        query: String,
        /// Execute the single statement and report phase timings, server time, and usage.
        /// WARNING: executes write/DDL statements against the backend (Qdrant has no rollback).
        #[arg(long)]
        analyze: bool,
        /// Parameter in key=value format (can be specified multiple times)
        #[arg(long = "param", short = 'p')]
        params: Vec<String>,
        /// Path to JSON file containing parameter map or positional array
        #[arg(long = "params-file")]
        params_file: Option<PathBuf>,
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Quiet mode
        #[arg(long, short)]
        quiet: bool,
    },
    /// Start interactive REPL connected to Qdrant
    #[command(alias = "connect")]
    Repl {
        /// Parameter in key=value format (can be specified multiple times)
        #[arg(long = "param", short = 'p')]
        params: Vec<String>,
        /// Path to JSON file containing parameter map or positional array
        #[arg(long = "params-file")]
        params_file: Option<PathBuf>,
    },
    /// Convert REST JSON, HTTP snippets, or curl commands to QQL (offline — no connection)
    Convert {
        /// Path to input file (or stdin if omitted): wrapped JSON, bare body,
        /// JSONL capture, `METHOD /path` snippet, or `curl` command(s)
        file: Option<String>,
        /// Collection name for bare bodies (required when the JSON has no path)
        #[arg(long)]
        collection: Option<String>,
        /// Substitute variable placeholders before parsing (repeatable)
        #[arg(
            long = "var",
            value_name = "KEY=VALUE",
            help = "Substitute $VAR, ${VAR}, and <VAR> before parsing (repeatable)"
        )]
        var: Vec<String>,
        /// Write the converted QQL to this file (atomically) instead of stdout
        #[arg(long, value_name = "PATH")]
        out: Option<PathBuf>,
        /// Convert without printing; with --out, fail if the file is out of date
        #[arg(long)]
        check: bool,
    },
    /// Format QQL source into canonical form (offline)
    Fmt {
        /// Path to .qql file (or stdin if omitted or `-`)
        file: Option<String>,
        /// Check formatting without writing; exit non-zero if changes are needed
        #[arg(long, conflicts_with = "write")]
        check: bool,
        /// Write the formatted output back to the file (atomic; needs a file path)
        #[arg(long)]
        write: bool,
    },
    /// Dump collection to a .qql script (schema + points); '-' streams to stdout
    Dump {
        collection: String,
        /// Output .qql path, or '-' for stdout
        output: String,
        #[arg(long, default_value = "100")]
        batch_size: u32,
        /// Dump only schema DDL (CREATE COLLECTION, CREATE INDEX, CREATE SHARD KEY) without points
        #[arg(long, conflicts_with_all = ["where_clause", "shard_key"])]
        schema_only: bool,
        /// Only dump points matching this QQL filter (e.g. "city = 'Berlin'")
        #[arg(long = "where", value_name = "FILTER")]
        where_clause: Option<String>,
        /// Only dump points of this custom shard key (all-digit keys are numeric)
        #[arg(long, value_name = "KEY")]
        shard_key: Option<String>,
        /// Optimizer indexing_threshold (KB) during dump replay (default 2000000)
        #[arg(long, default_value_t = bulk::DEFAULT_BULK_INDEXING_THRESHOLD)]
        bulk_threshold_kb: u64,
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Quiet mode
        #[arg(long, short)]
        quiet: bool,
    },
    /// Restore a `qql dump` script into a collection (streams, resumable)
    Restore(Box<RestoreArgs>),
    /// Migrate a collection between clusters (schema + points, not snapshots)
    Migrate(Box<MigrateArgs>),
    /// Local qdrant-edge backend utilities (no server required)
    Edge {
        #[command(subcommand)]
        command: Box<EdgeCommand>,
    },
    /// Triage a query: format, offline plan, embed probe, topology, backend
    Check {
        /// QQL statement(s), a path to a .qql file, or `-` for stdin
        query: String,
        /// Parameter in key=value format (can be specified multiple times)
        #[arg(long = "param", short = 'p')]
        params: Vec<String>,
        /// Path to JSON file containing parameter map or positional array
        #[arg(long = "params-file")]
        params_file: Option<PathBuf>,
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Quiet mode
        #[arg(long, short)]
        quiet: bool,
    },
    /// Check Qdrant connection health, the embedder, and collection dimensions
    Doctor {
        /// Optional query to triage (same as `qql check <query>`)
        #[arg(hide = true)]
        query: Option<String>,
        /// Parameter in key=value format (can be specified multiple times)
        #[arg(long = "param", short = 'p')]
        params: Vec<String>,
        /// Path to JSON file containing parameter map or positional array
        #[arg(long = "params-file")]
        params_file: Option<PathBuf>,
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Quiet mode
        #[arg(long, short)]
        quiet: bool,
    },
    /// Record Qdrant REST traffic while proxying it unchanged
    Record {
        /// Address to listen on (the app points here instead of Qdrant).
        /// Defaults to 6335 so it never collides with Qdrant's REST (6333) or
        /// gRPC (6334) ports.
        #[arg(long, default_value = "127.0.0.1:6335")]
        listen: std::net::SocketAddr,
        /// Upstream Qdrant REST base URL to forward to
        #[arg(long, default_value = "http://127.0.0.1:6333")]
        target: String,
        /// JSONL capture file (created/appended, fsynced per line)
        #[arg(long, default_value = "capture.jsonl")]
        out: PathBuf,
        /// Optional QQL capture file (converted at record time)
        #[arg(long)]
        qql_out: Option<PathBuf>,
    },
    /// Configure persistent CLI settings
    Config {
        #[command(subcommand)]
        command: Box<ConfigCommand>,
    },
    /// Show version
    Version,
}

#[derive(clap::Args)]
struct RestoreArgs {
    /// Dump file written by `qql dump`, or '-' for stdin
    file: String,
    /// Restore into this collection instead of the dumped one
    #[arg(long, value_name = "COLLECTION")]
    to: Option<String>,
    /// Drop the target collection first if it exists
    #[arg(long, conflicts_with = "resume")]
    recreate: bool,
    /// Continue an interrupted restore from its checkpoint
    #[arg(long)]
    resume: bool,
    /// Checkpoint path (default: `<file>.restore-checkpoint.json`)
    #[arg(long, value_name = "PATH")]
    checkpoint: Option<String>,
    /// Concurrent UPSERT batches
    #[arg(long, default_value_t = 1)]
    workers: usize,
    /// Max UPSERT requests per second across workers (0 = unlimited)
    #[arg(long, default_value_t = 0)]
    max_rps: u64,
    /// Output as JSON
    #[arg(long)]
    json: bool,
    /// Quiet mode
    #[arg(long, short)]
    quiet: bool,
}

#[derive(clap::Args)]
struct MigrateArgs {
    /// Source collection
    collection: String,
    /// Target collection name (defaults to the source name)
    #[arg(long = "to")]
    to: Option<String>,
    /// Target Qdrant URL (defaults to --url)
    #[arg(long)]
    target_url: Option<String>,
    /// Use the local edge backend as the target
    #[arg(long)]
    target_edge: bool,
    /// Use the local edge backend as the source (also implied by the global --edge flag)
    #[arg(long)]
    source_edge: bool,
    /// API key for the target cluster
    #[arg(long, env = "QDRANT_TARGET_API_KEY")]
    target_api_key: Option<String>,
    /// Scroll / upsert batch size
    #[arg(long, default_value_t = migrate::DEFAULT_BATCH_SIZE)]
    batch_size: u32,
    /// Concurrent upsert streams
    #[arg(long, default_value_t = migrate::DEFAULT_WORKERS)]
    workers: usize,
    /// Override target shard_number
    #[arg(long)]
    shard_number: Option<u64>,
    /// Override target replication_factor
    #[arg(long)]
    replication_factor: Option<u64>,
    /// Override sharding method
    #[arg(long, value_enum)]
    sharding_method: Option<migrate::ShardingMethod>,
    /// Apply quantization on CREATE (scalar, binary, product, turbo)
    #[arg(long, value_enum)]
    quantize: Option<CliQuantize>,
    /// Store quantized vectors on disk instead of RAM
    #[arg(long)]
    no_always_ram: bool,
    /// Scalar quantization quantile
    #[arg(long, default_value_t = 0.99)]
    quantize_quantile: f64,
    /// Product quantization compression
    #[arg(long, value_enum, default_value_t = migrate::ProductCompression::default())]
    quantize_compression: migrate::ProductCompression,
    /// Binary quantization encoding
    #[arg(long, value_enum, default_value_t = migrate::BinaryEncoding::default())]
    quantize_encoding: migrate::BinaryEncoding,
    /// Turbo quantization bits
    #[arg(long, value_enum, default_value_t = migrate::TurboBits::default())]
    quantize_bits: migrate::TurboBits,
    /// Fixed custom shard key for every upsert
    #[arg(long)]
    shard_key: Option<String>,
    /// Payload field used as the per-point custom shard key
    #[arg(long)]
    shard_key_field: Option<String>,
    /// Missing `--shard-key-field` policy: error, skip, or `default=<key>`
    #[arg(long, default_value = "error", value_parser = parse_on_missing_shard_key)]
    on_missing_shard_key: migrate::MissingShardKey,
    /// Optimizer indexing_threshold (KB) during bulk load
    #[arg(long, default_value_t = migrate::DEFAULT_BULK_INDEXING_THRESHOLD)]
    bulk_threshold_kb: u64,
    /// After verify, atomically point this alias at the target collection
    #[arg(long = "cutover")]
    cutover: Option<String>,
    /// After a successful, verified cutover, DROP the source collection
    #[arg(long, requires = "cutover", conflicts_with = "no_verify")]
    drop_source_after_cutover: bool,
    /// Restrict the source scroll (`city = 'berlin'`)
    #[arg(long = "where")]
    where_clause: Option<String>,
    /// Checkpoint file (default `.qql-migrate/<urls>__<collections>__<hash>.json`)
    #[arg(long)]
    checkpoint: Option<String>,
    /// Resume from an existing checkpoint
    #[arg(long)]
    resume: bool,
    /// Ignore any existing checkpoint and start over
    #[arg(long)]
    restart: bool,
    /// Print the plan and exit without writing
    #[arg(long)]
    dry_run: bool,
    /// Do not suppress HNSW during ingest
    #[arg(long)]
    no_fast_bulk: bool,
    /// Skip exact count verification
    #[arg(long)]
    no_verify: bool,
    /// Skip WAIT true on upserts (faster, weaker durability)
    #[arg(long)]
    no_wait: bool,
    /// DROP the target collection before creating it
    #[arg(long)]
    recreate: bool,
    /// Pause between ingest windows in milliseconds (throttles a loaded cluster)
    #[arg(long, default_value_t = migrate::DEFAULT_BATCH_DELAY_MS)]
    batch_delay_ms: u64,
    /// Maximum upsert batch requests per second across this process's workers
    /// (0 = unlimited; two concurrent migrates do not share the budget)
    #[arg(long, default_value_t = 0)]
    max_rps: u64,
    /// Output as JSON
    #[arg(long)]
    json: bool,
    /// Quiet mode
    #[arg(long, short)]
    quiet: bool,
}

/// Typed migrate endpoint: the edge data directory, or the remote URL.
fn endpoint_id(url: &str, edge: bool) -> Result<migrate::EndpointId, Box<dyn std::error::Error>> {
    if !edge {
        return Ok(migrate::EndpointId::remote(url));
    }
    #[cfg(feature = "edge")]
    let config = config::EdgeConfig::load()?.apply_environment();
    #[cfg(not(feature = "edge"))]
    let config = config::EdgeConfig::default();
    Ok(migrate::EndpointId::edge(config.data_dir))
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum CliQuantize {
    Scalar,
    Binary,
    Product,
    Turbo,
}

impl From<CliQuantize> for migrate::QuantizeKind {
    fn from(value: CliQuantize) -> Self {
        match value {
            CliQuantize::Scalar => Self::Scalar,
            CliQuantize::Binary => Self::Binary,
            CliQuantize::Product => Self::Product,
            CliQuantize::Turbo => Self::Turbo,
        }
    }
}

#[derive(clap::Subcommand)]
#[allow(clippy::large_enum_variant)]
enum ConfigCommand {
    /// Show active configuration and resolution sources
    Show {
        /// Output as JSON
        #[arg(long)]
        json: bool,
    },
    /// Get a single configuration value
    Get {
        /// Configuration key (url, api-key, embed-url, embed-model, embed-dim, rerank-endpoint, rerank-model)
        key: String,
    },
    /// Set a persistent configuration value
    Set {
        /// Configuration key (url, api-key, embed-url, embed-model, embed-dim, rerank-endpoint, rerank-model)
        key: String,
        /// Configuration value
        value: String,
    },
    /// Print path to the configuration file
    Path,
    /// Configure the local qdrant-edge backend used by --edge.
    ///
    /// Only the flags you pass are written; every other key in `edge.json`
    /// (including unknown/future ones) is preserved.
    Edge(Box<EdgeConfigArgs>),
}

/// `qql config edge` flags. Only the flags you pass are written.
#[derive(clap::Args)]
struct EdgeConfigArgs {
    /// Directory for persistent qdrant-edge data.
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Keep payloads in memory instead of persisting them to disk.
    #[arg(long, conflicts_with = "on_disk")]
    in_memory: bool,
    /// Persist payloads to disk (the default; flips an existing
    /// `--in-memory` config back).
    #[arg(long, conflicts_with = "in_memory")]
    on_disk: bool,
    /// WAL segment capacity in MiB for local edge shards (default: qdrant-edge 32 MiB).
    #[arg(long)]
    wal_segment_mb: Option<u64>,
    /// Embedding backend: fastembed (default) or an OpenAI-compatible HTTP endpoint.
    #[arg(long)]
    embedder: Option<String>,
    /// Local FastEmbed dense model name or alias.
    #[arg(long)]
    model: Option<String>,
    /// Offline sparse model for fastembed (e.g. splade, bge-m3).
    #[arg(long)]
    sparse_model: Option<String>,
    /// Offline multivector model for fastembed (e.g. bge-m3).
    #[arg(long)]
    multi_model: Option<String>,
    /// Offline CLIP vision model for fastembed (e.g. clip-vision).
    #[arg(long)]
    image_model: Option<String>,
    /// Offline cross-encoder model (e.g. bge-reranker-base).
    #[arg(long)]
    reranker_model: Option<String>,
    /// Directory used for downloaded FastEmbed models.
    #[arg(long)]
    cache_dir: Option<PathBuf>,
    /// Show model download progress.
    #[arg(long, conflicts_with = "no_show_download_progress")]
    show_download_progress: bool,
    /// Hide model download progress (flips an existing
    /// `--show-download-progress` config back).
    #[arg(long, conflicts_with = "show_download_progress")]
    no_show_download_progress: bool,
    /// OpenAI-compatible embedding endpoint used by the HTTP backend.
    #[arg(long)]
    embed_url: Option<String>,
    /// API key used by the HTTP embedding backend.
    #[arg(long)]
    embed_key: Option<String>,
    /// Model name sent to the HTTP embedding backend (default: nomic-embed-text).
    #[arg(long)]
    embed_model: Option<String>,
    /// Expected HTTP embedding dimension (default: 768).
    #[arg(long)]
    embed_dim: Option<usize>,
    /// Optional multi/ColBERT HTTP embedding endpoint.
    #[arg(long)]
    multi_embed_url: Option<String>,
    /// API key for the multi embedding endpoint.
    #[arg(long)]
    multi_embed_key: Option<String>,
    /// Multi/ColBERT model name for HTTP multi embeds.
    #[arg(long)]
    multi_embed_model: Option<String>,
    /// Per-token dimension for multi embeds (0 = skip check).
    #[arg(long)]
    multi_embed_dim: Option<usize>,
    /// Optional image/CLIP vision HTTP embedding endpoint.
    #[arg(long)]
    image_embed_url: Option<String>,
    /// API key for the image embedding endpoint.
    #[arg(long)]
    image_embed_key: Option<String>,
    /// Image/CLIP vision model name for HTTP image embeds.
    #[arg(long)]
    image_embed_model: Option<String>,
    /// Dense dimension for image embeds (CLIP = 512; 0 = use dense dim).
    #[arg(long)]
    image_embed_dim: Option<usize>,
}

impl From<EdgeConfigArgs> for config::EdgeConfigPatch {
    fn from(args: EdgeConfigArgs) -> Self {
        /// `--flag` / `--no-flag` pair → explicit value, or untouched.
        fn toggle(on: bool, off: bool) -> Option<bool> {
            match (on, off) {
                (true, _) => Some(true),
                (_, true) => Some(false),
                _ => None,
            }
        }
        Self {
            data_dir: args.data_dir,
            on_disk_payload: toggle(args.on_disk, args.in_memory),
            wal_segment_mb: args.wal_segment_mb,
            embedder: args.embedder,
            model: args.model,
            sparse_model: args.sparse_model,
            multi_model: args.multi_model,
            image_model: args.image_model,
            reranker_model: args.reranker_model,
            cache_dir: args.cache_dir,
            show_download_progress: toggle(
                args.show_download_progress,
                args.no_show_download_progress,
            ),
            embed_url: args.embed_url,
            embed_key: args.embed_key,
            embed_model: args.embed_model,
            embed_dimension: args.embed_dim,
            multi_embed_url: args.multi_embed_url,
            multi_embed_key: args.multi_embed_key,
            multi_embed_model: args.multi_embed_model,
            multi_embed_dimension: args.multi_embed_dim,
            image_embed_url: args.image_embed_url,
            image_embed_key: args.image_embed_key,
            image_embed_model: args.image_embed_model,
            image_embed_dimension: args.image_embed_dim,
        }
    }
}

#[derive(clap::Subcommand)]
enum EdgeCommand {
    /// Run qdrant-edge storage optimizers on a local collection
    ///
    /// qdrant-edge has no background optimizer: segments are merged and HNSW /
    /// sparse indexes are built only when this runs. Run it after bulk writes
    /// or when `qql doctor --edge` reports indexing lag.
    Optimize {
        /// Local edge collection to optimize
        collection: String,
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Quiet mode
        #[arg(long, short)]
        quiet: bool,
    },
    /// Seed a local edge collection from a remote Qdrant shard snapshot
    ///
    /// Streams the remote shard snapshot, unpacks it with the engine's snapshot
    /// API, verifies it, and swaps it into the local edge data directory. The
    /// snapshot carries the source collection's config, built HNSW indexes and
    /// quantized data, so nothing is re-indexed locally. An existing local
    /// collection is only replaced with --force.
    Bootstrap {
        /// Collection name (the local edge collection gets the same name)
        collection: String,
        /// Remote Qdrant base URL (defaults to --url / QDRANT_URL)
        #[arg(long = "from")]
        from: Option<String>,
        /// Remote API key (defaults to QDRANT_API_KEY)
        #[arg(long)]
        api_key: Option<String>,
        /// Remote shard id (default: the only shard of a single-shard collection)
        #[arg(long)]
        shard_id: Option<u32>,
        /// Replace an existing local collection directory
        #[arg(long)]
        force: bool,
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Quiet mode
        #[arg(long, short)]
        quiet: bool,
    },
}

/// Parse `--on-missing-shard-key`: `error`, `skip`, or `default=<key>`.
///
/// Clap validates at parse time (with completion-friendly flag errors) instead
/// of failing mid-migration.
fn parse_on_missing_shard_key(raw: &str) -> Result<migrate::MissingShardKey, String> {
    migrate::MissingShardKey::parse(raw)
}

fn print_migrate_result(
    source: &str,
    target: &str,
    stats: &migrate::MigrateStats,
    json: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "operation": "migrate",
                "source": source,
                "target": target,
                "written": stats.written,
                "skipped": stats.skipped,
                "batches": stats.batches,
                "source_count": stats.source_count,
                "target_count": stats.target_count,
                "verified": stats.verified,
                "resumed": stats.resumed,
                "dry_run": stats.dry_run,
                "cutover_alias": stats.cutover_alias,
                "source_dropped": stats.source_dropped,
                "create": stats.plan.create,
                "indexes": stats.plan.indexes.iter().map(|idx| idx.statement.as_str()).collect::<Vec<_>>(),
                "shard_keys": stats.plan.shard_keys,
                "restore_optimizers": stats.plan.restore_optimizers,
            })
        );
        return Ok(());
    }
    if stats.dry_run {
        println!(
            "Dry-run migrate '{source}' → '{target}' ({} source points)",
            stats.source_count
        );
        println!("{};", stats.plan.create);
        for idx in &stats.plan.indexes {
            println!("{};", idx);
        }
        for key in &stats.plan.shard_keys {
            println!("{};", key);
        }
        if let Some(restore) = &stats.plan.restore_optimizers {
            println!("-- after ingest:");
            println!("{};", restore);
        }
        return Ok(());
    }
    let verified = if stats.verified {
        "verified"
    } else {
        "unverified"
    };
    let resumed = if stats.resumed { ", resumed" } else { "" };
    println!(
        "Migrated '{source}' → '{target}' ({} written, {} skipped, {} batches, {verified}{resumed})",
        stats.written, stats.skipped, stats.batches
    );
    Ok(())
}

impl Command {
    /// Whether the command asked for machine-readable output (`--json`), so
    /// failures are reported as a JSON envelope on stdout.
    fn json(&self) -> bool {
        match self {
            Self::Lint { json, .. }
            | Self::Run { json, .. }
            | Self::Explain { json, .. }
            | Self::Dump { json, .. }
            | Self::Check { json, .. }
            | Self::Doctor { json, .. } => *json,
            Self::Migrate(args) => args.json,
            Self::Restore(args) => args.json,
            Self::Edge { command } => match command.as_ref() {
                EdgeCommand::Optimize { json, .. } | EdgeCommand::Bootstrap { json, .. } => *json,
            },
            Self::Config { command } => {
                matches!(command.as_ref(), ConfigCommand::Show { json: true })
            }
            Self::Setup { .. }
            | Self::Repl { .. }
            | Self::Convert { .. }
            | Self::Fmt { .. }
            | Self::Record { .. }
            | Self::Version => false,
        }
    }
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            // Help / version and plain usage errors keep clap's own output
            // (exit 2 for usage). With `--json`, usage errors become the
            // same JSON envelope as runtime failures.
            let wants_json = std::env::args_os().any(|arg| arg == "--json");
            if !error.use_stderr() || !wants_json {
                error.exit();
            }
            let usage = output::UsageError::new(error.render().to_string().trim().to_string());
            return std::process::ExitCode::from(output::report_error(&usage, true));
        }
    };
    let json = cli.command.as_ref().is_some_and(Command::json);
    match run(cli).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => std::process::ExitCode::from(output::report_error(error.as_ref(), json)),
    }
}

async fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let use_edge = cli.edge;
    let config = qql::config::QqlConfig::load()
        .ok()
        .flatten()
        .unwrap_or_default();
    let url = cli
        .url
        .clone()
        .or_else(|| std::env::var("QDRANT_URL").ok())
        .or_else(|| (!config.url.trim().is_empty()).then_some(config.url.clone()))
        .unwrap_or_else(|| "http://localhost:6333".to_string());
    // `--api-key` / `QDRANT_API_KEY` (resolved by clap) travels with the
    // backend handle; the process environment is never mutated at runtime.
    let api_key = cli.api_key.clone();
    let backend = commands::Backend {
        url: &url,
        edge: use_edge,
        api_key: api_key.as_deref(),
    };

    match cli.command.unwrap_or_else(|| Command::Repl {
        params: Vec::new(),
        params_file: None,
    }) {
        Command::Setup {
            embed_url,
            embed_model,
            embed_dim,
            non_interactive,
        } => {
            commands::handle_setup(commands::SetupOptions {
                url: cli.url,
                api_key: cli.api_key,
                embed_url,
                embed_model,
                embed_dim,
                edge: use_edge,
                non_interactive,
            })
            .await
        }
        Command::Lint {
            file,
            fix,
            params,
            params_file,
            json,
            quiet,
        } => {
            let lint_params = params::collect(&params, params_file.as_deref())?;
            commands::handle_lint(file.as_deref(), fix, lint_params.as_ref(), json, quiet)
        }
        Command::Run {
            query,
            params,
            params_file,
            json,
            quiet,
            stop_on_error,
        } => {
            let exec_params = params::collect(&params, params_file.as_deref())?;
            commands::handle_run_smart(
                backend,
                &query,
                exec_params.as_ref(),
                stop_on_error,
                json,
                quiet,
            )
            .await
        }
        Command::Explain {
            query,
            analyze,
            params,
            params_file,
            json,
            quiet,
        } => {
            let exec_params = params::collect(&params, params_file.as_deref())?;
            let (source, _label) = input::read_query(&query)?;
            if analyze {
                commands::handle_explain_analyze(
                    backend,
                    &source,
                    exec_params.as_ref(),
                    json,
                    quiet,
                )
                .await
            } else {
                commands::handle_explain(&source, exec_params.as_ref(), json, quiet)
            }
        }
        Command::Repl {
            params,
            params_file,
        } => {
            let repl_params = params::collect(&params, params_file.as_deref())?;
            commands::handle_connect(backend, repl_params.as_ref()).await
        }
        Command::Convert {
            file,
            collection,
            var,
            out,
            check,
        } => {
            let vars = commands::parse_convert_vars(&var)?;
            commands::handle_convert(commands::ConvertArgs {
                path: file.as_deref(),
                collection: collection.as_deref(),
                vars: &vars,
                out: out.as_deref(),
                check,
            })
        }
        Command::Fmt { file, check, write } => commands::handle_fmt(file.as_deref(), check, write),
        Command::Dump {
            collection,
            output,
            batch_size,
            schema_only,
            where_clause,
            shard_key,
            bulk_threshold_kb,
            json,
            quiet,
        } => {
            let progress = progress::SharedProgress::stderr(!json && !quiet);
            let on_progress = |p: dump::DumpProgress| {
                progress.update(format!(
                    "Dumped {} points ({} batches)...",
                    p.written, p.batches
                ));
            };
            let dump_opts = dump::DumpOptions {
                collection: &collection,
                output: &output,
                batch_size,
                schema_only,
                bulk_threshold_kb,
                where_clause: where_clause.as_deref(),
                shard_key: shard_key.as_deref(),
            };
            let stats =
                commands::handle_dump(backend, &dump_opts, progress.callback(&on_progress)).await;
            progress.finish();
            let stats = stats?;
            let msg = format!(
                "Dumped collection '{}' to {} ({} written, {} skipped, {} batches)",
                collection, output, stats.written, stats.skipped, stats.batches
            );
            let report = if json {
                let response = output::DumpResponse {
                    ok: true,
                    operation: "dump",
                    collection: &collection,
                    output: &output,
                    written: stats.written,
                    skipped: stats.skipped,
                    batches: stats.batches,
                    message: &msg,
                };
                serde_json::to_string(&response)?
            } else {
                msg
            };
            // A stdout dump owns stdout: the summary goes to stderr.
            if dump_opts.to_stdout() {
                if json || !quiet {
                    eprintln!("{report}");
                }
            } else {
                println!("{report}");
            }
            Ok(())
        }
        Command::Restore(args) => {
            let args = *args;
            let opts = restore::RestoreOptions {
                to: args.to,
                recreate: args.recreate,
                resume: args.resume,
                checkpoint: args.checkpoint,
                workers: args.workers,
                max_rps: args.max_rps,
                ..restore::RestoreOptions::new(args.file)
            };
            let progress_enabled = !args.json && !args.quiet && progress::stderr_is_tty();
            let progress =
                std::sync::Mutex::new(progress::Progress::new(progress_enabled, std::io::stderr()));
            let progress_fn = |s: &restore::RestoreStats| {
                if let Ok(mut progress) = progress.lock() {
                    progress.update(format!(
                        "Restored {} points ({} batches, {} DDL)...",
                        s.points, s.batches, s.ddl
                    ));
                }
            };
            let progress_cb: Option<restore::RestoreProgress<'_>> = if progress_enabled {
                Some(&progress_fn)
            } else {
                None
            };
            let stats = commands::handle_restore(backend, &opts, progress_cb).await?;
            if let Ok(mut progress) = progress.lock() {
                progress.finish();
            }
            let resumed = if stats.resumed > 0 {
                format!(", resumed after {} statements", stats.resumed)
            } else {
                String::new()
            };
            let msg = format!(
                "Restored '{}' into '{}' ({} points in {} batches, {} DDL statements{resumed})",
                stats.source_collection,
                stats.target_collection,
                stats.points,
                stats.batches,
                stats.ddl
            );
            if args.json {
                let mut value = serde_json::to_value(&stats)?;
                if let Some(obj) = value.as_object_mut() {
                    obj.insert("ok".into(), true.into());
                    obj.insert("operation".into(), "restore".into());
                    obj.insert("message".into(), msg.into());
                }
                println!("{value}");
            } else if !args.quiet {
                println!("{msg}");
            }
            Ok(())
        }
        Command::Migrate(args) => {
            let args = *args;
            let target_collection = args.to.unwrap_or_else(|| args.collection.clone());
            let target_url = args.target_url.unwrap_or_else(|| url.clone());
            let source_edge = use_edge || args.source_edge;
            let source_id = endpoint_id(&url, source_edge)?;
            let target_id = endpoint_id(&target_url, args.target_edge)?;
            let checkpoint = args.checkpoint.unwrap_or_else(|| {
                migrate::default_checkpoint_path(
                    &source_id,
                    &args.collection,
                    &target_id,
                    &target_collection,
                )
            });
            let quantize = args.quantize.map(|kind| {
                let mut spec = migrate::QuantizeSpec::new(kind.into());
                spec.always_ram = !args.no_always_ram;
                spec.quantile = args.quantize_quantile;
                spec.compression = args.quantize_compression;
                spec.encoding = args.quantize_encoding;
                spec.bits = args.quantize_bits;
                spec
            });
            let opts = migrate::MigrateOptions {
                source_collection: args.collection.clone(),
                target_collection: target_collection.clone(),
                source: source_id,
                target: target_id,
                batch_size: args.batch_size,
                workers: args.workers,
                shard_number: args.shard_number,
                replication_factor: args.replication_factor,
                sharding_method: args.sharding_method,
                quantize,
                shard_key: args.shard_key,
                shard_key_field: args.shard_key_field,
                missing_shard_key: args.on_missing_shard_key,
                bulk_indexing_threshold: args.bulk_threshold_kb,
                cutover_alias: args.cutover,
                drop_source_after_cutover: args.drop_source_after_cutover,
                where_clause: args.where_clause,
                checkpoint_path: checkpoint,
                resume: args.resume,
                restart: args.restart,
                dry_run: args.dry_run,
                fast_bulk: !args.no_fast_bulk,
                verify: !args.no_verify,
                wait: !args.no_wait,
                recreate: args.recreate,
                batch_delay_ms: args.batch_delay_ms,
                max_rps: args.max_rps,
            };
            let progress =
                progress::SharedProgress::stderr(!args.json && !args.quiet && !args.dry_run);
            let on_progress = |p: migrate::MigrateProgress| {
                progress.update(format!(
                    "[{}] {} - {} / {} points ({} batches)...",
                    p.phase, p.collection, p.written, p.source_count, p.batches
                ));
            };
            let stats = commands::handle_migrate(
                &url,
                source_edge,
                api_key.clone(),
                &target_url,
                args.target_edge,
                // Same fallback as before: the target reuses the source key
                // unless QDRANT_TARGET_API_KEY / --target-api-key is set.
                args.target_api_key.or_else(|| api_key.clone()),
                opts,
                progress.callback(&on_progress),
            )
            .await;
            progress.finish();
            let stats = stats?;
            print_migrate_result(&args.collection, &target_collection, &stats, args.json)?;
            Ok(())
        }
        Command::Edge { command } => match *command {
            EdgeCommand::Optimize {
                collection,
                json,
                quiet,
            } => {
                #[cfg(feature = "edge")]
                {
                    commands::handle_edge_optimize(&collection, json, quiet).await
                }
                #[cfg(not(feature = "edge"))]
                {
                    let _ = (collection, json, quiet);
                    Err(
                        "edge support is not installed (this binary is standard edition); install the full edition with: curl -fsSL https://qql.veristamp.in/install.sh | bash -s -- --full (or cargo install qql-cli --locked --features full)"
                            .into(),
                    )
                }
            }
            EdgeCommand::Bootstrap {
                collection,
                from,
                api_key: remote_key,
                shard_id,
                force,
                json,
                quiet,
            } => {
                #[cfg(feature = "edge")]
                {
                    let from = from.unwrap_or_else(|| url.clone());
                    commands::handle_edge_bootstrap(
                        &from,
                        remote_key.or_else(|| api_key.clone()),
                        &collection,
                        shard_id,
                        force,
                        json,
                        quiet,
                    )
                    .await
                }
                #[cfg(not(feature = "edge"))]
                {
                    let _ = (collection, from, remote_key, shard_id, force, json, quiet);
                    Err(
                        "edge support is not installed (this binary is standard edition); install the full edition with: curl -fsSL https://qql.veristamp.in/install.sh | bash -s -- --full (or cargo install qql-cli --locked --features full)"
                            .into(),
                    )
                }
            }
        },
        Command::Doctor {
            query,
            params,
            params_file,
            json,
            quiet,
        } => {
            let doc_params = params::collect(&params, params_file.as_deref())?;
            let source = query.as_deref().map(input::read_query).transpose()?;
            commands::handle_doctor(
                backend,
                source.as_ref().map(|(text, _)| text.as_str()),
                doc_params.as_ref(),
                json,
                quiet,
            )
            .await
        }
        Command::Check {
            query,
            params,
            params_file,
            json,
            quiet,
        } => {
            let check_params = params::collect(&params, params_file.as_deref())?;
            let (source, _label) = input::read_query(&query)?;
            commands::handle_check(backend, &source, check_params.as_ref(), json, quiet).await
        }
        Command::Record {
            listen,
            target,
            out,
            qql_out,
        } => record::run(record::RecordOptions {
            listen,
            target,
            out,
            qql_out,
        })
        .await
        .map_err(|e| e as Box<dyn std::error::Error>),
        Command::Config { command } => match *command {
            ConfigCommand::Show { json } => commands::handle_config_show(json),
            ConfigCommand::Get { key } => commands::handle_config_get(&key),
            ConfigCommand::Set { key, value } => commands::handle_config_set(&key, &value),
            ConfigCommand::Path => commands::handle_config_path(),
            ConfigCommand::Edge(args) => commands::handle_configure_edge((*args).into()),
        },
        Command::Version => commands::handle_version(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_definition_is_valid() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }

    #[test]
    fn check_is_a_real_subcommand_and_record_avoids_qdrant_ports() {
        let cli = Cli::try_parse_from(["qql", "check", "SHOW COLLECTIONS;", "--json"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Check { json: true, .. })
        ));
        let cli = Cli::try_parse_from(["qql", "doctor"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Doctor { query: None, .. })
        ));
        let cli = Cli::try_parse_from(["qql", "record"]).unwrap();
        let Some(Command::Record { listen, .. }) = cli.command else {
            panic!("record parses");
        };
        assert_eq!(listen.to_string(), "127.0.0.1:6335");
    }

    #[test]
    fn config_edge_flags_flatten_into_patch() {
        let cli = Cli::try_parse_from([
            "qql",
            "config",
            "edge",
            "--in-memory",
            "--no-show-download-progress",
            "--embed-dim",
            "512",
        ])
        .unwrap();
        let Some(Command::Config { command }) = cli.command else {
            panic!("config parses");
        };
        let ConfigCommand::Edge(args) = *command else {
            panic!("config edge parses");
        };
        let patch: config::EdgeConfigPatch = (*args).into();
        assert_eq!(patch.on_disk_payload, Some(false));
        assert_eq!(patch.show_download_progress, Some(false));
        assert_eq!(patch.embed_dimension, Some(512));
        assert_eq!(patch.model, None);
    }

    #[test]
    fn json_flag_detection_covers_nested_commands() {
        let cli = Cli::try_parse_from(["qql", "edge", "optimize", "c", "--json"]).unwrap();
        assert!(cli.command.as_ref().is_some_and(Command::json));
        let cli = Cli::try_parse_from(["qql", "fmt"]).unwrap();
        assert!(!cli.command.as_ref().is_some_and(Command::json));
    }

    #[test]
    fn test_explain_binds_rows_params() {
        // Whole-point placeholders bind on the AST, so explain accepts the
        // same `:rows` batch files as run (no string splicing).
        let params = serde_json::json!({"rows": [{"id": 1}]});
        commands::handle_explain(
            "UPSERT INTO docs VALUES :rows WAIT true;",
            Some(&params),
            true,
            true,
        )
        .unwrap();
    }

    #[cfg(feature = "edge")]
    #[test]
    fn wal_segment_capacity_scales_mib_and_rejects_zero() {
        // Single source of truth lives in `qql-edge`; the CLI calls it directly.
        assert_eq!(qql_edge::wal_segment_capacity_bytes(None).unwrap(), None);
        assert!(qql_edge::wal_segment_capacity_bytes(Some(0)).is_err());
        assert_eq!(
            qql_edge::wal_segment_capacity_bytes(Some(4)).unwrap(),
            Some(4 * 1024 * 1024)
        );
    }

    fn parse_migrate(extra: &[&str]) -> Result<MigrateArgs, clap::Error> {
        let mut argv = vec!["qql", "migrate", "docs"];
        argv.extend_from_slice(extra);
        let cli = Cli::try_parse_from(argv)?;
        match cli.command {
            Some(Command::Migrate(args)) => Ok(*args),
            _ => panic!("expected the migrate subcommand"),
        }
    }

    #[test]
    fn migrate_rejects_invalid_quantize_and_sharding_values_at_parse_time() {
        for bad in [
            ["--quantize-compression", "x3"],
            ["--quantize-encoding", "three_bits"],
            ["--quantize-bits", "3"],
            ["--sharding-method", "random"],
        ] {
            let err = parse_migrate(&bad)
                .err()
                .expect("invalid value must fail parsing");
            assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue, "{bad:?}");
        }
    }

    #[test]
    fn migrate_parses_typed_quantize_and_sharding_values() {
        let args = parse_migrate(&[
            "--quantize",
            "turbo",
            "--quantize-compression",
            "x32",
            "--quantize-encoding",
            "one_and_half_bits",
            "--quantize-bits",
            "1.5",
            "--sharding-method",
            "custom",
        ])
        .expect("valid flags");
        assert_eq!(args.quantize_compression, migrate::ProductCompression::X32);
        assert_eq!(
            args.quantize_encoding,
            migrate::BinaryEncoding::OneAndHalfBits
        );
        assert_eq!(args.quantize_bits, migrate::TurboBits::OneAndHalf);
        assert_eq!(args.sharding_method, Some(migrate::ShardingMethod::Custom));

        let defaults = parse_migrate(&[]).expect("defaults");
        assert_eq!(
            defaults.quantize_compression,
            migrate::ProductCompression::X16
        );
        assert_eq!(defaults.quantize_encoding, migrate::BinaryEncoding::OneBit);
        assert_eq!(defaults.quantize_bits, migrate::TurboBits::Two);
    }

    #[test]
    fn migrate_rejects_drop_source_without_verify_at_parse_time() {
        let err = parse_migrate(&[
            "--cutover",
            "docs_live",
            "--drop-source-after-cutover",
            "--no-verify",
        ])
        .err()
        .expect("--no-verify + --drop-source-after-cutover must fail");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
        parse_migrate(&["--drop-source-after-cutover"])
            .err()
            .expect("--drop-source-after-cutover requires --cutover");
    }

    #[test]
    fn edge_endpoint_differs_from_remote_url() {
        let remote = endpoint_id("http://localhost:6333", false).expect("remote");
        let edge = endpoint_id("http://localhost:6333", true).expect("edge");
        assert_ne!(remote, edge);
        assert!(matches!(edge, migrate::EndpointId::Edge(_)));
    }
}
