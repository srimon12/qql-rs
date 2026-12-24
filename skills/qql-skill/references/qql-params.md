# QQL params reference

Placeholders, binding, prepared statements, and inference inputs; one contract across Python, Node, WASM, Rust. `PARAMS (...)` search keys are tabled in [SKILL.md](../SKILL.md). Deep docs: [parameter binding](https://qql.veristamp.in/docs/language/queries/#parameter-binding--prepared-queries).

## Placeholders

```sql
QUERY TEXT :q FROM docs WHERE category = :cat LIMIT :lim;
QUERY TEXT ? FROM docs WHERE department = ? LIMIT ?;
QUERY POINT :point_id FROM events SHARD :tenant LIMIT :lim OFFSET :offset;
QUERY 'coffee' FROM venues WHERE price < :f.max_price AND city = :f.city LIMIT 5;
```

| Rule | Error |
|---|---|
| `:name` or `?`, never both in one statement | `QQL-BIND-MIXED-STYLE` |
| Unbound placeholder fails before any request | `QQL-BIND-MISSING-PARAM` |
| Extra positional values | `QQL-BIND-UNUSED-PARAMS` |
| Wrong type (e.g. `SHARD :t` must be string or non-negative int) | `QQL-BIND-TYPE-MISMATCH` |
| Re-binding a bound `Stmt` | `QQL-BIND-ALREADY-BOUND` |
| Batch params list length != statement count | `QQL-BIND-BATCH-LENGTH` |

- `$name` is an identifier, never a placeholder. `{a:b}` is a dict; write `{key: :val}` to bind a value. Comments and strings never substitute.
- Dotted paths bind nested dicts (`{"f": {"city": "Pune"}}` → `:f.city`). Numpy / typed arrays bind as packed `f32`.
- `LIMIT 0` is rejected at parse.

## Binding per SDK

```python
client.execute("QUERY TEXT :q FROM docs LIMIT :limit", params={"q": "ml", "limit": 10})
client.execute(["QUERY TEXT :q FROM docs LIMIT 5", "QUERY TEXT :q FROM articles LIMIT 10"], params=[{"q": "a"}, {"q": "b"}])
stmt = pyqql.parse("QUERY TEXT :q FROM docs LIMIT :limit")[0]
route = stmt.compile_route(params={"q": "x", "limit": 5})   # {method, path, payload}, no I/O
```

```js
await client.execute("QUERY TEXT ? FROM docs LIMIT ?", { params: ["ml", 10] });
const [stmt] = parse("QUERY TEXT :q FROM docs LIMIT :lim");
const bound = stmt.bind({ q: "x", lim: 10 });
```

WASM takes a JS object/array (never a JSON string); Rust uses `bind_named` / `bind_positional` and `execute_with_params`. `bind` returns a new statement; the template stays reusable. Log previews: Python `bind(..., truncate_vectors=True)`, Node/WASM `{ truncateVectors: true }`, Rust `bind_named_readable` — never on the execute path.

## Inference inputs

```sql
QUERY TEXT 'hi' MODEL 'm' OPTIONS {temperature: 0.5} FROM docs USING dense LIMIT 1;
QUERY IMAGE 'https://x/y.jpg' MODEL 'clip' OPTIONS {size: 512} FROM docs USING img LIMIT 1;
QUERY OBJECT {a: 1} MODEL 'm' FROM docs USING dense LIMIT 5;
```

`OPTIONS` and `OBJECT` need no `MODEL`. Per-point `vector: {text|image|object: ..., model, options}` reuses the same shapes.
