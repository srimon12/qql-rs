> Website rendering lives in `website/src/content/docs` (`language/`, `guides/`).
> Operations guides live in `website/src/content/docs/docs/operations/`.
> This `docs/` file is the source text; edit here, then sync the website copy.

# QQL Documentation

**QQL** is a typed query language for [Qdrant](https://qdrant.tech): one grammar, one plan IR, three backends (REST, gRPC, edge). The Qdrant API surface is pinned to **v1.21.0** (OpenAPI / public protos in `qql-runtime`); servers ≥ 1.19.0 support the older surface. Edge runs on `qdrant-edge` 0.10.0.

## Proposition

| Without QQL | With QQL |
|-------------|----------|
| Nested filter JSON, manual embed, per-SDK clients | One SQL-like surface for search, hybrid, mutations, DDL |
| Tenant filters pasted into every code path | `inject_filter` on the AST — recursive, fail-closed |
| Custom sharding as ad-hoc wire fields | First-class `SHARD '…'` + `CREATE SHARD KEY` |
| REST-only or gRPC-only apps | Plan once → REST **or** gRPC **or** in-process edge |

**Pipeline:** parse (`qql-core`) → prepare/embed (`qql-runtime` + `qql-embed`) → plan (`qql-plan` → `PlannedOperation`) → dispatch (REST / gRPC / edge).

### Typed pipeline (0.4.0+)

Every backend answer is one typed `ExecData` variant (`Hits | Groups | Count | Facet | Mutation | Collections | Collection | ShardKeys | Quotas`) — no raw-JSON passthrough (`ExecData::Raw` / `as_raw()` and the legacy `*_json` accessors are removed). gRPC and edge build typed data straight from protobuf / `qdrant_edge`; REST parses its HTTP JSON once per operation against the OpenAPI shape and fails closed with `QQL-BACKEND-ENVELOPE` on a missing or mistyped field instead of defaulting. Formula trees are plan-owned (`PlanFormula`) and collection/index configs are typed plan structs on every transport. Bindings consume the typed report natively (PyO3 `ScoredPoint` / `ExecutionReport`, `ExecutionReport.from_results([...])` for offline tests) — see the [backend compatibility](/docs/reference/backend-compatibility/) matrix, the [error codes](/docs/reference/error-codes/) reference, and the [Python](/docs/sdks/python/) / [Node](/docs/sdks/node/) / [WASM](/docs/sdks/wasm/) SDK pages.

### Qdrant 1.19 language highlights

| Feature | Notes |
|---------|--------|
| `SHOW QUOTAS` / `SET QUOTA (…)` | Cluster REST `GET|PUT /quotas` only; gRPC → `QQL-GRPC-QUOTA`; edge → `QQL-EDGE-UNSUPPORTED-QUOTA` |
| `FACET field FROM col` | In-database categorical value counts via REST `/collections/{col}/facet` and gRPC `Points.Facet` |
| `QUERY [...] FROM col` | Implicit vector array literals without requiring `VECTOR` keyword |
| `WITH PAYLOAD` default | Queries default to returning all payload fields (`true`) when omitted |
| `memory = 'cold'\|'cached'\|'pinned'` | HNSW / VECTOR / SPARSE / QUANTIZATION / indexes; `payload_memory` is cold\|cached only |
| `WHERE field MATCH PREFIX '…'` | Keyword prefix match (`prefix=true` index) |
| `WHERE SLICE (total, index)` | Deterministic id-space slice (`total ≥ 1`, `index < total`) |
| `PARAMS (idf = …)` | Sparse IDF corpus: `'global'` or `WHERE <filter>` |
| `datatype = 'turbo4'` | Dense TurboQuant 4-bit storage |
| Route affinity | **Client API only** (`RestQdrant` / `GrpcQdrant::with_route_affinity`, `pyqql.Client(route_affinity=…)`, `nqql` `{ routeAffinity }`, WASM `setRouteAffinity`) — not QQL grammar |

### Qdrant 1.20–1.21 additions (QQL 1.9, no new keywords)

| Feature | Notes |
|---------|-------|
| `QUERY TEXT … USING <field> AS TEXT` | Native BM25 over a payload text index (`scoring = 'bm25'`); `PARAMS (bm25_k, bm25_b)` overrides |
| `WHERE field MATCH SUBSTRING '…'` | Keyword substring match; `prefix = true` index serves it |
| PiPNN, Turbo datatypes, nested indexes, `weights`, batch `on_error` | See [website language docs](https://qql.veristamp.in/docs/language/collections-indexes/) |
| `PARAMS (with_prefetch_scores = true\|false)` | Request-level `/points/query` flag; hits carry a recursive `prefetch` score tree; REST/gRPC/edge (`qdrant-edge` 0.10) parity |
| `PARAMS (max_sparse_dims = N)` | Positive sparse search ceiling; rejects `exact = true`; edge rejects with `QQL-EDGE-QUERY` |
| `WITH PARAMS (rescoring_strategy = 'auto'\|'by_segment'\|'by_shard')` | Quantized rescoring strategy on CREATE/ALTER; edge rejects |
| Validation guards | `GEO_DISTANCE` lat/lon bounds, `SCROLL LIMIT 0`, non-finite `UPSERT`/`UPDATE … SET VECTOR` vectors, sparse Turbo datatypes |

See [syntax.md](syntax.md), [filters.md](filters.md), and [the website docs](https://qql.veristamp.in/docs/) for examples.

## Guides in this folder

| Doc | What it covers |
|-----|----------------|
| [syntax.md](syntax.md) | Full language: QUERY, DML, DDL, quotas, memory/datatype, `SHARD` vs `SHARD KEY`, params, embeddings |
| [filters.md](filters.md) | `WHERE` predicates (including `MATCH PREFIX` / `SLICE`) and how they lower to Qdrant `Filter` |
| [inject_filter.md](inject_filter.md) | Host isolation: AST injection (not routing) |
| [parameters.md](parameters.md) | Prepared statements and parameter binding (`:name`, `?`) |
| [STORY.md](STORY.md) | Product history (Python → Go → Rust) |

## Companion material

- **Agent skill:** [`skills/qql-skill/`](../skills/qql-skill/) — intent maps, SDK refs, multitenancy, gaps
- **Language contract:** [`language/v1/`](../language/v1/) — grammar, fixtures, semantics
- **Examples:** [`examples/`](../examples/) — Berlin geo, SEC 10-K, medical, edge, bindings
- **Wire contracts:** `crates/qql-runtime/openapi.json`, `crates/qql-runtime/proto/`

## Two rules that never change

1. **Isolation ≠ routing.**  
   - Isolation: `WHERE tenant_id = '…'` / `inject_filter` → `Filter`  
   - Routing: `SHARD '…'` / `stmt.shard_key` → request `shard_key` / `ShardKeySelector`  
   Never put routing inside a filter.

2. **Plan is transport-neutral.**  
   `PlannedOperation` is the source of truth. REST and gRPC are projections of the same IR.
