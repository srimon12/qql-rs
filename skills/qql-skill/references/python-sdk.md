# Python SDK (`pyqql`) Quick Reference

Native Python bindings (PyO3) for QQL. Targets **Qdrant 1.21.0 / QQL 1.9**.
This file covers the Python host surface only. Language rules live in the
`qql-*.md` references and the website docs linked at the bottom.

## Install

```bash
pip install pyqql         # remote Qdrant over REST (or gRPC)
pip install pyqql-edge    # in-process qdrant-edge, zero network
```

Package version is `0.5.0`; the QQL language version it speaks is 1.9.

## Client constructors

```python
Client(
    url="http://localhost:6333",
    api_key=None,
    use_grpc=False,          # True -> gRPC on :6334
    embedder=None,           # pyqql.HttpEmbedder(...) or dict {endpoint, api_key, model, dimension}
    route_affinity=None,     # Qdrant 1.19+ X-Qdrant-Route-Affinity; "" = unset
)
```

Sparse `qdrant/bm25` text is sent to the server as an inference `Document`;
`embedder` configures dense / multi / image / rerank only.

Edge (`pyqql-edge`) clients come from factory functions, not `Client()`:

```python
import pyqql_edge

client = pyqql_edge.local_executor("./qdrant_data", on_disk_payload=True, model=None)
client = pyqql_edge.http_executor("./qdrant_data", "http://localhost:11434/v1/embeddings", "", "all-minilm:l6-v2", 384)
```

`local_executor` also accepts `sparse_model`, `multi_model`, `image_model`,
`reranker_model`, `cache_dir`, `show_download_progress`, `wal_segment_mb`.

## API

| Call | Notes |
|---|---|
| `client.execute(query, *, params=None, on_error="stop")` | `str`, `Stmt`, or list; semicolon scripts auto-detected; returns `ExecutionReport` |
| `await client.execute_async(...)` | async twin; `execute_hits` / `execute_async_hits` return `List[ScoredPoint]` |
| `client.execute(..., on_error="continue")` | collect per-statement failures instead of stopping |
| `pyqql.parse(qql) -> List[Stmt]`, `parse_json(qql) -> str` | `Stmt` has no constructor |
| `stmt.bind(params) -> Stmt` | prepared statement; re-binding raises `QQL-BIND-ALREADY-BOUND` |
| `pyqql.bind(query, params, *, truncate_vectors=False)` | standalone binding (`:name` dict or `?` list) |
| `stmt.compile_route(params=None)`, `pyqql.compile(qql, params=None)` | offline REST route `{stmt_type, method, path, payload}` |
| `stmt.inject_filter(field, op, value)`, `pyqql.inject_filter(query, field, op, value)` | tenant isolation; see `qql-multitenancy.md` |
| `stmt.shard_key` | `str` or `int`; same field as QQL `SHARD` |
| `client.upsert_many(collection, rows, *, batch_size=100, on_error="stop")` | bulk ingest of point dicts |
| `client.scroll_cursor(collection, *, batch_size=100, where="", params=None, ...)` | lazy paging |
| `pyqql.explain(query) -> dict` | never raises; bad input gives `{"ok": False, "error": ...}` |
| `client.explain_analyze(query, *, params=None)` | plan + phase timings + server telemetry |
| `pyqql.connect(url)` | PEP 249 cursor subset |

`ExecutionReport`: `ok`, `results` (list of `ExecResponse`), `succeeded`,
`failed`, `telemetry`; accessors `hits()`, `points()`, `ids()`, `count()`,
`facet()`, `groups()`, `collections()`, `collection()`, `shard_keys()`, `quotas()`.
`ScoredPoint.prefetch` (also `hit["prefetch"]` / `.get`) is `None` unless requested;
with `PARAMS (with_prefetch_scores = true)` it is a list of `{score, prefetch?}`
dicts or `None` entries matching the request prefetch tree. `from_results` accepts
the same hit `prefetch` shape (non-list/dict/score shapes raise `TypeError`).

Errors are `pyqql.QqlError` subclasses with `.code` / `.kind` / `.span`:
`QqlSyntaxError`, `QqlValidationError`, `QqlExecutionError`, `QqlTransportError`,
`QqlBackendError`. `from pyqql import compile` shadows the builtin; use `pyqql.compile`.

### Batch `on_error` and `batch_error`

`BATCH { ... } PARAMS (on_error = 'fail_query')` isolates a failing member
(Qdrant 1.20.3). That result in `report.results` has `ok=False`, `data=None`,
`message="QQL-BATCH-QUERY-ERROR [<code>]: <message>"` and a `batch_error` key:

```python
QueryBatchErrorCode = Literal["point_not_found", "not_found", "bad_request", "other"]
# QueryBatchError: {"code": QueryBatchErrorCode, "message": str, "point_id"?: int | str}
# point_id is present only when code == "point_not_found"
for r in report.results:
    if err := r.get("batch_error"):
        print(err["code"], err["message"], err.get("point_id"))
```

On edge, `'fail_query'` fails with `QQL-EDGE-UNSUPPORTED-BATCH-ON-ERROR`.
Do not confuse this with the client-level `on_error="stop"|"continue"` option.

## Modern snippet (Qdrant 1.21)

```python
import pyqql

client = pyqql.Client("http://localhost:6333")

# Native BM25 over a full-text payload index (nothing is embedded)
client.execute("CREATE INDEX ON COLLECTION docs FOR body TYPE text "
               "WITH (tokenizer = 'word', scoring = 'bm25')")
hits = client.execute_hits(
    "QUERY TEXT :q FROM docs USING body AS TEXT "
    "PARAMS (bm25_k = 1.2, bm25_b = 0.75) LIMIT 10",
    params={"q": "vector databases"},
)

# Hybrid weighted DBSF with per-prefetch scores (Qdrant 1.21)
report = client.execute("""
WITH
  dense   AS (QUERY TEXT :q FROM docs USING dense  LIMIT 100),
  lexical AS (QUERY TEXT :q FROM docs USING body AS TEXT LIMIT 100)
QUERY FUSION DBSF FROM docs PREFETCH (dense, lexical)
PARAMS (weights = [0.75, 0.25], with_prefetch_scores = true) LIMIT 10
""", params={"q": "vector databases"})
hit = report.hits()[0]
stages = [s["score"] if s is not None else None for s in (hit.prefetch or [])]

# Qdrant 1.21 collection rescoring strategy + sparse search ceiling
client.execute("ALTER COLLECTION docs WITH PARAMS (rescoring_strategy = 'by_shard')")
client.execute("QUERY TEXT :q FROM docs USING sparse PARAMS (max_sparse_dims = 64) LIMIT 10",
               params={"q": "vector databases"})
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
- Python SDK docs: https://qql.veristamp.in/docs/sdks/python/
- Python edge docs: https://qql.veristamp.in/docs/edge/python/
- Error codes: https://qql.veristamp.in/docs/reference/error-codes/
- Runnable examples: `examples/quickstart.py`, `examples/python/`
