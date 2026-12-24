# Rust SDK (`qql-core`, `qql-plan`, `qql`) Quick Reference

Three crates: `qql-core` (parser, AST, `inject_filter`, params; no I/O),
`qql-plan` (AST to typed plan / REST route), `qql` (async runtime executor).
Targets **Qdrant 1.21.0 / QQL 1.9**. Language rules live in the `qql-*.md`
references and the website docs linked at the bottom.

## Install

```toml
[dependencies]
qql-core = "0.5"    # parser + inject_filter
qql-plan = "0.5"    # planning / route projection
qql = "0.5"         # runtime; features: rest (default), grpc (default)
qql-edge = "0.5"    # in-process qdrant-edge; features: fastembed-local, http-embedding
tokio = { version = "1", features = ["full"] }
```

Crate version is `0.6.0`; the QQL language version it speaks is 1.9.
There is no `edge` feature on `qql`; edge is the separate `qql-edge` crate.
`qql` re-exports `Stmt`, `Value`, `ComparisonOp`, `inject_filter`, `Parser`,
`QqlError`, and `PlannedOperation`.

## Constructors

```rust
use qql::executor::{Executor, OnError};

let exec = Executor::rest("http://localhost:6333", None)?;              // Option<String> api key
let grpc = Executor::grpc("http://localhost:6334", Some("key".into()))?; // feature = "grpc"
// let custom = Executor::new(Box::new(client), None);                  // client: Box<dyn QdrantOps>

// Read affinity (Qdrant 1.19+), client transport only:
use qql::rest::RestQdrant;
let rest = RestQdrant::new("http://localhost:6333".to_string(), None).with_route_affinity("session-acme-42");
let exec = Executor::new(Box::new(rest), None);
// GrpcQdrant::from_url(url, api_key)?.with_route_affinity(key)
// RestQdrant::with_timeout / with_client / with_read_timeout for HTTP tuning
```

Edge: `qql_edge::local_executor(data_dir, on_disk_payload) -> Result<Executor, QqlError>`
(feature `fastembed-local`), `local_executor_with_options(data_dir, LocalExecutorOptions)`,
`http_executor(...)`, `custom_executor(...)`. All return the same `Executor`.

## API

| Call | Notes |
|---|---|
| `exec.execute(qql, OnError::Stop).await -> Result<ExecutionReport, QqlError>` | string or script; auto-batches compatible statements |
| `exec.execute_batch(&[...], on_error)`, `exec.execute_batch_nodes(Vec<Stmt>, on_error)` | `OnError::Stop` or `OnError::Continue` |
| `exec.execute_with_params(qql, &HashMap<String, Value>, on_error)` | named `:name` params |
| `exec.execute_with_positional_params(qql, &[Value], on_error)` | positional `?` params |
| `exec.prepare(qql).await -> PreparedStatement` | then `execute_prepared(&prepared, &params)` / `execute_prepared_positional` |
| `qql_core::params::bind_named(src, lookup)`, `bind_positional`, `bind_stmt(&mut Stmt, lookup, &positional)` | offline binding; `*_readable` variants truncate vectors |
| `Parser::parse(qql) -> Stmt`, `Parser::parse_all(qql) -> Vec<Stmt>` | AST |
| `qql_plan::compile_statement(&stmt)`, `qql_plan::try_route(&stmt)` / `qql_plan::routing::try_route` | offline; `try_route` returns `Err`, never panics |
| `qql_core::ast::inject_filter(&mut stmt, field, ComparisonOp::Eq, Value::Str(..))` | tenant isolation; see `qql-multitenancy.md` |
| `stmt.set_shard_key(Some(key.into()))` | same field as QQL `SHARD`; no `inject_shard_key` |
| `exec.upsert_many(collection, Vec<Value>, batch_size, on_error).await` | bulk ingest; moves rows, chunks transport not memory |
| `Executor::explain(qql) -> Result<String, QqlError>`, `qql_core::explain::explain` | plan tree |
| `exec.explain_analyze(qql, on_error).await -> AnalyzeReport` | plan + phase timings + server telemetry; batches fail closed |

`ExecutionReport`: `ok`, `results: Vec<ExecResponse>`, `succeeded`, `failed`,
`telemetry`; typed accessors `hits()`, `points()`, `ids()`, `count()`, `facet()`,
`groups()`, `collections()`, `collection()`, `shard_keys()`, `quotas()`.
`SearchHit` has `id`, `score`, `payload`, `collection`, `vector`, and
`prefetch: Option<Vec<Option<PrefetchResult>>>` (no `text`; read
`payload["text"]`). `PrefetchResult { score: Option<f64>, prefetch: Option<Vec<Option<PrefetchResult>>> }`
is `None` unless `PARAMS (with_prefetch_scores = true)` was requested.

