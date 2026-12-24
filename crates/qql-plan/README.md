# qql-plan

Transport-neutral lowering: **AST → `PlannedOperation`**.

## Proposition

One plan for every backend. REST is a **projection** (`to_rest_route`); gRPC
maps the **same** typed structs to protobuf. Never invent wire shapes in
bindings — plan here once.

```
Stmt (qql-core)
    │ plan()
    ▼
PlannedOperation          ← source of truth
    ├── filter            → REST filter / gRPC Filter
    ├── shard_key         → REST shard_key / gRPC ShardKeySelector
    ├── to_rest_route()   → Route { method, path, query, body }
    └── gRPC match arm    → typed protobuf (runtime)
```

**Filter never carries `shard_key`.** Isolation and routing are siblings on the
request (OpenAPI + proto both model it that way).

## Usage

```rust
use qql_core::parser::Parser;
use qql_plan::plan::{plan, to_rest_route, try_route};

let stmt = Parser::parse(
    "QUERY TEXT 'hello' FROM docs USING dense SHARD 'acme' LIMIT 5"
)?;
let op = plan(&stmt)?;
let route = to_rest_route(&op)?;   // fallible REST projection
// Prefer try_route(&stmt) when you want plan + projection in one call.
```

## PlannedOperation (selected)

| Family | Variants |
|--------|----------|
| Search | `Query`, `QueryGroups`, `GetPoints`, `Scroll`, `Count`, `Facet` |
| Mutations | `Upsert`, `Delete`, `ClearPayload`, `DeletePayload`, `UpdateVectors`, `DeleteVectors`, `UpdatePayload` |
| DDL | `CreateCollection`, `UpdateCollection`, indexes, **`CreateShardKey` / `DropShardKey` / `ListShardKeys`** |
| Quotas | **`GetQuotas`** / **`SetQuotas`** → REST `GET|PUT /quotas` (Qdrant ≥ 1.19) |
| Client-side | `CrossRerank` (no single Qdrant route) |

### Batch families

- **Query** — contiguous same-collection searches → `/points/query/batch` (`CrossRerank` is Single)
- **Mutation** — contiguous same-collection mutations, including `DELETE PAYLOAD` → `/points/batch`
- **Single** — DDL, scroll, count, facet, quotas, `CrossRerank`, …

### Semantic primitives

`PlanPointId`, `PlanVectorValue` (Dense / Sparse / MultiDense), `PlanQueryInput`,
typed formula trees — stay typed until a transport boundary.
`MemoryPlacement` / `VectorDatatype` re-exported from `qql-core`.
String point IDs are validated as UUIDs at plan time (`QQL-PLAN-POINT-ID`):
that is Qdrant's wire requirement (numeric or UUID point IDs), not a QQL
restriction.

### Typed formula (`PlanFormula` → proto / edge)

`qql-plan/src/formula_types.rs` owns the formula tree. REST serializes the
OpenAPI `Expression` straight from it; gRPC converts it directly via
`plan_formula_to_grpc` (`PlanFormula` → `qdrant::Expression`) with no JSON
round-trip (`CASE` conditions and datetime `TARGET` inference apply on gRPC
too). Edge maps `$score` to the reserved score variable and fails closed on
`MAX` / `MIN` / `ACOSH` (`QQL-EDGE-UNSUPPORTED-FORMULA-FUNCTION`).

### Typed DDL IR (no JSON-as-IR)

Collection / index / quantization / optimizer configs are plan-owned typed
structs (`DenseVectorParams`, `SparseVectorParams`, `CollectionParams`,
`MaxOptimizationThreads`, `IndexOptions`, … in `ddl_types` / `index_types` /
`quantization`). REST serializes them to exact OpenAPI bodies (`ddl_rest`);
gRPC converts them directly to protobuf. Invalid tokenizer or field-type
values fail at plan time (`QQL-PLAN-INDEX-TYPE`, `QQL-PLAN-INDEX-OPTION`);
out-of-range DDL integers fail closed on gRPC (`QQL-GRPC-DDL-RANGE`).
Per-vector `ALTER COLLECTION … WITH VECTOR <name>` / `WITH SPARSE <name>`
diffs lower onto typed PATCH `vectors` / `sparse_vectors` maps
(`QQL-PARSE-VECTOR-DIFF` / `QQL-PLAN-VECTOR-DIFF` for `datatype` and
duplicates).

