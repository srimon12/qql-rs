# WebAssembly SDK (`qql-wasm`) Quick Reference

WASM bindings for browsers and edge runtimes (Cloudflare Workers, Vercel Edge,
Deno, Bun), executing against Qdrant over `fetch`. Targets **Qdrant 1.21.0 / QQL 1.9**.
This file covers the WASM host surface only. Language rules live in the
`qql-*.md` references and the website docs linked at the bottom.

## Install

```bash
npm install qql-wasm
```

Every export needs `init()` first, and the `.wasm` binary must be served with the app.

```js
import init, { Client } from "qql-wasm";
await init();
```

## Client constructor

`new Client(url?: string | null, api_key?: string | null)` takes positional
arguments, not an options object. Defaults to `http://localhost:6333`.

```js
const client = new Client("https://qdrant.example.com:6333", "sk-...");

client.setRouteAffinity("session-acme-42"); // Qdrant 1.19+ read affinity; null / "" clears
client.routeAffinity;                       // "session-acme-42"

// Embedders must be set before any query that embeds text
client.setHttpEmbedder("http://localhost:11434/v1/embeddings", "all-minilm:l6-v2", 384, null);
client.setEmbedder(async (texts) => myModel.embed(texts)); // number[][]
client.hasEmbedder();
```

The HTTP embedder serves one dense model per client. Sparse `qdrant/bm25` text
goes to Qdrant as a server-side inference `Document`; WASM has no client-side BM25.

## API

| Call | Notes |
|---|---|
| `await client.execute(query, { params, onError })` | `string`, `Stmt`, script, or array; `params` object (`:name`) or array (`?`); `onError`: `"stop"` (default) or `"continue"` |
| `await client.executeStmt(stmt, options?)` | run a pre-parsed `Stmt` |
| `new Stmt(qql)`, `parse(qql)`, `parseJson(qql)` | `parse` always returns an array; `parseJson` returns raw AST JSON |
| `stmt.bind(params?) -> Stmt` | prepared statement; returns a new bound `Stmt` |
| `bind(query, params?, { truncateVectors })` | standalone binding |
| `stmt.compileRoute(params?)`, `compile(qql, params?)` | offline route `{ stmt_type, method, path, payload }` |
| `stmt.injectFilter(field, op, value)`, `injectFilter(qql, field, op, value)` | tenant isolation; see `qql-multitenancy.md` |
| `stmt.shardKey` | same field as QQL `SHARD`; numeric keys read back as `BigInt` |
| `await client.upsertMany(collection, rows, { batchSize: 100 })` | bulk ingest of point objects |
| `explain(qql) -> string`, `stmt.explain()` | plan tree; throws on invalid QQL |
| `await client.explainAnalyze(query, options?)` | plan + phase timings + server telemetry |
| `analyze(qql)` | `{ valid, tokens, ast, route, explain, error }` in one call (WASM-only) |
| `formatQuery(qql)` | canonical formatter (WASM-only) |
| `isValid`, `tokenize`, `stmt.toJson()`, `stmt.toObject()`, `stmt.toString()` | offline helpers |

Raw `execute` returns a plain `ExecutionReport`: `ok`, `results`
(`ExecResponse[]`), `succeeded`, `failed`, `telemetry`. `ScoredPoint.prefetch`
in the DX layer is `null` unless requested; with `PARAMS (with_prefetch_scores = true)`
it is an array of `{score, prefetch?}` objects or `null` entries matching the
request prefetch tree. For typed accessors import the DX layer:

```js
import { ExecutionReport, executeHits, scrollCursor, scrollStream, buildError } from "qql-wasm/dx";

const report = new ExecutionReport(await client.execute("QUERY TEXT 'health' FROM docs LIMIT 5"));
report.hits(0);          // ScoredPoint[]
const hits = await executeHits(client, "QUERY TEXT 'health' FROM docs LIMIT 5");
```

Integers a JS `Number` holds exactly arrive as numbers; larger ones (snowflake
point IDs) arrive as `BigInt`. A missing or mistyped backend field fails the
statement with `QQL-BACKEND-ENVELOPE` rather than returning empty results.

### Batch `on_error` and `batch_error`

`BATCH { ... } PARAMS (on_error = 'fail_query')` isolates a failing member
(Qdrant 1.20.3). That entry of `report.results` has `ok: false`, `data: null`,
`message: "QQL-BATCH-QUERY-ERROR [<code>]: <message>"` and `batch_error`:

```ts
interface QueryBatchError {
  code: "point_not_found" | "not_found" | "bad_request" | "other";
  message: string;
  point_id?: number | string;
}
// ExecResponse.batch_error?: QueryBatchError | null  (absent on success)
```

This is separate from the client option `onError: "stop" | "continue"`.

## Modern snippet (Qdrant 1.21)

```js
import init, { Client } from "qql-wasm";
import { ExecutionReport } from "qql-wasm/dx";
await init();
const client = new Client("http://localhost:6333", null);

// Native BM25 over a full-text payload index (nothing is embedded)
await client.execute(
  "CREATE INDEX ON COLLECTION docs FOR body TYPE text WITH (tokenizer = 'word', scoring = 'bm25')",
);
const bm25 = await client.execute(
  "QUERY TEXT :q FROM docs USING body AS TEXT PARAMS (bm25_k = 1.2, bm25_b = 0.75) LIMIT 10",
  { params: { q: "vector databases" } },
);

// Hybrid weighted DBSF with per-prefetch scores (Qdrant 1.21)
const fused = await client.execute(`
  WITH
    dense   AS (QUERY TEXT :q FROM docs USING dense  LIMIT 100),
    lexical AS (QUERY TEXT :q FROM docs USING body AS TEXT LIMIT 100)
  QUERY FUSION DBSF FROM docs PREFETCH (dense, lexical)
  PARAMS (weights = [0.75, 0.25], with_prefetch_scores = true) LIMIT 10
`, { params: { q: "vector databases" } });
const prefixScores = new ExecutionReport(fused).hits(0)[0].prefetch;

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
- WASM SDK docs: https://qql.veristamp.in/docs/sdks/wasm/
- Error codes: https://qql.veristamp.in/docs/reference/error-codes/
- Runnable examples: `examples/wasm/`
