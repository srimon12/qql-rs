# QQL query reference

Every `QUERY` form, compact. Clause order and `PARAMS` keys: [SKILL.md](../SKILL.md). Deep docs: [queries](https://qql.veristamp.in/docs/language/queries/), [hybrid retrieval](https://qql.veristamp.in/docs/guides/hybrid-retrieval/), [formulas](https://qql.veristamp.in/docs/language/formulas/).

## Nearest, literal, image, point

```sql
QUERY TEXT 'vector database performance' FROM articles USING dense LIMIT 10;
QUERY [0.1, 0.2, 0.3] FROM docs USING dense LIMIT 10;
QUERY TEXT 'sunset over harbor' MODEL 'Qdrant/clip-ViT-B-32-text' FROM photos USING image LIMIT 10;
QUERY IMAGE '/path.jpg' MODEL 'Qdrant/clip-ViT-B-32-vision' FROM photos USING image LIMIT 10;
QUERY POINT 42 FROM docs USING dense LIMIT 10;
QUERY POINTS (1, 2, '550e8400-e29b-41d4-a716-446655440000') FROM docs;
```

- `VECTOR` before a literal is optional. Literals never call the embedder.
- `QUERY POINTS` fetches by ID: no `USING`, no scoring, result is points (`report.points()`).
- Offline (no schema) write `USING dense AS DENSE`.

## Hybrid shorthand

```sql
QUERY TEXT 'kubernetes deployment' FROM incidents USING HYBRID DENSE dense SPARSE sparse FUSION RRF LIMIT 10;
QUERY 'kubernetes deployment' FROM incidents USING HYBRID LIMIT 10;
QUERY HYBRID TEXT 'kubernetes deployment' DENSE dense SPARSE sparse FUSION RRF FROM incidents LIMIT 10;
```

All three expand to the same AST. Bare `USING HYBRID` needs exactly one dense and one sparse vector. `FUSION` defaults to `RRF`.

## Native BM25 (`AS TEXT`, Qdrant 1.20+ / `qdrant-edge` 0.10.0)

```sql
CREATE INDEX ON COLLECTION docs FOR body TYPE text WITH (tokenizer = 'code', scoring = 'bm25');
QUERY TEXT 'vector database' FROM docs USING body AS TEXT WHERE lang = 'en' PARAMS (bm25_k = 1.2, bm25_b = 0.75) LIMIT 10;
WITH
  semantic AS (QUERY 'vector database' USING dense LIMIT 100),
  lexical AS (QUERY TEXT 'vector database' USING body AS TEXT LIMIT 100)
QUERY FUSION RRF FROM docs PREFETCH (semantic, lexical) LIMIT 10;
```

- `AS TEXT` names a payload text field, not a vector. Plain `TEXT '...'` only: `MODEL`, options, `MMR`, `AS MULTI` fail `QQL-PLAN-VECTOR-KIND`.
- `bm25_k` / `bm25_b` on any other query fail `QQL-VALIDATION-SEARCH-PARAM`. Works as a `PREFETCH` stage. [Docs](https://qql.veristamp.in/docs/language/queries/#native-full-text-bm25-as-text).

## Fusion over prefetches (weighted)

```sql
WITH
  dense AS (QUERY 'shoes' FROM products USING semantic AS DENSE WHERE category = 'tech' LIMIT 100),
  sparse AS (QUERY 'shoes' FROM products USING lexical AS SPARSE LIMIT 100)
QUERY FUSION DBSF FROM products
PREFETCH (dense SCORE THRESHOLD 0.6, sparse)
PARAMS (weights = [0.75, 0.25])
LIMIT 10;
```

- `weights`: one finite, non-negative value per prefetch, in order; length must equal the prefetch count. Works for `FUSION RRF` and `FUSION DBSF` (weighted DBSF needs Qdrant 1.20.3+; edge rejects `QQL-EDGE-UNSUPPORTED-DBSF-WEIGHTS` because per-prefetch DBSF weights are not mapped to the engine yet).
- `rrf_weights` is an RRF alias; setting both fails `QQL-VALIDATION-SEARCH-PARAM`. `weights` on a non-fusion query fails `QQL-PLAN-RRF-PARAMS`. `rrf_k` stays RRF-only. `qql fmt` emits `weights`.
- Full leg shape: `PREFETCH (name WHERE f SCORE THRESHOLD n LOOKUP FROM c VECTOR v SHARD k)`. CTEs may prefetch earlier CTEs (coarse-to-fine). [Docs](https://qql.veristamp.in/docs/language/queries/#fusion-weights).

## Prefetch scores (Qdrant 1.21)

```sql
WITH
  dense AS (QUERY 'shoes' FROM products USING semantic AS DENSE LIMIT 100),
  lexical AS (QUERY TEXT 'shoes' FROM products USING body AS TEXT LIMIT 100)
QUERY FUSION DBSF FROM products
PREFETCH (dense, lexical)
PARAMS (weights = [0.75, 0.25], with_prefetch_scores = true)
LIMIT 10;
```

- Syntax is `PARAMS (with_prefetch_scores = true|false)`, a boolean in the query tail; **not** a `WITH` clause. It is request-level: REST body top-level `with_prefetch_scores` (not `SearchParams`), gRPC `QueryPoints.with_prefetch_scores`. Set it on member queries inside a query `BATCH`; the `BATCH` header rejects it.
- Valid on `/points/query` (and `/points/query/batch` members), not `/points/query/groups`. Rejections: `GROUP BY` and `CROSS RERANK` fail `QQL-VALIDATION-WITH-PREFETCH-SCORES`; `true` without `PREFETCH` fails the same (`HYBRID` expands to two prefetches); `PREFETCH` / `CROSS RERANK` sources fail `QQL-PLAN-PREFETCH-PARAMS`; `BATCH` header fails `QQL-VALIDATION-BATCH-PARAMS`; `QUERY POINTS` rejects `PARAMS` with `QQL-VALIDATION-POINTS-CLAUSE`. `false` without a prefetch is allowed and simply sends `false`.
- Result: each hit's `prefetch` array mirrors the request prefetch tree at every nesting level. Element `i` is `{score, prefetch?}` or `null` (point absent from that stage). `score: null` = present without score (sample, order-by, no query); `0.0` is a valid score (test presence, not truthiness). Leaves omit `prefetch`; a single prefetch is still a one-element array. Scores are raw stage scores before parent rescoring; `FUSION DBSF` normalizes only the fused top-level score. Omitted/`false` requests omit the field.
- Parity: REST, gRPC (`unset kind` = absent element, `Unscored` = `score: null`), and edge on `qdrant-edge` 0.10 return the same tree; `qql convert` decodes top-level `with_prefetch_scores`; SDKs expose `ScoredPoint.prefetch`; Python `ExecutionReport.from_results` accepts hit `prefetch`. [Docs](https://qql.veristamp.in/docs/language/queries/#prefetch-scores-qdrant-121).

## Rerank

```sql
WITH candidates AS (QUERY TEXT 'vector database latency' FROM docs USING dense LIMIT 100)
QUERY RERANK TEXT 'vector database latency' MODEL 'answerai-colbert-small-v1' FROM docs USING colbert PREFETCH (candidates) LIMIT 10;

WITH candidates AS (QUERY TEXT 'vector database latency' FROM docs USING dense LIMIT 50)
QUERY CROSS RERANK TEXT 'vector database latency' MODEL 'bge-reranker-base' ON FIELD text FROM docs PREFETCH (candidates) LIMIT 10;

QUERY NEAREST VECTOR [[0.1, 0.2], [0.3, 0.4]] FROM docs USING colbert LIMIT 10;
```

- `RERANK` = ColBERT MaxSim on a `WITH MULTIVECTOR (comparator = 'max_sim')` column; host needs `embed_multi` (or pass `VECTOR [[...]]`). Token dim must match the model (BGE-M3 1024, small ColBERT 128).
- `CROSS RERANK` is client-side pair scoring (`ON FIELD`, default `text`); host needs `rerank_pairs`. Offline `compile` / `try_route` reject it; execute via `Client` / `Executor`.

## Recommend, context, discover, feedback

```sql
QUERY RECOMMEND POSITIVE (101, 102) NEGATIVE (201) STRATEGY average_vector FROM catalog USING dense WHERE in_stock = true SCORE THRESHOLD 0.5 LIMIT 20;
QUERY CONTEXT (POSITIVE POINT 1 NEGATIVE POINT 2, POSITIVE POINT 3 NEGATIVE POINT 4) FROM docs USING dense LIMIT 10;
QUERY DISCOVER TARGET POINT 1 CONTEXT (POSITIVE POINT 2 NEGATIVE POINT 3) FROM catalog USING dense PARAMS (hnsw_ef = 128) LIMIT 15;
QUERY RELEVANCE FEEDBACK TARGET TEXT 'query_text' FEEDBACK ((POINT 1, 0.9), (POINT 2, 0.1)) STRATEGY NAIVE (a = 1.0, b = 0.75, c = 0.25) FROM docs USING dense LIMIT 10;
```

`STRATEGY` on recommend is optional (edge rejects `average_vector`). Point-ID inputs need materialized vectors on edge.

## Order, sample, MMR

```sql
QUERY ORDER BY created_at DESC START FROM '2024-01-01T00:00:00Z' FROM docs WHERE status = 'published' LIMIT 20;
QUERY SAMPLE RANDOM FROM docs LIMIT 10;
QUERY MMR 'emergency triage' DIVERSITY 0.5 CANDIDATES 100 FROM docs USING dense LIMIT 10;
```

`ORDER BY` defaults to `ASC`; prefer `START FROM` over deep `OFFSET`. For stable buckets use `WHERE SLICE (n, k)`, not `SAMPLE`. MMR `DIVERSITY` is in `[0, 1]` and works on sparse targets.

## Formula

```sql
WITH candidates AS (QUERY TEXT 'vector database performance' FROM articles USING dense LIMIT 100)
QUERY FORMULA (score * 0.7 + popularity * 0.3) DEFAULTS (popularity = 0.0) FROM articles PREFETCH (candidates) LIMIT 20;

WITH candidates AS (QUERY TEXT 'news' FROM articles USING dense LIMIT 100)
QUERY FORMULA score + 0.3 * EXP_DECAY(published_at, TARGET = "2024-01-01T00:00:00Z", SCALE = 630720000) FROM articles PREFETCH (candidates) LIMIT 10;
```

Functions: `EXP_DECAY`, `GAUSS_DECAY`, `GEO_DISTANCE`, `SQRT`, `LOG`, `MAX`, `MIN`, `ACOSH`, `CASE WHEN ... THEN ... ELSE ... END` (edge rejects `MAX`/`MIN`/`ACOSH`). ISO `TARGET` strings infer `datetime_key`. A formula always rescores `PREFETCH` candidates; it never takes `USING` (`QQL-VALIDATION-USING`). [Function reference](https://qql.veristamp.in/docs/language/formulas/#complete-function-reference).

## Grouped hits

```sql
QUERY TEXT 'news' FROM docs GROUP BY topic SIZE 5 LOOKUP FROM topics WITH PAYLOAD INCLUDE (title) WITH VECTOR (dense) LIMIT 20 OFFSET 10;
```

`SIZE` caps hits per group; `OFFSET` maps to `group_offset`; `LOOKUP FROM` is remote-only. SDK: `report.groups()` → `[{id, hits}]`.