### Qdrant 1.19–1.21 lowering notes

| Surface | Plan behavior |
|---------|----------------|
| `SET QUOTA (…)` | **Full replace** body (`SetQuotaRequest`). Omitted keys / `key = null` are unset in the PUT body — not a merge of the previous config. Invalid keys/ranges → `QQL-PLAN-QUOTA`. Optional `WAIT` → query `?wait=`. |
| `PARAMS (idf = …)` | `'global'` or `WHERE <filter>`; empty lowered corpus → `QQL-PLAN-IDF`. |
| `MATCH PREFIX` / `SLICE` | `MatchValue::Prefix` / `SliceCondition` on the filter IR. |
| `memory` / `payload_memory` / `datatype` / keyword `prefix` | Forwarded on collection, vector, HNSW, quantization, and index REST bodies. |
| `PARAMS (with_prefetch_scores = …)` | Top-level `QueryRequest` field / gRPC `QueryPoints.with_prefetch_scores`; validated against `GROUP BY`, `CROSS RERANK`, `PREFETCH` sources, `QUERY POINTS`, `BATCH` headers, and `true` without prefetch. |
| `PARAMS (max_sparse_dims = N)` | `SearchParams.max_sparse_dims`; positive integer, rejects `exact = true` (`QQL-VALIDATION-SEARCH-PARAM` / `QQL-PLAN-PARAMS`). |
| `WITH PARAMS (rescoring_strategy = …)` | Top-level `rescoring_strategy` enum on create/update collection bodies (`QQL-PLAN-COLLECTION-CONFIG` on invalid hand-built value). |
| 1.21 guards | `GEO_DISTANCE` origin bounds (`QQL-PLAN-GEO-COORDS`), non-finite vectors (`QQL-PLAN-NON-FINITE-VECTOR`), `SCROLL LIMIT 0` (`QQL-PLAN-SCROLL-LIMIT`), sparse Turbo datatype (`QQL-PLAN-COLLECTION-CONFIG`). |

```rust
let op = plan(&Parser::parse(
    "SET QUOTA (enabled = true, max_resident_memory_percent = 80) WAIT true;"
)?)?;
let route = to_rest_route(&op)?; // PUT /quotas?wait=true
```

`to_rest_route` projects **one** route. Statements with no single route fail
closed instead of emitting an incomplete body: `CROSS RERANK`
(`QQL-REST-CLIENT-SIDE`), `OVERWRITE` (`QQL-REST-OVERWRITE-BATCH-ONLY`), and
`CREATE COLLECTION` carrying `shard_keys` / `read_fan_out_*`
(`QQL-REST-MULTI-STEP` — the runtime applies the steps from
`ddl::create_collection_rest_steps`). `compile_statement` keeps `stmt_type`
with `route: None` for all three.

## Modules

Public crate surface. REST projection lives in `routing`; `plan` re-exports
`to_rest_route` / `try_route` so existing `qql_plan::plan::*` paths stay valid.

| Module | Role |
|--------|------|
| `plan` | `plan` / `plan_template` → `PlannedOperation`. Re-exports `to_rest_route`, `try_route`. |
| `routing` | `Route`, `to_rest_route`, `try_route`, `compile_statement` |
| `query` / `mutation` / `ddl` | Lowering (including quotas / IDF / memory) |
| `filter` | `FilterExpression` only (no routing fields) |
| `formula_types` | `PlanFormula` OpenAPI `Expression` tree, `FormulaDefault` bindings |
| `types` | Request IR façade (`SetQuotaRequest`, `IdfSearchParams`, …) |
| `batch` | `BatchGrouper`, `BatchKey`, query/update batch builders |
| `semantic` | `PlanPointId`, `PlanVectorValue`, `PlanQueryInput` |

## Docs

- [AGENTS.md](https://github.com/srimon12/qql-rs/blob/main/AGENTS.md) pipeline · [Syntax](https://github.com/srimon12/qql-rs/blob/main/docs/syntax.md) · [Multitenancy](https://github.com/srimon12/qql-rs/blob/main/skills/qql-skill/references/qql-multitenancy.md)

## Test

```bash
cargo test -p qql-plan
```
