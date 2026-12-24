//! `qql restore`: replay a `qql dump` script into a collection.
//!
//! Unlike `qql run` (which reads the whole script and continues past errors),
//! restore is a loader:
//!
//! - **Streaming.** Statements are read from the file (or stdin for `-`) one
//!   chunk at a time and parsed once; a multi-GB dump is never held in one
//!   `String`.
//! - **Fail-closed.** Only dump statements are accepted (`CREATE COLLECTION`,
//!   `CREATE INDEX`, `CREATE SHARD KEY`, `ALTER COLLECTION`, `UPSERT`). Any
//!   DDL failure stops the restore.
//! - **Retarget.** `--to <collection>` rewrites the parsed AST's collection, so
//!   the old name is never re-emitted.
//! - **Throughput.** `UPSERT` batches run `--workers` at a time under the
//!   migrate [`Pacer`] (`--max-rps`) and jittered [`retry`] / circuit.
//! - **Resumable.** After each DDL statement and upsert window an atomic
//!   checkpoint records how many statements are applied; `--resume` skips
//!   them.

use std::collections::VecDeque;
use std::error::Error;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use qql::executor::Executor;
use qql_core::ast::Stmt;
use qql_core::lexer::Lexer;
use qql_core::parser::Parser;
use qql_core::token::TokenKind;
use serde::{Deserialize, Serialize};

use crate::migrate::pacer::Pacer;
use crate::migrate::retry::{Circuit, retry};

/// Input path that reads the dump from stdin.
pub const STDIN_PATH: &str = "-";
const CHECKPOINT_VERSION: u32 = 1;

/// `qql restore` inputs.
#[derive(Debug, Clone)]
pub struct RestoreOptions {
    /// Dump file, or [`STDIN_PATH`] (`-`) for stdin.
    pub file: String,
    /// Restore into this collection instead of the dumped one.
    pub to: Option<String>,
    /// Drop an existing target collection first.
    pub recreate: bool,
    /// Continue from the checkpoint of an interrupted restore.
    pub resume: bool,
    /// Checkpoint path (default: `<file>.restore-checkpoint.json`).
    pub checkpoint: Option<String>,
    /// Concurrent `UPSERT` batches (>= 1).
    pub workers: usize,
    /// Max `UPSERT` requests per second across workers (0 = unlimited).
    pub max_rps: u64,
}

impl RestoreOptions {
    /// Sequential, unthrottled restore of `file` into its dumped collection.
    pub fn new(file: impl Into<String>) -> Self {
        Self {
            file: file.into(),
            to: None,
            recreate: false,
            resume: false,
            checkpoint: None,
            workers: 1,
            max_rps: 0,
        }
    }

    fn reads_stdin(&self) -> bool {
        self.file == STDIN_PATH
    }

    /// Checkpoint path, if this restore keeps one.
    ///
    /// Stdin restores only checkpoint when `--checkpoint` is explicit (and
    /// cannot `--resume`: a stream cannot be fingerprinted or re-read).
    pub fn checkpoint_path(&self) -> Option<PathBuf> {
        match (&self.checkpoint, self.reads_stdin()) {
            (Some(path), _) => Some(PathBuf::from(path)),
            (None, true) => None,
            (None, false) => Some(PathBuf::from(format!(
                "{}.restore-checkpoint.json",
                self.file
            ))),
        }
    }
}

/// Outcome of a restore run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RestoreStats {
    /// Collection the dump was taken from.
    pub source_collection: String,
    /// Collection written to.
    pub target_collection: String,
    /// Statements executed by this run.
    pub statements: usize,
    /// DDL statements executed by this run.
    pub ddl: usize,
    /// `UPSERT` batches executed by this run.
    pub batches: usize,
    /// Points upserted by this run.
    pub points: usize,
    /// Statements skipped because a checkpoint marked them applied.
    pub resumed: usize,
}

/// Progress callback payload (after each DDL statement / upsert window).
pub type RestoreProgress<'a> = &'a (dyn Fn(&RestoreStats) + Sync);

