/**
 * Hover documentation for QQL keywords and constructs.
 * Keep entries concise — shown in Markdown hover cards.
 */

export interface KeywordDoc {
  title: string;
  summary: string;
  example?: string;
  category: string;
}

export const KEYWORD_DOCS: Record<string, KeywordDoc> = {
  QUERY: {
    title: "QUERY",
    category: "Statement",
    summary:
      "Search or retrieve points. Modes: nearest (`TEXT`/`VECTOR`/`POINT`), `HYBRID`, `RECOMMEND`, `DISCOVER`, `FORMULA`, `FUSION`, `RERANK`, `MMR`, `ORDER BY`, `SAMPLE`, `POINTS`.",
    example: "QUERY TEXT 'hello' FROM docs USING dense LIMIT 10;",
  },
  WITH: {
    title: "WITH (CTE)",
    category: "Clause",
    summary:
      "Define named Common Table Expressions used as prefetch stages. Each CTE is an independent candidate stream that can be fused or reranked.",
    example:
      "WITH candidates AS (QUERY TEXT 'q' FROM docs USING dense LIMIT 100)\nQUERY FUSION RRF FROM docs PREFETCH (candidates) LIMIT 10;",
  },
  FROM: {
    title: "FROM",
    category: "Clause",
    summary: "Target collection for the statement.",
    example: "FROM my_collection",
  },
  WHERE: {
    title: "WHERE",
    category: "Clause",
    summary:
      "Payload filter. Supports comparison, `IN`, `MATCH`, `MATCH ANY`, `IS NULL`, geo predicates, `NESTED`, and boolean combinators.",
    example: "WHERE status = 'active' AND tags MATCH ANY ('a', 'b')",
  },
  LIMIT: {
    title: "LIMIT",
    category: "Clause",
    summary: "Maximum number of results to return.",
    example: "LIMIT 10",
  },
  OFFSET: {
    title: "OFFSET",
    category: "Clause",
    summary: "Skip the first N results (pagination). Works with `ORDER BY` and `GROUP BY`.",
  },
  USING: {
    title: "USING",
    category: "Clause",
    summary:
      "Named vector to search against. Forms: `USING dense`, `USING colbert AS MULTI`, `USING HYBRID DENSE d SPARSE s FUSION RRF`.",
    example: "USING dense",
  },
  TEXT: {
    title: "TEXT",
    category: "Query input",
    summary:
      "Embed this string at execute time (dense / sparse / multi depending on schema + `USING`). With `USING <field> AS TEXT` nothing is embedded: the string runs as a native Qdrant text query (BM25 when the index has `scoring = 'bm25'`; Qdrant 1.20+ / Edge 0.9+).",
    example:
      "QUERY TEXT 'semantic search' FROM docs USING dense LIMIT 10;\nQUERY TEXT 'semantic search' FROM docs USING body AS TEXT LIMIT 10;",
  },
  IMAGE: {
    title: "IMAGE",
    category: "Query input",
    summary: "Vision embedding search (e.g. CLIP). Path or URL plus optional `MODEL`.",
    example: "QUERY IMAGE '/path/img.jpg' MODEL 'clip-vit' FROM images USING image LIMIT 10;",
  },
  HYBRID: {
    title: "HYBRID",
    category: "Query mode",
    summary:
      "Dense + sparse retrieval fused with RRF or DBSF. Front-form `QUERY HYBRID …` or tail-form `USING HYBRID`.",
    example: "QUERY TEXT 'q' FROM docs USING HYBRID DENSE dense SPARSE sparse FUSION RRF LIMIT 10;",
  },
  FUSION: {
    title: "FUSION",
    category: "Query mode",
    summary:
      "Merge prefetch candidate streams. Algorithms: `RRF` (Reciprocal Rank Fusion), `DBSF` (Distribution-Based Score Fusion).",
    example: "QUERY FUSION RRF FROM docs PREFETCH (a, b) LIMIT 10;",
  },
  RRF: {
    title: "RRF",
    category: "Fusion",
    summary:
      "Reciprocal Rank Fusion. `PARAMS (rrf_k = N, weights = [..])` tune the merge; `weights` has one non-negative entry per prefetch (`rrf_weights` is a backward-compatible alias).",
    example:
      "QUERY FUSION RRF FROM docs PREFETCH (a, b) PARAMS (rrf_k = 60, weights = [2, 1]) LIMIT 10;",
  },
  DBSF: {
    title: "DBSF",
    category: "Fusion",
    summary:
      "Distribution-Based Score Fusion — normalizes score distributions before merging. `PARAMS (weights = [..])` weights each prefetch (Qdrant 1.20.3; not on Edge, `QQL-EDGE-UNSUPPORTED-DBSF-WEIGHTS`).",
    example:
      "QUERY FUSION DBSF FROM docs PREFETCH (a, b) PARAMS (weights = [0.75, 0.25]) LIMIT 10;",
  },
  PREFETCH: {
    title: "PREFETCH",
    category: "Clause",
    summary:
      "Reference CTE stages (or nested queries) as candidate inputs for fusion / rerank / formula.",
    example: "PREFETCH (dense SCORE THRESHOLD 0.5, sparse)",
  },
  RECOMMEND: {
    title: "RECOMMEND",
    category: "Query mode",
    summary:
      "Recommend points from positive/negative examples. Strategies: `average_vector`, `best_score`, `sum_scores`.",
    example:
      "QUERY RECOMMEND POSITIVE (1, 2) NEGATIVE (3) STRATEGY average_vector FROM products LIMIT 10;",
  },
  DISCOVER: {
    title: "DISCOVER",
    category: "Query mode",
    summary: "Explore vector space around a target using positive/negative context pairs.",
    example: "QUERY DISCOVER TARGET 1 CONTEXT (POSITIVE 2 NEGATIVE 3) FROM items LIMIT 10;",
  },
  FORMULA: {
    title: "FORMULA",
    category: "Query mode",
    summary:
      "Score shaping with arithmetic, `CASE WHEN`, payload fields, and decay helpers (`EXP_DECAY`, `GAUSS_DECAY`, `GEO_DISTANCE`, …).",
    example:
      "QUERY FORMULA (score * 0.7 + popularity * 0.3) DEFAULTS (popularity = 0) FROM docs LIMIT 10;",
  },
  RERANK: {
    title: "RERANK",
    category: "Query mode",
    summary:
      "Late-interaction multivector rerank (e.g. ColBERT MaxSim) over prefetch candidates. For pair scorers use `CROSS RERANK`.",
    example: "QUERY RERANK TEXT 'q' MODEL 'colbert' FROM docs USING colbert PREFETCH (c) LIMIT 10;",
  },
  CROSS: {
    title: "CROSS RERANK",
    category: "Query mode",
    summary:
      "Cross-encoder pair scoring `(query, doc_text)` over prefetch candidates. Reads document text from `ON FIELD` (default `text`).",
    example:
      "QUERY CROSS RERANK TEXT 'q' MODEL 'bge-reranker' ON FIELD body FROM docs PREFETCH (c) LIMIT 10;",
  },
  MMR: {
    title: "MMR",
    category: "Query mode",
    summary:
      "Maximal Marginal Relevance — balance relevance vs diversity. `DIVERSITY` in `[0,1]`, `CANDIDATES` pool size.",
    example: "QUERY MMR 'q' DIVERSITY 0.5 CANDIDATES 100 FROM docs USING dense LIMIT 10;",
  },
  POINTS: {
    title: "QUERY POINTS",
    category: "Query mode",
    summary: "Retrieve points by ID (no vector search). No `LIMIT` required.",
    example: "QUERY POINTS (1, 2) FROM docs;",
  },
  ORDER: {
    title: "ORDER BY",
    category: "Query mode",
    summary: "Payload index scan ordered by a field (`ASC` / `DESC`). Good for dashboards.",
    example: "QUERY ORDER BY created_at DESC FROM docs LIMIT 20;",
  },
  SAMPLE: {
    title: "SAMPLE RANDOM",
    category: "Query mode",
    summary: "Random point sampling from a collection.",
    example: "QUERY SAMPLE RANDOM FROM docs LIMIT 10;",
  },
  SCROLL: {
    title: "SCROLL",
    category: "Statement",
    summary: "Cursor-based pagination through points (optionally filtered).",
    example: "SCROLL FROM docs WHERE status = 'active' LIMIT 100;",
  },
  COUNT: {
    title: "COUNT",
    category: "Statement",
    summary: "Count matching points. Use `WITH (exact = true)` for exact counts.",
    example: "COUNT FROM docs WHERE active = true WITH (exact = true);",
  },
  FACET: {
    title: "FACET",
    category: "Statement",
    summary:
      "Compute value counts for a payload field via Qdrant's `/collections/{collection}/facet` endpoint (REST) or `Points.Facet` (gRPC). Supports `WHERE`, `LIMIT`, `EXACT`, and `SHARD`.",
    example: "FACET room_type FROM stays WHERE price < 150 LIMIT 5 EXACT true;",
  },
  UPSERT: {
    title: "UPSERT INTO",
    category: "Statement",
    summary: "Insert or update points. `USING DENSE MODEL '…'` embeds text fields at execute time.",
    example: "UPSERT INTO docs VALUES {id: 1, text: 'hello'} USING DENSE MODEL 'all-MiniLM-L6-v2';",
  },
  DELETE: {
    title: "DELETE",
    category: "Statement",
    summary:
      "Delete points by filter/IDs, or `DELETE PAYLOAD` / `DELETE VECTOR` for partial deletes.",
    example: "DELETE FROM docs WHERE status = 'archived';",
  },
  UPDATE: {
    title: "UPDATE",
    category: "Statement",
    summary: "Update vectors (`UPDATE … VECTOR`) or payload fields on matching points.",
  },
  CLEAR: {
    title: "CLEAR PAYLOAD",
    category: "Statement",
    summary: "Remove all payload keys from matching points (points remain).",
  },
  CREATE: {
    title: "CREATE",
    category: "DDL",
    summary: "DDL: `CREATE COLLECTION`, `CREATE INDEX`, `CREATE SHARD KEY`.",
    example: "CREATE COLLECTION docs (dense VECTOR(384, COSINE));",
  },
  DROP: {
    title: "DROP",
    category: "DDL",
    summary: "DDL: `DROP COLLECTION`, `DROP INDEX`, `DROP SHARD KEY`.",
  },
  ALTER: {
    title: "ALTER COLLECTION",
    category: "DDL",
    summary:
      "Patch collection params. Whole-collection: `WITH HNSW (…)`, `WITH OPTIMIZERS (…)`, `WITH QUANTIZATION (…)`, `WITH PARAMS (…)`, `WITH STRICT_MODE (…)`. Per-vector diffs: `WITH VECTOR [name] (HNSW (…) | QUANTIZATION (…) | VECTOR (…))` and `WITH SPARSE name (SPARSE (…) | INDEX (…))`.",
    example:
      "ALTER COLLECTION docs WITH VECTOR dense (HNSW (m = 32), QUANTIZATION (type = 'scalar'));",
  },
  SHOW: {
    title: "SHOW",
    category: "DDL",
    summary: "`SHOW COLLECTIONS`, `SHOW COLLECTION name`, `SHOW SHARD KEYS`, `SHOW QUOTAS`.",
  },
  VECTOR: {
    title: "VECTOR",
    category: "DDL / input",
    summary:
      "In DDL: declare a dense vector column `VECTOR(dim, DISTANCE)`. In queries: pass a precomputed vector `VECTOR [0.1, 0.2, …]`. Per-vector `WITH VECTOR (…)`: `datatype` = float32 | float16 | uint8 | turbo4 | turbo8 | turbo16 (Turbo datatypes are dense-only); `memory` = cold | cached — dense `memory = 'pinned'` is rejected (Qdrant 1.20.3).",
    example:
      "CREATE COLLECTION docs (dense VECTOR(64, DOT) WITH VECTOR (datatype = 'turbo8', memory = 'cached'));",
  },
  SPARSE: {
    title: "SPARSE",
    category: "DDL / mode",
    summary:
      "Sparse vector column or retrieval leg. Per-vector alter: `WITH SPARSE name (SPARSE (…) | INDEX (…))`. BM25 sparse vectors (`MODEL 'qdrant/bm25'`) are produced by Qdrant (server inference or qdrant-edge), not by QQL. For keyword BM25 over a payload field use a text index with `scoring = 'bm25'` and `USING <field> AS TEXT` instead.",
    example: "ALTER COLLECTION docs WITH SPARSE bm25 (SPARSE (modifier = 'idf'));",
  },
  MULTIVECTOR: {
    title: "MULTIVECTOR",
    category: "DDL",
    summary:
      "Mark a dense column as multi-vector (e.g. ColBERT). Usually `WITH MULTIVECTOR (comparator = 'max_sim')`.",
  },
  DENSE: {
    title: "DENSE",
    category: "Mode",
    summary: "Dense embedding leg — used in hybrid, upsert auto-embed, and named vectors.",
  },
  MODEL: {
    title: "MODEL",
    category: "Clause",
    summary: "Embedding or reranker model name for TEXT/IMAGE/RERANK/UPSERT paths.",
  },
  GROUP: {
    title: "GROUP BY",
    category: "Clause",
    summary:
      "Partition hits by a payload field. `SIZE n` caps per-group results; `LOOKUP FROM` resolves cross-collection metadata.",
    example: "GROUP BY 'author_id' SIZE 5 LOOKUP FROM authors",
  },
  SCORE: {
    title: "SCORE THRESHOLD",
    category: "Clause",
    summary: "Minimum score for results or per-prefetch candidate streams.",
  },
  THRESHOLD: {
    title: "THRESHOLD",
    category: "Clause",
    summary: "Part of `SCORE THRESHOLD <float>`.",
  },
  PARAMS: {
    title: "PARAMS",
    category: "Clause",
    summary:
      "Generic `key = value` bag. Search/request params: `hnsw_ef`, `exact`, `quantization`, `acorn`, `max_selectivity`, `max_sparse_dims` (positive integer, not with `exact = true`, Qdrant 1.21), `timeout`, `consistency`, `rrf_k`, `weights` (RRF + DBSF fusion weights, one per prefetch; `rrf_weights` is an RRF alias), `bm25_k` (>= 0) / `bm25_b` (0..1) for a native `USING <field> AS TEXT` query, `with_prefetch_scores = true | false` (request-level, Qdrant 1.21, `/points/query` / query batch members, not groups), and `on_error` = 'fail_batch' | 'fail_query' on a query `BATCH` header only. In DDL `WITH PARAMS (…)`: `id_tracker_memory` = cold | cached | pinned, `payload_memory`, `replication_factor`, `rescoring_strategy` = 'auto' | 'by_segment' | 'by_shard' (Qdrant 1.21), ….",
    example:
      "PARAMS (hnsw_ef = 128, acorn = true, max_selectivity = 0.4)\nPARAMS (rrf_k = 60, weights = [2, 1])\nPARAMS (with_prefetch_scores = true)\nPARAMS (bm25_k = 1.2, bm25_b = 0.75)\nPARAMS (max_sparse_dims = 64)\nWITH PARAMS (id_tracker_memory = 'cached', rescoring_strategy = 'by_shard')",
  },
  ACORN: {
    title: "ACORN",
    category: "Search param",
    summary:
      "Adaptive filtered HNSW (remote Qdrant). Pair with `max_selectivity` in `(0, 1]`. Not supported on edge.",
  },
  HNSW: {
    title: "HNSW",
    category: "DDL",
    summary:
      "HNSW index config on create/alter (global or per-vector): `m`, `ef_construct`, `memory`, …, and PiPNN build controls (Qdrant 1.20, not on Edge): `indexing_algorithm` = 'auto' | 'hnsw', `indexing_effort` = 'low' | 'medium' | 'high' | 'xhigh'.",
    example:
      "ALTER COLLECTION docs WITH HNSW (indexing_algorithm = 'auto', indexing_effort = 'high');",
  },
  SHARD: {
    title: "SHARD",
    category: "Multi-tenancy",
    summary:
      "Route a request to a shard partition: `SHARD 'key'` (keyword) or `SHARD 101` (numeric — hashes differently). Binds like any placeholder (`SHARD :tenant`). Also used in `CREATE/DROP SHARD KEY` (quoted or numeric keys).",
    example: "QUERY TEXT 'q' FROM tenants SHARD 'acme' USING dense LIMIT 10;",
  },
  WAIT: {
    title: "WAIT",
    category: "Durability",
    summary:
      "Trailing durability clause on mutations and `CREATE INDEX`: `WAIT true` waits for consensus, `WAIT false` returns immediately. A repeated `WAIT` is rejected (`QQL-PARSE-DUPLICATE-CLAUSE`).",
    example: "DELETE FROM docs WHERE status = 'archived' WAIT true;",
  },
  SET: {
    title: "SET QUOTA",
    category: "Statement",
    summary: "Replace the cluster quota config (full PUT). Optional trailing `WAIT true|false`.",
    example: "SET QUOTA (enabled = true, max_resident_memory_percent = 80) WAIT true;",
  },
  QUOTA: {
    title: "QUOTA",
    category: "Statement",
    summary: "Cluster quota config keyword — see `SET QUOTA`.",
    example: "SET QUOTA (enabled = true) WAIT true;",
  },
  QUOTAS: {
    title: "SHOW QUOTAS",
    category: "Statement",
    summary: "Show cluster resource quotas.",
    example: "SHOW QUOTAS;",
  },
  QUANTIZATION: {
    title: "QUANTIZATION",
    category: "DDL",
    summary:
      "Quantization config on create/alter: `WITH QUANTIZATION (type = 'scalar' | 'binary' | 'product' | 'turbo', …)` or per-vector inside `WITH VECTOR name (…)`. TurboQuant `bits` = 1 | 1.5 | 2 | 4 | 8.",
    example: "ALTER COLLECTION docs WITH QUANTIZATION (disabled = true);",
  },
  OPTIMIZERS: {
    title: "OPTIMIZERS",
    category: "DDL",
    summary: "Optimizer config on alter: `WITH OPTIMIZERS (max_segment_size = 500000, …)`.",
    example: "ALTER COLLECTION docs WITH OPTIMIZERS (max_segment_size = 500000);",
  },
  MATCH: {
    title: "MATCH",
    category: "Filter",
    summary:
      "Full-text / keyword match on a payload field. Prefer `MATCH ANY` for multi-value sets.",
  },
  SUBSTRING: {
    title: "MATCH SUBSTRING",
    category: "Filter",
    summary:
      "Keyword contains-match (Qdrant 1.20): `field MATCH SUBSTRING 'text'`. Byte-wise, case-sensitive. Served by a keyword index with `prefix = true`, else a payload scan. Works on Edge.",
    example: "SCROLL FROM products WHERE sku MATCH SUBSTRING 'XL-' LIMIT 10;",
  },
  PREFIX: {
    title: "MATCH PREFIX",
    category: "Filter",
    summary:
      "Keyword prefix match (Qdrant 1.19+): `field MATCH PREFIX 'text'`. Best with a keyword index created `WITH (prefix = true)`.",
    example: "QUERY TEXT 'q' FROM docs WHERE title MATCH PREFIX 'Comp' LIMIT 10;",
  },
  STRICT_MODE: {
    title: "STRICT_MODE",
    category: "DDL",
    summary:
      "Server-enforced limits on create/alter: `enabled`, `max_query_limit`, `max_timeout`, …, and `require_tenant_filter = true | false` (Qdrant 1.20). Not available on Edge.",
    example:
      "CREATE COLLECTION t (v VECTOR(8, COSINE)) WITH STRICT_MODE (enabled = true, require_tenant_filter = true);",
  },
  BATCH: {
    title: "BATCH",
    category: "Statement",
    summary:
      "Run same-collection members as one native batch RPC (all queries or all mutations). Query batches take `PARAMS (timeout, consistency, on_error = 'fail_batch' | 'fail_query')`; `fail_query` isolates a failing member as an `ok = false` result with a typed `QueryBatchError` (Qdrant 1.20.3; not on Edge). Mutation batches take `WAIT`.",
    example:
      "BATCH {\n  QUERY [0.1, 0.2] FROM docs USING dense LIMIT 5;\n  QUERY [0.3, 0.4] FROM docs USING dense LIMIT 5;\n} PARAMS (on_error = 'fail_query');",
  },
  MATCH_ANY: {
    title: "MATCH ANY",
    category: "Filter",
    summary: "True if the field matches any of the given values.",
  },
  NESTED: {
    title: "NESTED",
    category: "Filter",
    summary:
      "Filter inside nested payload objects/arrays: `NESTED('path', condition)`. Index the array with `CREATE INDEX … WITH (nested = '<array_path>')` (Qdrant 1.20).",
    example: "WHERE NESTED('offers', price < 100 AND seller = 'acme')",
  },
  GEO_RADIUS: {
    title: "GEO_RADIUS",
    category: "Filter",
    summary: "Points within `radius` meters of `center: {lat, lon}`.",
  },
  GEO_BBOX: {
    title: "GEO_BBOX",
    category: "Filter",
    summary: "Points inside a bounding box (`top_left` / `bottom_right`).",
  },
  GEO_POLYGON: {
    title: "GEO_POLYGON",
    category: "Filter",
    summary: "Points inside a polygon (with optional interiors / holes).",
  },
  GEO_DISTANCE: {
    title: "GEO_DISTANCE",
    category: "Formula",
    summary: "Distance in meters between two geo points — used in formula scoring/decay.",
  },
  ABS: {
    title: "ABS(x)",
    category: "Formula",
    summary: "Absolute value of a formula expression.",
    example: "QUERY FORMULA ABS(score) DEFAULTS (score = 0.0) FROM docs LIMIT 10;",
  },
  SQRT: {
    title: "SQRT(x)",
    category: "Formula",
    summary: "Square root — common non-linear score dampening.",
    example: "QUERY FORMULA SQRT(score) * 10.0 DEFAULTS (score = 0.0) FROM docs LIMIT 10;",
  },
  LOG: {
    title: "LOG(x)",
    category: "Formula",
    summary: "Base-10 logarithm (wire key `log10`) — logarithmic dampening of heavy-tailed fields.",
    example:
      "QUERY FORMULA LOG(citation_count + 1) DEFAULTS (citation_count = 0) FROM docs LIMIT 10;",
  },
  LN: {
    title: "LN(x)",
    category: "Formula",
    summary: "Natural logarithm.",
    example: "QUERY FORMULA LN(score + 1) DEFAULTS (score = 0.0) FROM docs LIMIT 10;",
  },
  EXP: {
    title: "EXP(x)",
    category: "Formula",
    summary: "Natural exponential `e^x`.",
    example: "QUERY FORMULA EXP(score) DEFAULTS (score = 0.0) FROM docs LIMIT 10;",
  },
  ACOSH: {
    title: "ACOSH(x)",
    category: "Formula",
    summary:
      "Inverse hyperbolic cosine — smooth strictly-positive score shaping. New Qdrant `Expression` variant.",
    example: "QUERY FORMULA ACOSH(score + 1.0) DEFAULTS (score = 0.0) FROM docs LIMIT 10;",
  },
  POW: {
    title: "POW(base, exponent)",
    category: "Formula",
    summary: "Raise a formula expression to a power.",
    example: "QUERY FORMULA POW(ABS(score), 2.0) DEFAULTS (score = 0.0) FROM docs LIMIT 10;",
  },
  MAX: {
    title: "MAX(a, b, …)",
    category: "Formula",
    summary:
      "Largest of n ≥ 1 formula expressions — clamp scores upward. New Qdrant `Expression` variant.",
    example: "QUERY FORMULA MAX(score * 2.0, 1.0) DEFAULTS (score = 0.0) FROM docs LIMIT 10;",
  },
  MIN: {
    title: "MIN(a, b, …)",
    category: "Formula",
    summary:
      "Smallest of n ≥ 1 formula expressions — cap scores / normalize. New Qdrant `Expression` variant.",
    example:
      "QUERY FORMULA MIN(score, bonus, popularity) DEFAULTS (score = 0.0) FROM docs LIMIT 10;",
  },
  EXP_DECAY: {
    title: "EXP_DECAY",
    category: "Formula",
    summary: "Exponential decay for recency or distance boosting in `FORMULA`.",
  },
  GAUSS_DECAY: {
    title: "GAUSS_DECAY",
    category: "Formula",
    summary: "Gaussian decay for smooth distance/time score shaping.",
  },
  LIN_DECAY: {
    title: "LIN_DECAY",
    category: "Formula",
    summary: "Linear decay helper for formula scoring.",
  },
  CASE: {
    title: "CASE WHEN",
    category: "Formula",
    summary: "Conditional expression inside `FORMULA`.",
    example: "CASE WHEN priority = 'high' THEN score * 2.5 ELSE score END",
  },
  DEFAULTS: {
    title: "DEFAULTS",
    category: "Clause",
    summary: "Default values for missing payload fields referenced in a formula.",
  },
  PAYLOAD: {
    title: "PAYLOAD",
    category: "Clause",
    summary:
      "`WITH PAYLOAD true|false|INCLUDE (…) | EXCLUDE (…)` controls returned payload fields.",
  },
  INCLUDE: {
    title: "INCLUDE",
    category: "Clause",
    summary: "Whitelist payload fields in the response.",
  },
  EXCLUDE: {
    title: "EXCLUDE",
    category: "Clause",
    summary: "Blacklist payload fields from the response.",
  },
  POSITIVE: {
    title: "POSITIVE",
    category: "Recommend / Discover",
    summary: "Positive example point IDs for recommend/discover context.",
  },
  NEGATIVE: {
    title: "NEGATIVE",
    category: "Recommend / Discover",
    summary: "Negative example point IDs for recommend/discover context.",
  },
  STRATEGY: {
    title: "STRATEGY",
    category: "Recommend",
    summary: "`average_vector` | `best_score` | `sum_scores`.",
  },
  COSINE: {
    title: "COSINE",
    category: "Distance",
    summary: "Cosine distance metric for dense vectors.",
  },
  DOT: {
    title: "DOT",
    category: "Distance",
    summary: "Dot-product similarity metric.",
  },
  EUCLID: {
    title: "EUCLID",
    category: "Distance",
    summary: "Euclidean (L2) distance metric.",
  },
  MANHATTAN: {
    title: "MANHATTAN",
    category: "Distance",
    summary: "Manhattan (L1) distance metric.",
  },
  INDEX: {
    title: "INDEX",
    category: "DDL",
    summary:
      "Payload index. Types: keyword, integer, float, geo, text, bool, datetime, uuid. Supports `is_tenant = true`, `prefix = true` (keyword prefix/substring), and `nested = '<array_path>'` (Qdrant 1.20 nested array-element index). On `TYPE text`: `tokenizer = 'code'` (or word, whitespace, prefix, multilingual) and `scoring = 'bm25'` enable native BM25 for `USING <field> AS TEXT` queries (Qdrant 1.20+ / Edge 0.9+).",
    example:
      "CREATE INDEX ON COLLECTION docs FOR body TYPE text WITH (tokenizer = 'code', scoring = 'bm25');",
  },
  COLLECTION: {
    title: "COLLECTION",
    category: "DDL",
    summary: "Collection name in DDL / SHOW statements.",
  },
  MULTI: {
    title: "AS MULTI",
    category: "Clause",
    summary:
      "Treat the named vector as multivector (MultiDense) when schema is unavailable offline.",
  },
  AS: {
    title: "AS",
    category: "Clause",
    summary:
      "Role of a `USING` target: `AS DENSE`, `AS SPARSE`, `AS MULTI` / `AS MULTIVECTOR`, or `AS TEXT` — a payload field with a full-text index, run as a native Qdrant text query (BM25 with `scoring = 'bm25'`); only valid on `QUERY TEXT '…'`. Also introduces CTEs: `name AS (QUERY …)`.",
    example: "QUERY TEXT 'q' FROM docs USING body AS TEXT PARAMS (bm25_k = 1.2) LIMIT 10;",
  },
  TIMEOUT: {
    title: "TIMEOUT",
    category: "Param",
    summary: "Server-side request timeout (seconds) via `PARAMS (timeout = N)`.",
  },
  CONSISTENCY: {
    title: "CONSISTENCY",
    category: "Param",
    summary: "Read consistency on clustered Qdrant: `majority`, `quorum`, `all`, or a factor `N`.",
  },
  TRUE: {
    title: "true",
    category: "Literal",
    summary: "Boolean true.",
  },
  FALSE: {
    title: "false",
    category: "Literal",
    summary: "Boolean false.",
  },
  NULL: {
    title: "null",
    category: "Literal",
    summary: "Null literal (e.g. `IS NULL` checks).",
  },
};

export function lookupKeywordDoc(word: string): KeywordDoc | undefined {
  return KEYWORD_DOCS[word.toUpperCase()];
}

export function formatKeywordHover(doc: KeywordDoc): string {
  const parts = [`**${doc.title}** · _${doc.category}_`, "", doc.summary];
  if (doc.example) {
    parts.push("", "```qql", doc.example, "```");
  }
  return parts.join("\n");
}
