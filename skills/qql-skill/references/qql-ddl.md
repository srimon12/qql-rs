# QQL DDL reference

Collections, indexes, shard keys, quotas. DDL never takes `SHARD` or mutation selectors. Unknown keys fail `QQL-VALIDATION-CONFIG` before any request. Deep docs: [collections and indexes](https://qql.veristamp.in/docs/language/collections-indexes/).

## Create, alter, drop

```sql
CREATE COLLECTION docs (
  dense VECTOR(384, COSINE),
  sparse SPARSE,
  colbert VECTOR(128, COSINE) WITH MULTIVECTOR (comparator = 'max_sim')
) WITH HNSW (m = 16, ef_construct = 100);

CREATE COLLECTION sec10k HYBRID (dense VECTOR(384, COSINE), sparse SPARSE)
WITH PARAMS (shard_number = 8, sharding_method = 'custom', shard_keys = ['honeywell', 'ge']);

CREATE COLLECTION docs2 (dense VECTOR(384, COSINE) WITH VECTOR (memory = 'cached', datatype = 'turbo4') WITH HNSW (memory = 'cold'))
WITH PARAMS (payload_memory = 'cold') WITH QUANTIZATION (type = 'scalar', memory = 'cached');

ALTER COLLECTION docs WITH VECTOR dense (HNSW (m = 32), VECTOR (memory = 'cached'));
ALTER COLLECTION docs WITH PARAMS (replication_factor = 3);
DROP COLLECTION docs;
```

- Distances: `COSINE`, `DOT`, `EUCLID`. Sparse is bare `SPARSE` (optional `WITH SPARSE (modifier = 'idf', memory = 'cached')`). `HYBRID (...)` = one dense + one sparse.
- Memory tiers `cold | cached | pinned` apply to HNSW, sparse, quantization, and indexes; dense `VECTOR (memory = ...)` and `payload_memory` reject `pinned`. Legacy `on_disk` / `always_ram` still dual-write.
- Per-vector alter: `WITH VECTOR <name> (...)`; unnamed `WITH VECTOR (...)` targets the default vector.
- Other blocks: `WITH WAL (...)` (create-only), `WITH STRICT_MODE (...)`, `WITH METADATA (...)`, `WITH OPTIMIZERS (...)`.

## Qdrant 1.20 collection options

```sql
CREATE COLLECTION docs (dense VECTOR(128, COSINE))
WITH HNSW (m = 16, indexing_algorithm = 'auto', indexing_effort = 'xhigh');
ALTER COLLECTION docs WITH VECTOR dense (HNSW (indexing_effort = 'high'));

CREATE COLLECTION products (
  small VECTOR(64, DOT) WITH VECTOR (datatype = 'turbo8'),
  large VECTOR(256, COSINE) WITH VECTOR (datatype = 'turbo16')
) WITH QUANTIZATION (type = 'turbo', bits = 8);

CREATE COLLECTION catalog (dense VECTOR(128, COSINE)) WITH PARAMS (id_tracker_memory = 'cached');
ALTER COLLECTION catalog WITH PARAMS (id_tracker_memory = 'pinned');

CREATE COLLECTION tenants (v VECTOR(8, COSINE)) WITH STRICT_MODE (enabled = true, require_tenant_filter = true);
```

| Option | Values | Notes |
|---|---|---|
| `indexing_algorithm` | `'auto'`, `'hnsw'` | PiPNN builder; CREATE/ALTER, global or per vector; edge: `QQL-EDGE-UNSUPPORTED-INDEXING-ALGORITHM` |
| `indexing_effort` | `'low'`, `'medium'`, `'high'`, `'xhigh'` | ALTER of one key leaves the other unchanged |
| `datatype` | `float32`, `float16`, `uint8`, `turbo4`, `turbo8`, `turbo16` | Create-only; Turbo types dense only; sparse Turbo is rejected at plan time (`QQL-PLAN-COLLECTION-CONFIG`); edge supports `turbo4`/`turbo8`/`turbo16` on dense vectors |
| `bits` (`type = 'turbo'`) | `1`, `1.5`, `2`, `4`, `8` | Anything else fails `QQL-VALIDATION-CONFIG` |
| `id_tracker_memory` | `'cold'`, `'cached'`, `'pinned'` | In `WITH PARAMS`; CREATE and ALTER |
| `require_tenant_filter` | `true`, `false` | Server-side enforcement; still inject the tenant filter; edge: `QQL-EDGE-UNSUPPORTED-STRICT-MODE` |

Rejected: `CREATE COLLECTION docs (dense VECTOR(4, COSINE)) WITH VECTOR (memory = 'pinned')` → `QQL-VALIDATION-CONFIG`. [Docs](https://qql.veristamp.in/docs/language/collections-indexes/#qdrant-120-collection-options).

## Qdrant 1.21 collection options

```sql
CREATE COLLECTION docs (dense VECTOR(4, COSINE))
WITH PARAMS (rescoring_strategy = 'by_shard');

ALTER COLLECTION docs WITH PARAMS (rescoring_strategy = 'by_segment');
```

| Option | Values | Notes |
|---|---|---|
| `rescoring_strategy` | `'auto'`, `'by_segment'`, `'by_shard'` | Quantized rescoring across segments; `WITH PARAMS` on CREATE/ALTER; REST top-level `rescoring_strategy`; gRPC enum; other values fail `QQL-VALIDATION-CONFIG`; edge rejects create (`QQL-EDGE-UNSUPPORTED-COLLECTION-PARAMS`) and alter (`QQL-EDGE-UNSUPPORTED-ALTER-PARAMS`) |

`qql dump` preserves `rescoring_strategy` through the typed schema. [Docs](https://qql.veristamp.in/docs/language/collections-indexes/#qdrant-121-collection-options).

## Payload indexes

```sql
CREATE INDEX ON COLLECTION docs FOR tenant_id TYPE keyword WITH (is_tenant = true);
CREATE INDEX ON COLLECTION docs FOR sku TYPE keyword WITH (prefix = true, memory = 'cached');
CREATE INDEX ON COLLECTION docs FOR body TYPE text WITH (stopwords = {languages: ['english'], custom: ['foo']});
CREATE INDEX ON COLLECTION docs FOR source TYPE text WITH (tokenizer = 'code', scoring = 'bm25');
CREATE INDEX ON COLLECTION products FOR price TYPE float WITH (nested = 'offers');
DROP INDEX ON COLLECTION docs FOR sku;
```

- Types: `keyword`, `integer`, `float`, `geo`, `text`, `bool`, `datetime`, `uuid`.
- `prefix = true` serves `MATCH PREFIX` and `MATCH SUBSTRING`. `scoring` accepts only `'bm25'`; `tokenizer` = `word|whitespace|prefix|multilingual|code` (else `QQL-PLAN-INDEX-OPTION`). BM25 `k`/`b` are query `PARAMS`.
- Sparse datatype accepts `float32`, `float16`, `uint8` only; any `turbo4`/`turbo8`/`turbo16` fails closed at plan with `QQL-PLAN-COLLECTION-CONFIG`.
- `nested = '<array_path>'` (1.20+, any type) indexes array elements separately; query with `NESTED('offers', ...)`. Empty path fails `QQL-VALIDATION-CONFIG`. [Docs](https://qql.veristamp.in/docs/language/collections-indexes/#nested-payload-indexes-qdrant-120).

## Shard keys, metadata, quotas

```sql
CREATE SHARD KEY 'acme' ON COLLECTION tenants WITH (shards_number = 2, placement = [1, 2], initial_state = 'Active');
SHOW SHARD KEYS ON COLLECTION tenants;
DROP SHARD KEY 'acme' ON COLLECTION tenants;
SHOW COLLECTIONS;
SHOW COLLECTION docs;
SHOW QUOTAS;
SET QUOTA (enabled = true, max_resident_memory_percent = 80, max_disk_usage_percent = 90) WAIT true;
```

- Shard keys define partitions; they do not route (see [qql-multitenancy.md](qql-multitenancy.md)). `101` and `'101'` are different keys.
- Quotas are REST-only (`QQL-GRPC-QUOTA`, `QQL-EDGE-UNSUPPORTED-QUOTA`). `SET QUOTA` is a full replace; `null` clears one limit; ranges fail `QQL-PLAN-QUOTA`.
- Aliases have no QQL statement: use the host `change_aliases` hook or `qql migrate --cutover <alias>`.
