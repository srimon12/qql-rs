//! `qql run` / `explain` / `repl`.

use super::runtime::{Backend, executor, explain_source, statements_need_embeddings};
use crate::input::{self, QuerySource};
use crate::output::{self, ReportedFailure};
use crate::params::Bound;
use crate::progress;
use crate::script;

/// `qql run <query | file.qql | ->`: a script file runs statement by
/// statement with progress; inline text and stdin run as one request.
pub async fn handle_run_smart(
    backend: Backend<'_>,
    query_or_file: &str,
    params: Option<&serde_json::Value>,
    stop_on_error: bool,
    json: bool,
    quiet: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    match input::classify(query_or_file) {
        QuerySource::File(_) => {
            handle_run_file(backend, query_or_file, params, stop_on_error, json, quiet).await
        }
        QuerySource::Inline(query) => handle_run(backend, query, params, json, quiet).await,
        QuerySource::Stdin => {
            let query = input::read_stdin()?;
            handle_run(backend, &query, params, json, quiet).await
        }
    }
}

async fn handle_run(
    backend: Backend<'_>,
    query: &str,
    params: Option<&serde_json::Value>,
    json: bool,
    quiet: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let bound = Bound::from_json(params)?;
    let executor = executor(backend)?;
    if let Err(error) = check_embedder_availability(&executor, query, params) {
        let _ = executor.close().await;
        return Err(error);
    }
    let result = bound
        .execute(&executor, query, qql::executor::OnError::Stop)
        .await;
    executor.close().await?;
    let report = result?;
    if !quiet {
        crate::table::render_report(&report, json)?;
    }
    // Single-query output keeps its table shape (no ScriptResponse print),
    // but shares the nonzero-on-failure contract so a future Continue mode
    // here cannot silently exit 0.
    ensure_run_ok(report.failed, "report above")
}

/// Shared exit contract for every `qql run` path (script file + single
/// query): a run with any failed statement exits nonzero. The `Err` only
/// points at the report already printed on stdout; it never duplicates the
/// counts. `report_ref` names where that report went.
fn ensure_run_ok(failed: usize, report_ref: &str) -> Result<(), Box<dyn std::error::Error>> {
    if failed > 0 {
        return Err(ReportedFailure::boxed(format!(
            "run failed; see {report_ref}"
        )));
    }
    Ok(())
}

/// The ONE `qql run` script outcome: a pretty `ScriptResponse` with `--json`,
/// a one-line human summary otherwise, then the shared exit contract. Both
/// Stop and Continue modes end here so consumers get one contract.
fn finish_script(
    path: &str,
    succeeded: usize,
    failed: usize,
    json: bool,
    quiet: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let ok = failed == 0;
    let resp = output::ScriptResponse {
        ok,
        command: "run".to_string(),
        path: path.to_string(),
        succeeded,
        failed,
        message: format!("Ran script {path} ({succeeded} succeeded, {failed} failed)"),
    };
    if !quiet {
        if json {
            println!("{}", serde_json::to_string_pretty(&resp)?);
        } else {
            println!("{}", resp.message);
        }
    }
    ensure_run_ok(
        failed,
        if json {
            "JSON report on stdout"
        } else {
            "the summary above"
        },
    )
}

