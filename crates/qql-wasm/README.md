# qql-wasm

WebAssembly bindings for QQL: parse, plan, optional browser execute (`fetch`).

## Proposition

Run the same QQL frontend offline in the browser (or Workers/Deno/Bun with the
right wasm-bindgen target). Optional `Client` posts **REST** to Qdrant and can
attach HTTP/JS embedders. Plan IR is shared with native crates. API surface
tracks **Qdrant 1.21** (pinned `v1.21.0`; servers ≥ 1.19 support the older
surface). The DX layer's `ScoredPoint.prefetch` carries `with_prefetch_scores`
result trees.

## Install

```bash
npm install qql-wasm
# or: wasm-pack build --target web|bundler|nodejs
```

## Quick start

```javascript
import init, {
  Client, Stmt, parse, isValid, injectFilter, compile, explain, analyze, tokenize,
} from "qql-wasm";

await init();

// Offline: tokens + AST + route + explain
const info = analyze("QUERY TEXT 'machine learning' FROM docs USING dense LIMIT 10");
console.log(info.valid, info.route, info.explain);

// Live REST (client feature)
const client = new Client("http://localhost:6333", null);
client.setHttpEmbedder(
  "http://localhost:11434/v1/embeddings",
  "all-minilm:l6-v2",
  384,
  null,
);

const report = await client.execute(
  "QUERY TEXT 'machine learning' FROM docs USING dense LIMIT 5"
);

// Isolation + optional routing
const stmt = new Stmt("QUERY TEXT 'search' FROM docs USING dense LIMIT 10");
stmt.injectFilter("tenant_id", "=", "acme");
// Prefer: ... SHARD 'acme' ...
stmt.shardKey = "acme"; // same field as SHARD — no injectShardKey
await client.executeStmt(stmt);

stmt.free();
client.free();
```

## API

### Free functions

| Export | Role |
|--------|------|
| `parse` / `isValid` / `tokenize` | Frontend — `isValid` is the full gate (parse **+ plan**), matching execution and the language conformance suite |
| `injectFilter` | Isolation |
| `analyze` | tokens + AST + route(s) + explain |
| `compile` / `explain` | Offline REST projection / plan text |
| `bind(query, params)` | Substitute `:name` (object) or `?` (array) |

### `Stmt`

| Member | Role |
|--------|------|
| `injectFilter` | Isolation |
| `shardKey` | Get/set routing (= QQL `SHARD`) |
| `toJson` (string) / `toJSON` (= `toObject`, `JSON.stringify` hook) / `compileRoute` | Serialize / project |

### `Client` (`client` feature)

| Method | Role |
|--------|------|
| `setHttpEmbedder` / `setEmbedder` | Dense embed hosts |
| `setRouteAffinity(key)` / `routeAffinity` | Qdrant 1.19 read affinity (get/set) |
| `execute` / `executeStmt` | REST execute → `ExecutionReport` (`options.params` same as `bind`) |
| `compile` / `explain` | Offline helpers |

Response shaping is strict and canonical: read operations parse exactly their
Qdrant OpenAPI response field and emit the same JSON shapes as the native SDKs'
typed reports; a missing or mistyped field fails with `QQL-BACKEND-ENVELOPE`
(no fallback shapes). Server telemetry stays optional and lenient.

Batched execution is **at-least-once**: when one RPC carries an auto-grouped or
explicit `BATCH` set and the connection fails or times out, members are retried
individually — a member that already landed is applied again. Keep mutations
idempotent (or use `UPDATE MODE` deliberately). A batch the server answered
with a cardinality mismatch or an unparsable shape is never retried; its
members report `QQL-BACKEND-BATCH` / `QQL-BACKEND-ENVELOPE` instead. Errors
thrown across the JS boundary are structured: `err.code`, `err.kind`,
`err.span`, and `err.fields` (via `dx.js buildError`), including option and
embedder-config misuse.

## Features

| Feature | Default | Role |
|---------|---------|------|
| `client` | yes | `gloo-net` fetch client + embedders |

```bash
# Parser/compiler only
cargo build -p qql-wasm --target wasm32-unknown-unknown --no-default-features
```

## Limits

- JS host ABI (`wasm-bindgen`), not generic WASI
- Single-threaded async on `wasm32-unknown-unknown`
- Multivector embed needs a multi-capable host embedder (default HTTP is dense)
- Live `Client` is REST-only (no gRPC) — so `SHOW QUOTAS` / `SET QUOTA` work
  against Qdrant ≥ 1.19 when executed; offline `compile`/`analyze` project
  them to `GET|PUT /quotas`

```javascript
// Qdrant 1.19+ read affinity (REST header `X-Qdrant-Route-Affinity`)
client.setRouteAffinity("session-acme-42");
console.log(client.routeAffinity); // "session-acme-42"
client.setRouteAffinity(null); // clear
```

```javascript
// Offline plan of 1.19–1.21 surfaces
const info = analyze("SHOW QUOTAS");
// Qdrant 1.21 prefetch scores (REST returns recursive hit.prefetch)
await client.execute(
  "QUERY FUSION RRF FROM docs PREFETCH (QUERY [0.1] FROM docs LIMIT 20) " +
    "PARAMS (with_prefetch_scores = true) LIMIT 5"
);
```

## Docs

- [Syntax](https://github.com/srimon12/qql-rs/blob/main/docs/syntax.md) · [WASM skill](https://github.com/srimon12/qql-rs/blob/main/skills/qql-skill/references/wasm-sdk.md)