/// Replay `opts.file` against `executor`.
pub async fn restore(
    executor: &Executor,
    opts: &RestoreOptions,
    progress: Option<RestoreProgress<'_>>,
) -> Result<RestoreStats, Box<dyn Error>> {
    let reader: Box<dyn BufRead> = if opts.reads_stdin() {
        Box::new(BufReader::new(std::io::stdin()))
    } else {
        let file = File::open(&opts.file)
            .map_err(|err| format!("cannot open dump '{}': {err}", opts.file))?;
        Box::new(BufReader::new(file))
    };
    restore_from(executor, opts, StatementReader::new(reader), progress).await
}

fn validate(opts: &RestoreOptions) -> Result<(), Box<dyn Error>> {
    if opts.workers == 0 {
        return Err("--workers must be >= 1".into());
    }
    if opts.recreate && opts.resume {
        return Err("--recreate and --resume cannot be used together".into());
    }
    if opts.resume && opts.reads_stdin() {
        return Err("--resume needs a dump file; stdin cannot be re-read".into());
    }
    if let Some(to) = &opts.to
        && to.trim().is_empty()
    {
        return Err("--to collection name is empty".into());
    }
    Ok(())
}

/// Checkpoint of an interrupted restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct RestoreCheckpoint {
    version: u32,
    /// Dump file as given on the command line.
    file: String,
    /// Dump size in bytes when the checkpoint was written (stale-file guard).
    file_len: Option<u64>,
    target_collection: String,
    /// Statements (0-based ordinal) fully applied: resume starts here.
    next_statement: usize,
}

fn file_len(opts: &RestoreOptions) -> Option<u64> {
    (!opts.reads_stdin())
        .then(|| std::fs::metadata(&opts.file).ok().map(|m| m.len()))
        .flatten()
}

fn load_checkpoint(path: &Path) -> Result<Option<RestoreCheckpoint>, Box<dyn Error>> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let cp: RestoreCheckpoint = serde_json::from_slice(&bytes)
                .map_err(|err| format!("invalid restore checkpoint '{}': {err}", path.display()))?;
            if cp.version != CHECKPOINT_VERSION {
                return Err(format!(
                    "restore checkpoint '{}' has version {} (expected {CHECKPOINT_VERSION})",
                    path.display(),
                    cp.version
                )
                .into());
            }
            Ok(Some(cp))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("cannot read checkpoint '{}': {err}", path.display()).into()),
    }
}

/// Resume point from `--resume`, validated against this run.
fn resume_point(opts: &RestoreOptions) -> Result<Option<RestoreCheckpoint>, Box<dyn Error>> {
    if !opts.resume {
        return Ok(None);
    }
    let path = opts
        .checkpoint_path()
        .ok_or("--resume needs a checkpoint path")?;
    let cp = load_checkpoint(&path)?.ok_or_else(|| {
        format!(
            "--resume: no checkpoint at '{}' (run without --resume to start a fresh restore)",
            path.display()
        )
    })?;
    if cp.file_len.is_some() && cp.file_len != file_len(opts) {
        return Err(format!(
            "--resume: dump '{}' changed since checkpoint '{}' was written",
            opts.file,
            path.display()
        )
        .into());
    }
    if let Some(to) = &opts.to
        && to != &cp.target_collection
    {
        return Err(format!(
            "--resume: checkpoint targets '{}', not '{to}'",
            cp.target_collection
        )
        .into());
    }
    Ok(Some(cp))
}

/// What the restore loop does with one statement.
enum Kind {
    Ddl,
    Upsert { points: usize },
}

fn classify(stmt: &Stmt) -> Result<Kind, String> {
    match stmt {
        Stmt::Upsert(upsert) => Ok(Kind::Upsert {
            points: upsert.points.len(),
        }),
        Stmt::CreateCollection(_)
        | Stmt::CreateIndex(_)
        | Stmt::CreateShardKey(_)
        | Stmt::AlterCollection(_) => Ok(Kind::Ddl),
        other => Err(format!(
            "{} is not a dump statement; restore replays only CREATE COLLECTION / CREATE INDEX / CREATE SHARD KEY / ALTER COLLECTION / UPSERT (use `qql run` for arbitrary scripts)",
            statement_label(other)
        )),
    }
}

fn statement_label(stmt: &Stmt) -> &'static str {
    match stmt {
        Stmt::Upsert(_) => "UPSERT",
        Stmt::CreateCollection(_) => "CREATE COLLECTION",
        Stmt::CreateIndex(_) => "CREATE INDEX",
        Stmt::CreateShardKey(_) => "CREATE SHARD KEY",
        Stmt::AlterCollection(_) => "ALTER COLLECTION",
        Stmt::DropCollection(_) => "DROP COLLECTION",
        Stmt::DropIndex(_) => "DROP INDEX",
        Stmt::DropShardKey(_) => "DROP SHARD KEY",
        Stmt::Delete(_) => "DELETE",
        _ => "this statement",
    }
}