async fn handle_run_file(
    backend: Backend<'_>,
    path: &str,
    params: Option<&serde_json::Value>,
    stop_on_error: bool,
    json: bool,
    quiet: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let statements = script::read_script(path).map_err(|e| format!("{}", e))?;
    // Statement-scoped binding (same contract as the SDK `execute` batch
    // path): an array whose entries are all objects/arrays binds entry `i`
    // to statement `i` — a length mismatch fails closed here, before any
    // statement runs (`QQL-BIND-BATCH-LENGTH`). Any other shape binds
    // identically to every statement.
    let plan = params
        .map(|p| qql_core::params_json::plan_statement_params(p, statements.len()))
        .transpose()
        .map_err(|e| format!("{}", e))?;
    // Convert each distinct binding once, before any statement runs.
    let bindings: Vec<Bound> = match plan.as_ref() {
        None => Vec::new(),
        Some(plan) => (0..statements.len())
            .map(|index| Bound::from_json(Some(qql_core::params_json::param_for(plan, index))))
            .collect::<Result<_, _>>()?,
    };
    let executor = executor(backend)?;
    for (index, statement) in statements.iter().enumerate() {
        let stmt_params = plan
            .as_ref()
            .map(|plan| qql_core::params_json::param_for(plan, index));
        if let Err(error) = check_embedder_availability(&executor, statement, stmt_params) {
            let _ = executor.close().await;
            return Err(error);
        }
    }
    let mut ok_count = 0;
    let mut fail_count = 0;
    let mut last_started = 0;
    let progress_enabled = !quiet && !json && progress::stderr_is_tty();
    let operation_counts: Option<Vec<usize>> = progress_enabled.then(|| {
        statements
            .iter()
            .map(|statement| script::statement_operation_count(statement))
            .collect()
    });
    let operation_total = operation_counts
        .as_ref()
        .map_or(0, |counts| counts.iter().sum());
    let mut statements_done = 0;
    let mut operations_done = 0;
    let mut progress = progress::RunProgress::new(progress_enabled, std::io::stderr());
    progress.set_totals(statements.len(), operation_total);

    for (index, statement) in statements.iter().enumerate() {
        last_started = index;
        let on_err = if stop_on_error {
            qql::executor::OnError::Stop
        } else {
            qql::executor::OnError::Continue
        };
        let step = match bindings.get(index) {
            None => executor.execute(statement, on_err).await,
            Some(bound) => bound.execute(&executor, statement, on_err).await,
        };
        match step {
            Ok(report) => {
                ok_count += report.succeeded;
                fail_count += report.failed;
                for result in report.results.iter().filter(|result| !result.ok) {
                    progress.suspend();
                    output::print_error(&format!(
                        "statement {} ({}): {}",
                        index + 1,
                        result.operation,
                        result.message
                    ));
                    progress.resume();
                }
                statements_done += 1;
                // A failed statement may not have run every planned operation:
                // count only what actually ran so the total is never overstated.
                let planned = operation_counts.as_ref().map_or(0, |counts| counts[index]);
                operations_done += if report.failed == 0 {
                    planned
                } else {
                    report.succeeded + report.failed
                };
                progress.update(statements_done, operations_done, ok_count, fail_count);
            }
            Err(error) => {
                fail_count += 1;
                statements_done += 1;
                progress.suspend();
                output::print_error(&format!("statement {}: {}", index + 1, error));
                progress.resume();
                progress.update(statements_done, operations_done, ok_count, fail_count);
                if stop_on_error {
                    break;
                }
            }
        }
    }
    if fail_count > 0
        && last_started + 1 < statements.len()
        && let Some(restore) = script::trailing_restore_statement(&statements)
    {
        // A dump replay raises `indexing_threshold` in its prelude and restores
        // it on the final line. If the run stops early, name that exact line so
        // the operator can finish the restore without opening the file.
        progress.suspend();
        output::print_error(&format!(
            "replay stopped before the restore statement; run: {restore};"
        ));
    }
    let closed = executor.close().await;
    progress.finish();
    closed?;
    finish_script(path, ok_count, fail_count, json, quiet)
}

/// `qql explain`: offline plan for QQL source (inline, file, or stdin —
/// resolved by the caller via [`crate::input::read_query`]).
pub fn handle_explain(
    query: &str,
    params: Option<&serde_json::Value>,
    json: bool,
    quiet: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let plan = explain_source(query, params)?;
    if quiet {
        return Ok(());
    }
    if json {
        let resp = output::ExplainResponse {
            ok: true,
            query: query.to_string(),
            plan,
        };
        let s = serde_json::to_string_pretty(&resp)?;
        println!("{}", s);
    } else {
        println!("{}", plan);
    }
    Ok(())
}

