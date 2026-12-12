# QQL multitenancy and `inject_filter`

One collection, many tenants. **Isolation is a filter** (required). **Custom sharding is routing** (optional). Deep docs: [multitenancy](https://qql.veristamp.in/docs/guides/multitenancy/), [recipes](https://qql.veristamp.in/docs/guides/multitenancy-recipes/), [filter injection](https://qql.veristamp.in/docs/guides/filter-injection/).

| Concern | QQL | REST | gRPC | Host |
|---|---|---|---|---|
| Isolation | `WHERE tenant_id = '…'` | `filter` | `Filter` | `inject_filter(stmt, "tenant_id", "=", t)` — always |
| Routing | `SHARD '…'` / `SHARD 101` / `SHARD :t` | `shard_key` | `shard_key_selector` | `stmt.shard_key = t` (Py) · `stmt.shardKey` (Node/WASM) · `set_shard_key` (Rust) |
| Partitions | `CREATE SHARD KEY '…'` | shard key API | `CreateShardKey` | — |
| Server enforcement | `WITH STRICT_MODE (require_tenant_filter = true)` (1.20) | strict mode | strict mode | still inject |

`filter` and `shard_key` are siblings; never put routing inside a filter. There is no `inject_shard_key`.

## Pattern

```sql
CREATE COLLECTION sec10k HYBRID (dense VECTOR(384, COSINE), sparse SPARSE)
  WITH PARAMS (shard_number = 8, sharding_method = 'custom', shard_keys = ['honeywell', 'ge'])
  WITH STRICT_MODE (enabled = true, require_tenant_filter = true);
CREATE INDEX ON COLLECTION sec10k FOR tenant_id TYPE keyword WITH (is_tenant = true);

UPSERT INTO sec10k VALUES {id: 1, text: '…', tenant_id: 'honeywell'} SHARD 'honeywell';
QUERY TEXT 'supply chain risks' FROM sec10k USING sparse
  WHERE tenant_id = 'honeywell' AND SLICE (4, 1)
  SHARD 'honeywell'
  PARAMS (idf = WHERE tenant_id = 'honeywell')
  LIMIT 10;
```

- `SHARD 101` (numeric) and `SHARD '101'` (keyword) hash to different partitions; types stay end to end.
- `PARAMS (idf = 'global' | WHERE <filter>)` scopes sparse IDF stats; JSON corpus objects are rejected. It is not isolation.
- `SLICE (n, k)` is a stable sample inside a tenant, not isolation.
- Edge has no shards or strict mode (`QQL-EDGE-UNSUPPORTED-SHARD`, `-SHARD-KEY`, `-STRICT-MODE`).

## `inject_filter` (host-side, fail-closed)

```python
stmt = pyqql.parse(user_qql)[0]
pyqql.inject_filter(stmt, "tenant_id", "=", tenant)   # or stmt.inject_filter(...)
stmt.shard_key = tenant                              # optional routing after parse
client.execute(stmt)
```

| SDK | Signature |
|---|---|
| Rust | `inject_filter(&mut Stmt, field, ComparisonOp, Value) -> Result<()>` |
| Python | `inject_filter(stmt\|str, field, op, value)` or `stmt.inject_filter(...)` |
| Node | `injectFilter(str, …)` or `stmt.injectFilter(...)` |
| WASM | `stmt.injectFilter(...)` |

| Statement | Behavior |
|---|---|
| `QUERY` | ANDed into top level, every CTE, and nested prefetches |
| `SCROLL` / `COUNT` / `FACET` | Statement filter |
| `DELETE`, `CLEAR PAYLOAD`, `DELETE PAYLOAD`, `DELETE VECTOR`, `UPDATE … PAYLOAD` | Merged into the selector |
| `UPSERT` with `=` on a non-`id` field | Stamps the payload key |
| DDL, `SHOW`, `UPDATE … VECTOR`, non-`=` or `id` on `UPSERT` | Fails `QQL-VALIDATION-FILTER-INJECT` |

Rules: always inject on untrusted QQL; use `=` for policy stamps; never trust client-sent `WHERE tenant_id`; pair with `is_tenant` indexes. [Supported operators](https://qql.veristamp.in/docs/guides/filter-injection/#supported-operators).

## Checklist

1. Custom sharding: `sharding_method = 'custom'` + `shard_keys` or `CREATE SHARD KEY`.
2. Writes carry `tenant_id` payload **and** `SHARD` (if custom-sharded).
3. Reads carry `WHERE tenant_id` (injected) **and** `SHARD` (if custom-sharded).
4. Sparse multi-tenant: tenant-scoped `idf`.
5. Optional: `require_tenant_filter = true` as a server-side backstop.
