---
name: qql-skill
description: "Use QQL (Qdrant Query Language) to manage collections, upsert documents, search, filter, rerank, recommend, and execute multi-stage retrieval workflows."
---

# QQL Skill

Turn retrieval intent into valid, current QQL 1.9 (Qdrant `1.21`, pinned to `v1.21.0`; `qdrant-edge` `0.10.0`) and correct SDK calls.

- One grammar for search, hybrid, multivector, mutations, DDL, multitenancy; one transport-neutral plan (`PlannedOperation`) projected to REST, gRPC, or in-process edge.
- Isolation is `inject_filter` on the AST (fail-closed). Routing is `SHARD '...'` or `stmt.shard_key`, never inside a filter.
- Unknown keys and out-of-range values fail closed before any request. Never invent syntax listed in [qql-gaps.md](references/qql-gaps.md).
- This skill is the short map. Deep detail lives in the docs at https://qql.veristamp.in/docs/ (linked per topic below).

## Intent map

| Intent | QQL |
|---|---|
| Semantic search | `QUERY 'text' FROM c USING dense LIMIT n` |
| Sparse keyword (vector) | `QUERY 'text' FROM c USING sparse LIMIT n` |
| Native BM25 over a text field (1.20+) | `QUERY TEXT 'text' FROM c USING body AS TEXT [PARAMS (bm25_k = 1.2, bm25_b = 0.75)] LIMIT n` |
| Hybrid shorthand | `QUERY TEXT 'text' FROM c USING HYBRID DENSE dense SPARSE sparse FUSION RRF LIMIT n` |
| Weighted fusion | `WITH a AS (...), b AS (...) QUERY FUSION RRF\|DBSF FROM c PREFETCH (a, b) PARAMS (weights = [0.7, 0.3]) LIMIT n` |
| Multivector / ColBERT rerank | `WITH k AS (QUERY 't' USING dense LIMIT 50) QUERY RERANK TEXT 't' MODEL 'answerai-colbert-small-v1' FROM c USING colbert PREFETCH (k) LIMIT n` |
| Cross-encoder rerank (client-side) | `... QUERY CROSS RERANK TEXT 't' MODEL 'bge-reranker-base' ON FIELD text FROM c PREFETCH (k) LIMIT n` |
| Vector literal | `QUERY [0.1, 0.2] FROM c USING dense LIMIT n` |
| Point fetch | `QUERY POINTS (1, 2) FROM c` |
| Recommend | `QUERY RECOMMEND POSITIVE (1) NEGATIVE (2) STRATEGY average_vector FROM c USING dense LIMIT n` |
| Context / discover | `QUERY CONTEXT (POSITIVE POINT 1 NEGATIVE POINT 2) ...` / `QUERY DISCOVER TARGET POINT 1 CONTEXT (...) ...` |
| Relevance feedback | `QUERY RELEVANCE FEEDBACK TARGET TEXT 't' FEEDBACK ((POINT 1, 0.9)) STRATEGY NAIVE (a=1.0, b=0.75, c=0.25) FROM c USING dense LIMIT n` |
| MMR diversity | `QUERY MMR 'text' DIVERSITY 0.5 CANDIDATES 100 FROM c USING dense LIMIT n` |
| Formula rescoring (over a CTE `k`) | `... QUERY FORMULA (score * 0.7 + popularity * 0.3) DEFAULTS (popularity = 0.0) FROM c PREFETCH (k) LIMIT n` |
| Ordered browse / sample | `QUERY ORDER BY ts DESC [START FROM v] FROM c LIMIT n` / `QUERY SAMPLE RANDOM FROM c LIMIT n` |
| Grouped hits | `... GROUP BY field SIZE 3 [LOOKUP FROM other] LIMIT n [OFFSET m]` |
| Substring filter (1.20+) | `WHERE sku MATCH SUBSTRING 'XL-'` |
| Scroll / count / facet | `SCROLL FROM c WHERE f LIMIT n` · `COUNT FROM c WHERE f WITH (exact = true)` · `FACET field FROM c WHERE f LIMIT n EXACT true` |
| Batch (one RPC) | `BATCH { stmt; stmt; } [PARAMS (on_error = 'fail_batch'\|'fail_query')] [WAIT false]` |
| Upsert | `UPSERT INTO c VALUES {id: 1, text: '...'} [UPDATE FILTER f] [UPDATE MODE insert_only\|update_only\|upsert]` |
| Payload / vector writes | `UPDATE c SET PAYLOAD = {...} [KEY 'a.b'] WHERE f` · `UPDATE c SET VECTOR dense = [...] WHERE id = 1` |
| Deletes | `DELETE FROM c WHERE f` · `DELETE PAYLOAD k1, k2 FROM c WHERE f` · `CLEAR PAYLOAD FROM c WHERE f` · `DELETE VECTOR v FROM c WHERE f` |
| PiPNN graph build (1.20) | `WITH HNSW (indexing_algorithm = 'auto'\|'hnsw', indexing_effort = 'low'\|'medium'\|'high'\|'xhigh')` |
| Turbo datatypes (1.20) | `dense VECTOR(256, COSINE) WITH VECTOR (datatype = 'turbo8'\|'turbo16')` (create-only) |
| TurboQuant 8-bit (1.20) | `WITH QUANTIZATION (type = 'turbo', bits = 8)` (`bits`: 1, 1.5, 2, 4, 8) |
| ID-tracker memory (1.20) | `WITH PARAMS (id_tracker_memory = 'cold'\|'cached'\|'pinned')`; dense `VECTOR (memory = 'pinned')` fails `QQL-VALIDATION-CONFIG` |
| Strict tenant filter (1.20) | `WITH STRICT_MODE (enabled = true, require_tenant_filter = true)` |
| Nested payload index (1.20) | `CREATE INDEX ON COLLECTION c FOR price TYPE float WITH (nested = 'offers')` |
| BM25 text index (1.20) | `CREATE INDEX ON COLLECTION c FOR body TYPE text WITH (tokenizer = 'code', scoring = 'bm25')` |
| Per-prefetch scores (1.21) | `... QUERY FUSION RRF FROM c PREFETCH (...) PARAMS (with_prefetch_scores = true) LIMIT n` |
| Sparse search ceiling (1.21) | `... QUERY 'q' FROM c USING sparse PARAMS (max_sparse_dims = 64) LIMIT n` (not with `exact = true`) |
| Rescoring strategy (1.21) | `CREATE\|ALTER COLLECTION c ... WITH PARAMS (rescoring_strategy = 'auto'\|'by_segment'\|'by_shard')` |