### Batch `on_error` and `batch_error`

`BATCH { ... } PARAMS (on_error = 'fail_query')` isolates a failing member
(Qdrant 1.20.3). `qql::executor::{QueryBatchError, QueryBatchErrorCode}`:

```rust
pub enum QueryBatchErrorCode { PointNotFound, NotFound, BadRequest, Other } // serializes snake_case
pub struct QueryBatchError {
    pub code: QueryBatchErrorCode,
    pub message: String,
    pub point_id: Option<PlanPointId>, // Some only when code is PointNotFound
}
// ExecResponse.batch_error: Option<QueryBatchError>; BackendResponse.batch_error too.
// A failed member has ok == false and data == None, message "QQL-BATCH-QUERY-ERROR [<code>]: <message>".
for r in &report.results {
    if let Some(err) = &r.batch_error { eprintln!("{:?}: {}", err.code, err.message); }
}
```

On edge, `'fail_query'` fails with `QQL-EDGE-UNSUPPORTED-BATCH-ON-ERROR`.
This is separate from the client-level `OnError::Stop | Continue`.

## Modern snippet (Qdrant 1.21)

```rust
use qql::executor::{Executor, OnError};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let exec = Executor::rest("http://localhost:6333", None)?;

    // Native BM25 over a full-text payload index (nothing is embedded)
    exec.execute(
        "CREATE INDEX ON COLLECTION docs FOR body TYPE text WITH (tokenizer = 'word', scoring = 'bm25')",
        OnError::Stop,
    ).await?;
    let hits = exec.execute(
        "QUERY TEXT 'vector databases' FROM docs USING body AS TEXT \\
         PARAMS (bm25_k = 1.2, bm25_b = 0.75) LIMIT 10",
        OnError::Stop,
    ).await?;

    // Hybrid weighted DBSF with per-prefetch scores (Qdrant 1.21)
    let fused = exec.execute(r#"
        WITH
          dense   AS (QUERY TEXT 'vector databases' FROM docs USING dense  LIMIT 100),
          lexical AS (QUERY TEXT 'vector databases' FROM docs USING body AS TEXT LIMIT 100)
        QUERY FUSION DBSF FROM docs PREFETCH (dense, lexical)
        PARAMS (weights = [0.75, 0.25], with_prefetch_scores = true) LIMIT 10
    "#, OnError::Stop).await?;
    let fused_hits = fused.first_hits().unwrap_or_default();
    let stages = fused_hits.first().and_then(|hit| hit.prefetch.as_ref());

    // turbo8 storage + PiPNN graph-build controls; 1.21 rescoring strategy
    exec.execute(
        "CREATE COLLECTION vecs (dense VECTOR(384, COSINE) WITH VECTOR (datatype = 'turbo8')) \\
         WITH HNSW (indexing_algorithm = 'auto', indexing_effort = 'medium')",
        OnError::Stop,
    ).await?;
    exec.execute(
        "ALTER COLLECTION vecs WITH PARAMS (rescoring_strategy = 'by_shard')",
        OnError::Stop,
    ).await?;
    println!("{} {}", hits.ok, fused.succeeded);
    Ok(())
}
```

Use `PARAMS (weights = [...])` for fusion weights. The old AST JSON key
`rrf_weights` still deserializes, but the formatter emits `weights`.

## More detail

- Query forms, fusion, rerank, `AS TEXT`: [qql-query.md](qql-query.md)
- Collections, indexes, `turbo8`, PiPNN: [qql-ddl.md](qql-ddl.md)
- Filters: [qql-filters.md](qql-filters.md)
- Tenant isolation and shard routing: [qql-multitenancy.md](qql-multitenancy.md) (includes `inject_filter`)
- Placeholders and prepared statements: [qql-params.md](qql-params.md)
- `BATCH` syntax: [qql-read.md](qql-read.md)
- Rust SDK docs: https://qql.veristamp.in/docs/sdks/rust/
- Rust edge docs: https://qql.veristamp.in/docs/edge/rust/
- Error codes: https://qql.veristamp.in/docs/reference/error-codes/
- Runnable examples: `examples/rust/quickstart/`, `examples/rust/`
