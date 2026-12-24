# Node.js SDK (`nqql`) Quick Reference

Native Node.js bindings (N-API / napi-rs) for QQL. Targets **Qdrant 1.21.0 / QQL 1.9**.
This file covers the Node host surface only. Language rules live in the
`qql-*.md` references and the website docs linked at the bottom.

## Install

```bash
npm install @veristamp/nqql         # remote Qdrant over REST (or gRPC)
npm install @veristamp/nqql-edge    # in-process qdrant-edge, zero network
```

Package version is `0.5.0`; the QQL language version it speaks is 1.9.
CommonJS (`require`) and ESM both work.

## Client constructors

```js
const { Client } = require("@veristamp/nqql");

new Client({
  url: "http://localhost:6333",
  apiKey: undefined,          // alias: api_key
  useGrpc: false,             // alias: use_grpc; true -> :6334
  embedder: undefined,        // HttpEmbedder or { endpoint, apiKey, model, dimension }
  routeAffinity: undefined,   // alias: route_affinity; Qdrant 1.19+ read affinity, "" = unset
});
```

`client.routeAffinity` reads the configured key (`null` when unset).
Close with `await client.close()`.

Edge (`@veristamp/nqql-edge`) clients come from async factories; `new Client()` throws:

```js
const { localExecutor, httpExecutor } = require("@veristamp/nqql-edge");

const client = await localExecutor("./qdrant_data", { onDiskPayload: true, model: "BGESmallENV15" });
const remote = await httpExecutor("./qdrant_data", "http://localhost:11434/v1/embeddings", "", "all-minilm:l6-v2", 384);
```

`LocalExecutorOptions`: `onDiskPayload`, `model`, `sparseModel`, `multiModel`,
`imageModel`, `rerankerModel`, `cacheDir`, `showDownloadProgress`, `walSegmentMb`.
`listEmbeddingModels()` lists dense models.

## API

| Call | Notes |
|---|---|
| `await client.execute(query, { params, onError })` | `string`, `Stmt`, or array; `onError`: `"stop"` (default) or `"continue"` |
| `await client.executeHits(query, options?, stmt?)` | `ScoredPoint[]`; also module-level `executeHits` |
| `new Stmt(qql)`, `parse(qql) -> Stmt[]`, `parseJson(qql) -> string` | raw AST JSON without V8 objects |
| `stmt.bind(params?) -> Stmt` | prepared statement; returns a new bound `Stmt` |
| `bind(query, params?, { truncateVectors })` | standalone binding (`:name` object or `?` array) |
| `stmt.compileRoute(params?)`, `compile(qql, params?)` | offline route `{ stmt_type, method, path, payload }` |
| `stmt.injectFilter(field, op, value)`, `injectFilter(qql, field, op, value)` | tenant isolation; see `qql-multitenancy.md` |
| `stmt.shardKey` | `string`, `number`, or `bigint`; same field as QQL `SHARD` |
| `await client.upsertMany(collection, rows, { batchSize: 100, onError })` | bulk ingest of point objects |
| `client.scrollCursor(collection, opts)`, `client.scrollStream(collection, opts)` | lazy paging / WHATWG stream |
| `explain(qql) -> string`, `client.explainStmt(stmt)` | plan tree; throws on invalid QQL |
| `await client.explainAnalyze(query, { params })` | plan + phase timings + server telemetry |
| `isValid`, `tokenize`, module-level `execute(qql, options)` | offline checks / one-shot client |

`ExecutionReport`: `ok`, `results` (`ExecResponse[]`), `succeeded`, `failed`,
`telemetry`; accessors `hits(stmt?)`, `points()`, `ids()`, `count()`, `facet()`,
`groups()`, `collections()`, `collection()`, `shardKeys()`, `quotas()`.
Negative `stmt` indexes count from the end. `ScoredPoint.prefetch` (also `hit.get("prefetch")`)
is `null` unless requested; with `PARAMS (with_prefetch_scores = true)` it is an
array of `{score, prefetch?}` objects or `null` entries matching the request
prefetch tree.

Point IDs and integers above `2^53 - 1` arrive as `bigint`; bind snowflake IDs
as `BigInt`. Vectors bind from arrays or `Float32Array` / `Float64Array`.

### Batch `on_error` and `batch_error`

`BATCH { ... } PARAMS (on_error = 'fail_query')` isolates a failing member
(Qdrant 1.20.3). That entry of `report.results` has `ok: false`, `data: null`,
`message: "QQL-BATCH-QUERY-ERROR [<code>]: <message>"` and `batch_error`:

```ts
type QueryBatchErrorCode = "point_not_found" | "not_found" | "bad_request" | "other";
interface QueryBatchError { code: QueryBatchErrorCode; message: string; point_id?: number | string | bigint }
// ExecResponse.batch_error?: QueryBatchError | null  (absent on success)
for (const r of report.results) {
  if (r.batch_error) console.log(r.batch_error.code, r.batch_error.message, r.batch_error.point_id);
}
```

On edge, `'fail_query'` fails with `QQL-EDGE-UNSUPPORTED-BATCH-ON-ERROR`.
This is separate from the client option `onError: "stop" | "continue"`.

## Modern snippet (Qdrant 1.21)

```js
const { Client } = require("@veristamp/nqql");
const client = new Client({ url: "http://localhost:6333" });

// Native BM25 over a full-text payload index (nothing is embedded)
await client.execute(
  "CREATE INDEX ON COLLECTION docs FOR body TYPE text WITH (tokenizer = 'word', scoring = 'bm25')",
);
const hits = await client.executeHits(
  "QUERY TEXT :q FROM docs USING body AS TEXT PARAMS (bm25_k = 1.2, bm25_b = 0.75) LIMIT 10",
  { params: { q: "vector databases" } },
);

// Hybrid weighted DBSF with per-prefetch scores (Qdrant 1.21)
const report = await client.execute(`
  WITH
    dense   AS (QUERY TEXT :q FROM docs USING dense  LIMIT 100),
    lexical AS (QUERY TEXT :q FROM docs USING body AS TEXT LIMIT 100)
  QUERY FUSION DBSF FROM docs PREFETCH (dense, lexical)
  PARAMS (weights = [0.75, 0.25], with_prefetch_scores = true) LIMIT 10
`, { params: { q: "vector databases" } });
const stages = report.hits()[0].prefetch?.map((stage) => (stage ? stage.score : null)) ?? null;

// Qdrant 1.21 collection rescoring strategy + sparse search ceiling
await client.execute("ALTER COLLECTION docs WITH PARAMS (rescoring_strategy = 'by_shard')");
await client.execute(
  "QUERY TEXT :q FROM docs USING sparse PARAMS (max_sparse_dims = 64) LIMIT 10",
  { params: { q: "vector databases" } },
);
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
- Node SDK docs: https://qql.veristamp.in/docs/sdks/node/
- Node edge docs: https://qql.veristamp.in/docs/edge/node/
- Error codes: https://qql.veristamp.in/docs/reference/error-codes/
- Runnable examples: `examples/quickstart.mjs`, `examples/nodejs/`
