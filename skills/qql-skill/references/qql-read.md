# QQL read reference

`SCROLL`, `COUNT`, `FACET`, projections, and `BATCH`. Deep docs: [data operations](https://qql.veristamp.in/docs/language/data-operations/), [scripts and errors](https://qql.veristamp.in/docs/language/scripts-errors/).

## Scroll, count, facet

```sql
SCROLL FROM docs WHERE status = 'active' AFTER 7 ORDER BY created_at DESC START FROM '2024-01-01T00:00:00Z'
  SHARD 'acme' WITH PAYLOAD INCLUDE (title) WITH VECTOR (dense) LIMIT 10;
COUNT FROM sec10k WHERE tenant_id = 'honeywell' SHARD 'honeywell' WITH (exact = true);
FACET room_type FROM stays WHERE price < 150 SHARD 'tenant_1' LIMIT 5 EXACT true;
```

- Scroll clause order: `WHERE`, `AFTER`, `ORDER BY ... [START FROM]`, `SHARD`, `WITH PAYLOAD`, `WITH VECTOR`, `LIMIT`. `LIMIT 0` is rejected at parse (`QQL-PARSE-POSITIVE-INTEGER`); a zero or missing limit on a bound/planned statement fails `QQL-PLAN-SCROLL-LIMIT`.
- `COUNT` may be approximate unless `WITH (exact = true)`. `FACET` aggregates in-engine (`report.facet()` → `[{value, count}]`).
- Node offers `scrollCursor` / `scrollStream`; Python pages with `AFTER` loops.

## Projections

`WITH PAYLOAD` defaults to full payload on `QUERY`; use `false`, `INCLUDE (...)`, or `EXCLUDE (...)`. `WITH VECTOR` is off by default; pass `true` or a name list.

## `BATCH` (one native RPC)

```sql
BATCH { QUERY [0.1] FROM docs LIMIT 1; QUERY [0.2] FROM docs LIMIT 3; } PARAMS (timeout = 30, consistency = majority);
BATCH { QUERY [0.1, 0.2] FROM docs USING dense LIMIT 5; QUERY [0.3, 0.4] FROM docs USING dense LIMIT 5; } PARAMS (on_error = 'fail_query');
BATCH { UPSERT INTO docs VALUES {id: 1, vector: [0.1]}; DELETE FROM docs WHERE id = 2; } WAIT false;
```

- One collection, one family (all queries or all mutations). Empty, nested, mixed, DDL, `SHOW`, `COUNT`, `SCROLL`, `FACET`, `SET QUOTA` members fail closed.
- Query batches take header `PARAMS` (`timeout`, `consistency`, `on_error`); per-query keys such as `hnsw_ef`, `max_sparse_dims`, and `with_prefetch_scores` stay on member queries. Mutation batches take `WAIT`. `WAIT false` sends `?wait=false`.
- `on_error = 'fail_query'` (Qdrant 1.20.3+): a failing member returns `ok = false` with typed `batch_error` (`QueryBatchError { code, message, point_id? }`) while others return hits. Default `'fail_batch'`. Anywhere but a query `BATCH` header → `QQL-VALIDATION-BATCH-ON-ERROR`; edge → `QQL-EDGE-UNSUPPORTED-BATCH-ON-ERROR` for `fail_query`. [Docs](https://qql.veristamp.in/docs/language/scripts-errors/#per-query-error-isolation-on_error).
- Edge fans out per member. SDKs also auto-batch adjacent compatible statements.