/// The collection a dump statement targets (mutable, for `--to`).
fn collection_mut(stmt: &mut Stmt) -> Option<&mut String> {
    match stmt {
        Stmt::Upsert(s) => Some(&mut s.collection),
        Stmt::CreateCollection(s) => Some(&mut s.collection),
        Stmt::CreateIndex(s) => Some(&mut s.collection),
        Stmt::CreateShardKey(s) => Some(&mut s.collection),
        Stmt::AlterCollection(s) => Some(&mut s.collection),
        _ => None,
    }
}

/// Check that `stmt` targets the dump's single source collection and rewrite
/// it to `target`. Returns the source collection seen so far.
pub(crate) fn retarget(
    stmt: &mut Stmt,
    source: &mut Option<String>,
    target: Option<&str>,
) -> Result<(), String> {
    let label = statement_label(stmt);
    let collection = collection_mut(stmt).ok_or_else(|| format!("{label} has no collection"))?;
    match source {
        None => *source = Some(collection.clone()),
        Some(seen) if seen != collection => {
            return Err(format!(
                "dump mixes collections ('{seen}' and '{collection}'); restore replays one collection"
            ));
        }
        Some(_) => {}
    }
    if let Some(target) = target {
        *collection = target.to_string();
    }
    Ok(())
}

/// Statement position in the dump, for error messages.
#[derive(Debug, Clone, Copy)]
struct Pos {
    ordinal: usize,
    line: usize,
}

/// Executes statements with checkpointing; holds the pending upsert window.
struct Runner<'a> {
    executor: &'a Executor,
    opts: &'a RestoreOptions,
    checkpoint: Option<PathBuf>,
    pacer: Option<Pacer>,
    circuit: Circuit,
    window: Vec<(Stmt, usize, Pos)>,
    stats: RestoreStats,
    progress: Option<RestoreProgress<'a>>,
    target_checked: bool,
    resumed: bool,
}

impl Runner<'_> {
    /// First executed statement: make sure the target is in the right state.
    async fn check_target(&mut self) -> Result<(), Box<dyn Error>> {
        if self.target_checked {
            return Ok(());
        }
        self.target_checked = true;
        let target = self.stats.target_collection.clone();
        let ops = self.executor.ops();
        let exists = ops.collection_exists(&target).await?;
        if self.resumed {
            if !exists {
                return Err(format!(
                    "--resume: target collection '{target}' no longer exists; restart without --resume"
                )
                .into());
            }
        } else if exists {
            if !self.opts.recreate {
                return Err(format!(
                    "target collection '{target}' already exists; pass --recreate to replace it, --to <name> to restore elsewhere, or --resume to continue an interrupted restore"
                )
                .into());
            }
            ops.delete_collection(&target).await?;
        }
        Ok(())
    }

    async fn ddl(&mut self, stmt: Stmt, pos: Pos) -> Result<(), Box<dyn Error>> {
        self.flush().await?;
        self.check_target().await?;
        let label = statement_label(&stmt);
        self.executor.execute_node(stmt).await.map_err(|err| {
            format!(
                "statement #{} ({label}, line {}) failed: {err}; restore stopped",
                pos.ordinal + 1,
                pos.line
            )
        })?;
        self.stats.statements += 1;
        self.stats.ddl += 1;
        self.save(pos.ordinal + 1)?;
        self.report();
        Ok(())
    }

    async fn upsert(&mut self, stmt: Stmt, points: usize, pos: Pos) -> Result<(), Box<dyn Error>> {
        self.window.push((stmt, points, pos));
        if self.window.len() >= self.opts.workers {
            self.flush().await?;
        }
        Ok(())
    }

    /// Run the pending upsert window concurrently, then checkpoint past it.
    async fn flush(&mut self) -> Result<(), Box<dyn Error>> {
        if self.window.is_empty() {
            return Ok(());
        }
        self.check_target().await?;
        let window = std::mem::take(&mut self.window);
        let Some(next) = window.last().map(|(_, _, pos)| pos.ordinal + 1) else {
            return Ok(());
        };
        let futs: Vec<UpsertFut<'_>> = window
            .iter()
            .map(|(stmt, _, pos)| Box::pin(self.upsert_one(stmt, *pos)) as UpsertFut<'_>)
            .collect();
        join_all(futs).await?;
        self.stats.statements += window.len();
        self.stats.batches += window.len();
        self.stats.points += window.iter().map(|(_, points, _)| points).sum::<usize>();
        self.save(next)?;
        self.report();
        Ok(())
    }

    async fn upsert_one(&self, stmt: &Stmt, pos: Pos) -> Result<(), Box<dyn Error>> {
        if let Some(pacer) = &self.pacer {
            pacer.acquire().await;
        }
        retry(&self.circuit, self.pacer.as_ref(), || async {
            self.executor
                .execute_node(stmt.clone())
                .await
                .map(|_| ())
                .map_err(|err| Box::new(err) as Box<dyn Error>)
        })
        .await
        .map_err(|err| {
            format!(
                "statement #{} (UPSERT, line {}) failed: {err}; resume with --resume",
                pos.ordinal + 1,
                pos.line
            )
            .into()
        })
    }

    fn save(&self, next_statement: usize) -> Result<(), Box<dyn Error>> {
        let Some(path) = &self.checkpoint else {
            return Ok(());
        };
        let cp = RestoreCheckpoint {
            version: CHECKPOINT_VERSION,
            file: self.opts.file.clone(),
            file_len: file_len(self.opts),
            target_collection: self.stats.target_collection.clone(),
            next_statement,
        };
        crate::migrate::write_atomic(path, &serde_json::to_vec_pretty(&cp)?)?;
        Ok(())
    }

    fn report(&self) {
        if let Some(cb) = self.progress {
            cb(&self.stats);
        }
    }
}

