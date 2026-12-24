# QQL gaps (active only)

Do **not** invent syntax for anything here. Everything not listed here and documented in [SKILL.md](../SKILL.md) or the [docs](https://qql.veristamp.in/docs/) ships. Matrix: [backend compatibility](https://qql.veristamp.in/docs/reference/backend-compatibility/), [edge capabilities](https://qql.veristamp.in/docs/edge/capabilities/).

## No QQL syntax (host or CLI only)

| Need | Use instead |
|---|---|
| Collection aliases (`CREATE ALIAS` does not exist) | Host `change_aliases` hook or `qql migrate --cutover <alias>`; edge rejects `QQL-VALIDATION-ALIASES` |
| Storage optimization | Host `optimize_collection` (in-process backends only) or `qql edge optimize <coll>` |
| Route affinity | Client option: Rust `with_route_affinity`, `pyqql.Client(route_affinity=…)`, Node `{ routeAffinity }`, WASM `setRouteAffinity`; N/A on edge |
| Snapshots | Server snapshots, `qql edge bootstrap`, or `qql dump` |

## gRPC

| Gap | Code |
|---|---|
| `SHOW QUOTAS` / `SET QUOTA` (no public quota service) | `QQL-GRPC-QUOTA` — use REST |

## Edge (`qdrant-edge` 0.10.0)

| Unsupported | Code / alternative |
|---|---|
| `SHARD` routing, shard-key DDL | `QQL-EDGE-UNSUPPORTED-SHARD`, `-SHARD-KEY` |
| `GROUP BY ... LOOKUP FROM` (plain `GROUP BY` works) | `QQL-EDGE-UNSUPPORTED-GROUP-LOOKUP` |
| Quotas | `QQL-EDGE-UNSUPPORTED-QUOTA` |
| PiPNN `indexing_algorithm` / `indexing_effort` | `QQL-EDGE-UNSUPPORTED-INDEXING-ALGORITHM` |
| `STRICT_MODE` (incl. `require_tenant_filter`) | `QQL-EDGE-UNSUPPORTED-STRICT-MODE` |
| Weighted `FUSION DBSF` (weighted RRF works; weights not mapped to engine yet) | `QQL-EDGE-UNSUPPORTED-DBSF-WEIGHTS` |
| `BATCH ... PARAMS (on_error = 'fail_query')` (`fail_batch` works) | `QQL-EDGE-UNSUPPORTED-BATCH-ON-ERROR` |
| `PARAMS (timeout\|consistency)` | `QQL-EDGE-UNSUPPORTED-TIMEOUT`, `-CONSISTENCY` |
| `PARAMS (max_sparse_dims = ...)` | `QQL-EDGE-QUERY` (use remote Qdrant) |
| `rescoring_strategy` on create / alter | `QQL-EDGE-UNSUPPORTED-COLLECTION-PARAMS` / `-ALTER-PARAMS` |
| `ALTER ... WITH PARAMS` / `QUANTIZATION`; per-vector fields other than `HNSW`; sparse diffs | `-ALTER-PARAMS`, `-ALTER-QUANTIZATION`, `-VECTOR-DIFF`, `-SPARSE-DIFF` |
| Create-time `WITH PARAMS` beyond `on_disk_payload` | `QQL-EDGE-UNSUPPORTED-COLLECTION-PARAMS` |
| `RECOMMEND STRATEGY average_vector`; point-ID-only inputs | `-RECOMMEND-STRATEGY`, `-POINT-REF` |
| Formula `MAX` / `MIN` / `ACOSH` | `QQL-EDGE-UNSUPPORTED-FORMULA-FUNCTION` |
| `CROSS RERANK` without `reranker_model` / `rerank_endpoint` | `QQL-EDGE-UNSUPPORTED-CROSS-RERANK` |
| Snapshot creation; edge → edge migrate | Seed with `qql edge bootstrap`; publish with `qql --edge migrate --target-url` |
| Point IDs other than integers / UUIDs | `QQL-EDGE-INVALID-POINT-ID` |

Supported offline in 0.10: `PARAMS (with_prefetch_scores = true|false)` with the same recursive `prefetch` hit tree as REST/gRPC (prefetches only; groups/cross rerank are rejected by plan validation as on every backend).

Opt-in on edge (not gaps): multivector (`multi_model`), CLIP (`image_model`), cross-encoder (`reranker_model`). Batches fan out per member.