`QUERY` returns payloads by default; only write `WITH PAYLOAD false`/`INCLUDE`/`EXCLUDE`, never a redundant `WITH PAYLOAD true`.

## Clause order

Parse fails if clauses are out of order ([grammar](https://qql.veristamp.in/docs/reference/grammar/#query-tail-clause-order)).

```sql
[WITH c AS (QUERY ...), ...]
QUERY <expression>
FROM <collection>
[USING HYBRID [DENSE v] [SPARSE v] [FUSION RRF|DBSF] | USING <name> [AS DENSE|SPARSE|MULTI|TEXT]]
[PREFETCH (ref [WHERE f] [SCORE THRESHOLD n] [LOOKUP FROM c [VECTOR v] [SHARD k]], ...)]
[WHERE <filter>]
[SHARD '<key>' | SHARD <int>]
[PARAMS (...)]
[SCORE THRESHOLD <n>]
[GROUP BY <field> [SIZE n] [LOOKUP FROM c [WITH PAYLOAD ...] [WITH VECTOR ...]]]
[WITH PAYLOAD true|false|INCLUDE (...)|EXCLUDE (...)]
[WITH VECTOR true|false|(...)]
[LIMIT <n>] [OFFSET <n>]
```

## `PARAMS (...)` keys (per query)

| Key | Values / rule |
|---|---|
| `hnsw_ef`, `exact`, `indexed_only` | HNSW tuning |
| `max_sparse_dims` | Positive integer sparse search ceiling (1.21); rejects `exact = true`; edge rejects |
| `acorn`, `max_selectivity` | Filter-aware search; `max_selectivity` in `(0, 1]` needs `acorn = true` |
| `quantization` | `{ignore, rescore, oversampling}` |
| `idf` | `'global'` or `WHERE <filter>` (sparse IDF corpus; not isolation) |
| `bm25_k`, `bm25_b` | `AS TEXT` queries only; `k >= 0`, `b` in `[0, 1]` |
| `weights` | One finite non-negative weight per `PREFETCH` stage, `FUSION RRF` and `FUSION DBSF` (DBSF: 1.20.3+); `rrf_weights` = RRF alias, both together fail |
| `rrf_k` | RRF only |
| `with_prefetch_scores` | Boolean request-level field (1.21), not a `WITH` clause; `/points/query` and member queries of a query `BATCH` (not the header or groups; `true` needs a prefetch); rejects `GROUP BY`, `CROSS RERANK`, `PREFETCH` sources, `QUERY POINTS`; edge supports (qdrant-edge 0.10) |
| `timeout`, `consistency` | Request-level; `consistency` = `majority\|quorum\|all\|N`; edge rejects |
| `on_error` | Query `BATCH { ... }` header only: `'fail_batch'` (default) or `'fail_query'` (1.20.3+) |

`with_prefetch_scores = true` gives each hit a `prefetch` array aligned to the request prefetch tree at every nesting level: element `i` is `{score, prefetch?}` or `null` (point absent from that stage). `score: null` = present without score (sample/order-by/no query); `0.0` is valid. Scores are raw stage scores before parent rescoring (DBSF normalizes only the fused top-level score). Leaves omit `prefetch`; a single prefetch is still a one-element array; disabled/omitted requests omit the field. Invalid placement: `QQL-VALIDATION-WITH-PREFETCH-SCORES` (GROUP BY, CROSS RERANK, `true` without prefetch), `QQL-PLAN-PREFETCH-PARAMS` (PREFETCH/CROSS RERANK sources), `QQL-VALIDATION-BATCH-PARAMS` (BATCH header), `QQL-VALIDATION-POINTS-CLAUSE` (QUERY POINTS). REST keeps it top-level (`QueryRequest.with_prefetch_scores`, not `SearchParams`); gRPC uses `QueryPoints.with_prefetch_scores`; REST/gRPC/edge return the same tree; `qql convert` decodes the top-level field. SDKs expose `ScoredPoint.prefetch`, and Python `ExecutionReport.from_results` accepts hit `prefetch`. Example: [qql-query.md](references/qql-query.md#prefetch-scores-qdrant-121).

## `WITH` blocks (DDL)

| Block | Notable keys |
|---|---|
| `WITH HNSW (...)` | `m`, `ef_construct`, `memory`, `indexing_algorithm`, `indexing_effort` (global or per vector) |
| `WITH VECTOR (...)` | `datatype` (`float32\|float16\|uint8\|turbo4\|turbo8\|turbo16`), `memory` (`cold\|cached`; no `pinned`) |
| `WITH QUANTIZATION (...)` | `type = scalar\|binary\|product\|turbo`, `bits`, `always_ram`, `memory` |
| `WITH PARAMS (...)` | `shard_number`, `sharding_method`, `shard_keys`, `replication_factor`, `payload_memory`, `id_tracker_memory`, `rescoring_strategy` (`auto`/`by_segment`/`by_shard`, 1.21) |
| `WITH STRICT_MODE (...)` | `enabled`, `max_query_limit`, `require_tenant_filter` |
| `WITH WAL` / `WITH METADATA` / `WITH OPTIMIZERS` | WAL is create-only |
| `CREATE INDEX ... WITH (...)` | `is_tenant`, `prefix`, `tokenizer`, `scoring = 'bm25'`, `stopwords`, `memory`, `nested` |

## Vector roles

| Form | Meaning |
|---|---|
| `USING name` | Kind resolved from the collection schema |
| `AS DENSE` / `AS SPARSE` / `AS MULTI` | Explicit kind (required offline). Sparse BM25 is Qdrant's (`qdrant/bm25` inference or edge `EdgeBm25`) |
| `USING field AS TEXT` | Payload text index with `scoring = 'bm25'`; plain `QUERY TEXT '...'` only, nothing embedded |
| `USING HYBRID ...` | Dense + sparse fusion; same AST as `QUERY HYBRID` |
| no `USING` | Schema must hold exactly one compatible vector; unknown kind fails `QQL-VECTOR-KIND` |

## Batch errors (`on_error = 'fail_query'`)

A failing member returns `ok = false`, no `data`, message `QQL-BATCH-QUERY-ERROR [<code>]: <message>`, and typed `batch_error` (`QueryBatchError { code, message, point_id? }`, `code` = `point_not_found\|not_found\|bad_request\|other`). `on_error` elsewhere fails `QQL-VALIDATION-BATCH-ON-ERROR`; edge supports `fail_batch` only. See [on_error](https://qql.veristamp.in/docs/language/scripts-errors/#per-query-error-isolation-on_error).

## Backends

| Backend | Notes |
|---|---|
| REST | Full surface incl. `SHOW QUOTAS` / `SET QUOTA` |
| gRPC | Same plan as proto; no quotas (`QQL-GRPC-QUOTA`) |
| Edge (`qdrant-edge` 0.10.0) | Supports `with_prefetch_scores` offline; rejects shards, quotas, `GROUP BY ... LOOKUP FROM`, PiPNN, strict mode, `rescoring_strategy`, `max_sparse_dims` (`QQL-EDGE-QUERY`), weighted DBSF, `fail_query` (`QQL-EDGE-UNSUPPORTED-*`). See [capabilities](https://qql.veristamp.in/docs/edge/capabilities/) |

## Routing table

| Need | Skill reference | Docs |
|---|---|---|
| `QUERY` forms, fusion, rerank, formula, BM25 | [qql-query.md](references/qql-query.md) | [queries](https://qql.veristamp.in/docs/language/queries/), [hybrid](https://qql.veristamp.in/docs/guides/hybrid-retrieval/) |
| Filters incl. `MATCH SUBSTRING` | [qql-filters.md](references/qql-filters.md) | [filters](https://qql.veristamp.in/docs/language/filters/#match-a-substring) |
| `SCROLL` / `COUNT` / `FACET` / `BATCH` | [qql-read.md](references/qql-read.md) | [data operations](https://qql.veristamp.in/docs/language/data-operations/), [scripts](https://qql.veristamp.in/docs/language/scripts-errors/) |
| Upserts, payload / vector writes, deletes | [qql-mutations.md](references/qql-mutations.md) | [data operations](https://qql.veristamp.in/docs/language/data-operations/) |
| Collections, indexes, 1.20/1.21 options, quotas | [qql-ddl.md](references/qql-ddl.md) | [collection options](https://qql.veristamp.in/docs/language/collections-indexes/#qdrant-120-collection-options) |
| Placeholders, binding, `PARAMS` | [qql-params.md](references/qql-params.md) | [binding](https://qql.veristamp.in/docs/language/queries/#parameter-binding--prepared-queries) |
| Embedding roles, BM25, ColBERT, CLIP | [qql-embeddings.md](references/qql-embeddings.md) | [embeddings](https://qql.veristamp.in/docs/guides/embeddings-reranking/) |
| Tenancy, `SHARD`, `inject_filter` | [qql-multitenancy.md](references/qql-multitenancy.md) | [multitenancy](https://qql.veristamp.in/docs/guides/multitenancy/), [filter injection](https://qql.veristamp.in/docs/guides/filter-injection/) |
| `qql` CLI | [cli.md](references/cli.md) | [CLI](https://qql.veristamp.in/docs/tools/cli/) |
| `qql convert` / `record` / `migrate` / `dump` / edge seed | [convert-migration.md](references/convert-migration.md) | [convert](https://qql.veristamp.in/docs/operations/convert/), [migration](https://qql.veristamp.in/docs/operations/cluster-migration/) |
| Install, versions | [qql-install.md](references/qql-install.md) | [installation](https://qql.veristamp.in/docs/getting-started/installation/) |
| What is open (do not invent) | [qql-gaps.md](references/qql-gaps.md) | [backend compatibility](https://qql.veristamp.in/docs/reference/backend-compatibility/) |
| SDKs | [python](references/python-sdk.md) · [node](references/node-sdk.md) · [wasm](references/wasm-sdk.md) · [rust](references/rust-sdk.md) | [SDKs](https://qql.veristamp.in/docs/sdks/) |
| Error codes | — | [error codes](https://qql.veristamp.in/docs/reference/error-codes/) |

Runnable QQL files live in [`examples/`](examples/).