type UpsertFut<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), Box<dyn Error>>> + 'a>>;

fn join_all(mut futs: Vec<UpsertFut<'_>>) -> UpsertFut<'_> {
    Box::pin(async move {
        match futs.len() {
            0 => Ok(()),
            1 => futs.remove(0).await,
            n => {
                let right = futs.split_off(n / 2);
                let (a, b) = tokio::join!(join_all(futs), join_all(right));
                a?;
                b
            }
        }
    })
}

/// Restore from an already-open statement stream.
pub(crate) async fn restore_from<R: BufRead>(
    executor: &Executor,
    opts: &RestoreOptions,
    mut reader: StatementReader<R>,
    progress: Option<RestoreProgress<'_>>,
) -> Result<RestoreStats, Box<dyn Error>> {
    validate(opts)?;
    let resume = resume_point(opts)?;
    let skip = resume.as_ref().map_or(0, |cp| cp.next_statement);
    let mut runner = Runner {
        executor,
        opts,
        checkpoint: opts.checkpoint_path(),
        pacer: Pacer::new(opts.max_rps),
        circuit: Circuit::default(),
        window: Vec::new(),
        stats: RestoreStats::default(),
        progress,
        target_checked: false,
        resumed: resume.is_some(),
    };

    let mut source: Option<String> = None;
    let mut ordinal = 0usize;
    while let Some((mut stmt, line)) = reader.next_statement()? {
        let pos = Pos { ordinal, line };
        ordinal += 1;
        let kind = classify(&stmt)
            .map_err(|err| format!("statement #{} (line {line}): {err}", pos.ordinal + 1))?;
        retarget(&mut stmt, &mut source, opts.to.as_deref())
            .map_err(|err| format!("statement #{} (line {line}): {err}", pos.ordinal + 1))?;
        if runner.stats.source_collection.is_empty()
            && let Some(source) = &source
        {
            runner.stats.source_collection = source.clone();
            runner.stats.target_collection = opts.to.clone().unwrap_or_else(|| source.clone());
            if let Some(cp) = &resume
                && cp.target_collection != runner.stats.target_collection
            {
                return Err(format!(
                    "--resume: checkpoint targets '{}', but this dump restores into '{}'",
                    cp.target_collection, runner.stats.target_collection
                )
                .into());
            }
        }
        if pos.ordinal < skip {
            runner.stats.resumed += 1;
            continue;
        }
        match kind {
            Kind::Ddl => runner.ddl(stmt, pos).await?,
            Kind::Upsert { points } => runner.upsert(stmt, points, pos).await?,
        }
    }
    runner.flush().await?;
    if source.is_none() {
        return Err(format!("'{}' contains no statements to restore", opts.file).into());
    }
    if skip > ordinal {
        return Err(format!(
            "--resume: checkpoint is past the end of '{}' ({skip} > {ordinal} statements)",
            opts.file
        )
        .into());
    }
    if let Some(path) = &runner.checkpoint
        && path.exists()
    {
        std::fs::remove_file(path)?;
    }
    Ok(runner.stats)
}

// ── Streaming statement reader ──────────────────────────────────

/// Reads `;`-terminated QQL statements from a line stream and parses each
/// chunk once.
///
/// A chunk is complete when a line ends in `;` and the buffered text lexes
/// to balanced delimiters ending in a `;` token, so a `;` inside a string
/// literal (even a multi-line one) never splits a statement.
pub(crate) struct StatementReader<R> {
    reader: R,
    buf: String,
    /// 1-based line where `buf` starts.
    buf_line: usize,
    line: usize,
    pending: VecDeque<(Stmt, usize)>,
    eof: bool,
}

impl<R: BufRead> StatementReader<R> {
    pub(crate) fn new(reader: R) -> Self {
        Self {
            reader,
            buf: String::new(),
            buf_line: 1,
            line: 0,
            pending: VecDeque::new(),
            eof: false,
        }
    }

    /// Next parsed statement and the line its chunk starts on.
    pub(crate) fn next_statement(&mut self) -> Result<Option<(Stmt, usize)>, Box<dyn Error>> {
        loop {
            if let Some(next) = self.pending.pop_front() {
                return Ok(Some(next));
            }
            if self.eof {
                return Ok(None);
            }
            let mut line = String::new();
            if self.reader.read_line(&mut line)? == 0 {
                self.eof = true;
                self.parse_chunk()?;
                continue;
            }
            self.line += 1;
            if self.buf.is_empty() {
                self.buf_line = self.line;
            }
            self.buf.push_str(&line);
            if line.trim_end().ends_with(';') && chunk_complete(&self.buf) {
                self.parse_chunk()?;
            }
        }
    }

    fn parse_chunk(&mut self) -> Result<(), Box<dyn Error>> {
        let chunk = std::mem::take(&mut self.buf);
        if !has_tokens(&chunk) {
            return Ok(());
        }
        let stmts = Parser::parse_all_with_spans(&chunk).map_err(|err| {
            let line = err
                .span
                .map_or(self.buf_line, |span| self.line_of(&chunk, span.start));
            format!("line {line}: {err}")
        })?;
        for (stmt, span) in stmts {
            let line = self.line_of(&chunk, span.start);
            self.pending.push_back((stmt, line));
        }
        Ok(())
    }

    /// 1-based file line of byte `offset` within the current chunk.
    fn line_of(&self, chunk: &str, offset: usize) -> usize {
        let offset = offset.min(chunk.len());
        self.buf_line
            + chunk.as_bytes()[..offset]
                .iter()
                .filter(|b| **b == b'\n')
                .count()
    }
}

/// Whether `text` holds a whole statement sequence ending in `;`.
fn chunk_complete(text: &str) -> bool {
    let mut lexer = Lexer::new(text);
    let mut depth = 0i64;
    let mut last = None;
    loop {
        match lexer.next_token() {
            Ok(tok) if tok.kind == TokenKind::Eof => break,
            Ok(tok) => {
                match tok.kind {
                    TokenKind::Lbrace | TokenKind::Lbracket | TokenKind::Lparen => depth += 1,
                    TokenKind::Rbrace | TokenKind::Rbracket | TokenKind::Rparen => depth -= 1,
                    _ => {}
                }
                last = Some(tok.kind);
            }
            // An unterminated literal may continue on the next line; any other
            // lex error is final, so hand the chunk to the parser to report it.
            Err(err) => return !err.to_string().contains("unterminated"),
        }
    }
    depth <= 0 && last == Some(TokenKind::Semicolon)
}

/// Whether `text` has any token (comments / blank lines only → nothing to run).
fn has_tokens(text: &str) -> bool {
    !matches!(Lexer::new(text).next_token(), Ok(tok) if tok.kind == TokenKind::Eof)
}

#[cfg(test)]
#[path = "restore_tests.rs"]
mod tests;
