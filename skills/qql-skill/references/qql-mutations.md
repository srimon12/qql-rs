# QQL mutation reference

Point, payload, and vector writes. Mutations take `WHERE` selectors, optional `SHARD`, and `WAIT`. Deep docs: [data operations](https://qql.veristamp.in/docs/language/data-operations/).

## Upsert

```sql
UPSERT INTO docs VALUES
  {id: 1, text: 'Qdrant vector database', category: 'tech'},
  {id: 2, text: 'Rust programming language', category: 'programming'}
  USING DENSE MODEL 'all-minilm:l6-v2';
UPSERT INTO docs VALUES {id: 1, text: 'body', title: 'Overview'}
  USING DENSE MODEL 'all-minilm' ON FIELD text INTO dense, DENSE MODEL 'all-minilm' ON FIELD title INTO title_vec;
UPSERT INTO docs VALUES {id: 1, vector: {dense: [0.1, 0.2], sparse: {indices: [1, 5], values: [0.5, 0.8]}, colbert: [[0.1, 0.2], [0.3, 0.4]]}};
UPSERT INTO docs VALUES {id: 1, vector: {text: 'hello', model: 'm'}};
UPSERT INTO docs VALUES {id: 1, vector: [0.1, 0.2]} WITH PAYLOAD {id: 'legacy_id', category: 'tech'};
UPSERT INTO sec10k VALUES {id: 1, tenant_id: 'honeywell'} SHARD 'honeywell';
UPSERT INTO docs VALUES :rows;
```

- Bare `vector: [...]` targets the default vector; maps target named vectors; sparse is `{indices, values}`; multivector is `[[...]]`.
- Inference dicts: `{text|image: '...', model}` or `{object: {...}, model}`; only string `text`/`image` or object `object` claim that shape.
- Point-level `WITH PAYLOAD {...}` avoids collisions with `id`/`vector` keys (duplicates fail `QQL-PARSE-DUPLICATE-KEY`). In bound rows use the reserved `"$payload"` key.
- `VALUES :rows` binds one point dict or a list (pairs with SDK `upsert_many` / `upsertMany`).
- Non-finite dense/sparse/multi vector elements (and inference options/object values) in `UPSERT` or `UPDATE … SET VECTOR` fail closed at plan: vectors `QQL-PLAN-NON-FINITE-VECTOR`, options/objects `QQL-PLAN-NON-FINITE`.

## Conditional upsert

```sql
UPSERT INTO docs VALUES {id: 1, vector: [0.1]} UPDATE FILTER status = 'active' UPDATE MODE update_only;
```

`UPDATE MODE` is `insert_only | update_only | upsert`. Either guard may appear alone, each at most once, in either order.

## Update vectors and payload

```sql
UPDATE docs SET VECTOR dense = [0.1, 0.2, 0.3] WHERE id = 1;
UPDATE docs SET VECTOR VALUES {id: 1, vector: [0.1, 0.2]}, {id: 2, vector: {dense: [0.3, 0.4]}};
UPDATE docs SET PAYLOAD = {status: 'reviewed'} WHERE category = 'tech';
UPDATE docs SET PAYLOAD = {a: 1} KEY 'a.b' WHERE id = 1;
BATCH { UPDATE docs SET PAYLOAD = {a: 1} OVERWRITE WHERE id = 1; UPDATE docs SET PAYLOAD = {b: 2} WHERE id = 2; };
```

- Payload default is merge; `KEY 'a.b'` merges at a path; `OVERWRITE` replaces and runs only inside `BATCH` (alone: `QQL-REST-OVERWRITE-BATCH-ONLY`).
- `UPDATE ... VECTOR` rejects `inject_filter` (`QQL-VALIDATION-FILTER-INJECT`).

## Deletes

```sql
DELETE FROM docs WHERE id IN (1, 2, 3);
CLEAR PAYLOAD FROM docs WHERE status = 'archived';
DELETE PAYLOAD status, draft FROM docs WHERE category = 'tech';
DELETE VECTOR dense, colbert FROM docs WHERE category = 'temp';
```

Tenant deletes pair `WHERE tenant_id = ...` with host `inject_filter` ([qql-multitenancy.md](qql-multitenancy.md)).