/// `qql explain --analyze`: execute one statement against the backend and
/// report the static plan, client phase timings, server time, and usage.
pub async fn handle_explain_analyze(
    backend: Backend<'_>,
    query: &str,
    params: Option<&serde_json::Value>,
    json: bool,
    quiet: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let bound = Bound::from_json(params)?;
    let executor = executor(backend)?;
    if let Err(error) = check_embedder_availability(&executor, query, params) {
        let _ = executor.close().await;
        return Err(error);
    }
    let result = bound
        .explain_analyze(&executor, query, qql::executor::OnError::Stop)
        .await;
    executor.close().await?;
    let report = result?;
    if quiet {
        return Ok(());
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_analyze_report(&report);
    }
    Ok(())
}

/// Human-readable output for `EXPLAIN ANALYZE`, shared by CLI and REPL.
pub(crate) fn print_analyze_report(report: &qql::executor::AnalyzeReport) {
    println!("{}", report.plan);
    let p = &report.phases;
    println!();
    println!(
        "Phases: parse={:.2}ms  prepare+plan={:.2}ms  dispatch={:.2}ms  decode={:.2}ms  total={:.2}ms",
        p.parse_ms, p.prepare_plan_ms, p.dispatch_ms, p.decode_ms, p.total_ms
    );
    if let Some(secs) = report.server_time_s {
        println!("Server time: {:.2}ms", secs * 1000.0);
    }
    if let Some(usage) = &report.usage {
        if let Some(hw) = &usage.hardware {
            println!(
                "Hardware: cpu={}  payload_io=r:{}/w:{}  index_io=r:{}/w:{}  vector_io=r:{}/w:{}",
                hw.cpu,
                hw.payload_io_read,
                hw.payload_io_write,
                hw.payload_index_io_read,
                hw.payload_index_io_write,
                hw.vector_io_read,
                hw.vector_io_write
            );
        }
        if let Some(inf) = &usage.inference
            && !inf.models.is_empty()
        {
            let mut models: Vec<_> = inf.models.iter().collect();
            models.sort_by_key(|(name, _)| *name);
            let summary: Vec<String> = models
                .into_iter()
                .map(|(name, m)| format!("{name}={} tokens", m.tokens))
                .collect();
            println!("Inference: {}", summary.join("  "));
        }
    }
}

/// Fail fast when a statement needs a client-side embedder and none is
/// configured. Statements are bound first so a placeholder carrying a
/// precomputed vector does not read as a text input.
///
/// Uses the shared walker in [`super::runtime::statements_need_embeddings`],
/// the same one `qql check` uses — CTEs, prefetch sub-queries, BATCH members,
/// `RERANK`/`CROSS RERANK`, and upsert embed lists are all covered.
fn check_embedder_availability(
    executor: &qql::executor::Executor,
    query: &str,
    params: Option<&serde_json::Value>,
) -> Result<(), Box<dyn std::error::Error>> {
    if executor.embedder().is_some() {
        return Ok(());
    }
    let Ok(mut stmts) = qql_core::parser::Parser::parse_all(query) else {
        // Parse errors carry their own spans; execution reports them.
        return Ok(());
    };
    if let Some(p) = params {
        for stmt in &mut stmts {
            // Best effort: a binding error is reported by execution with the
            // real placeholder span, so leave the statement unbound here.
            let _ = qql_core::params_json::bind_stmt_with_params(stmt, p);
        }
    }
    if statements_need_embeddings(&stmts) {
        return Err(qql_core::error::QqlError::execution(
            "QQL-EMBEDDING-UNAVAILABLE",
            "No embedder configured for dense text/image queries.\n\
                    → Pass precomputed vectors via: QUERY :vec ... with --params-file <file.json>\n\
                    → Or configure a remote embedding server: qql config set embed_url http://localhost:11434/v1\n\
                    → Or install with local zero-server ONNX embeddings: cargo install qql-cli --locked --features fastembed\n\
                    → Or install full package: cargo install qql-cli --locked --features full",
            None,
        )
        .into());
    }
    Ok(())
}
