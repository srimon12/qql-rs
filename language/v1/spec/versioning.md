# QQL versioning policy

QQL uses `MAJOR.MINOR`. The current language version is `1.9`; the canonical AST
schema identifier is independently fixed as `qql.ast/v1`.

## Compatibility rule

Within one major version, every program valid in an earlier minor release must
remain valid with the same meaning and canonical AST. A minor release may make
previously invalid source valid by adding new syntax; therefore invalidity is
not generally monotonic.

Breaking changes require the next major version.

## Major changes

Any of these requires QQL 2:

- removing or renaming syntax;
- changing clause order or operator precedence;
- changing the meaning of an existing expression, operator, or config key;
- changing how an existing valid fixture normalizes;
- renaming/removing an existing canonical AST tag or field;
- changing tokenization so existing source parses differently;
- changing a stable error code asserted by a v1 invalid fixture;
- making schema inference choose a target where QQL 1 requires ambiguity.

For example, assigning special selection priority to a vector literally named
`dense` would break the v1 named-vector contract.

## Minor changes

QQL 1.x may add:

- a statement or query-expression form;
- a filter or formula function;
- a new optional clause after all existing clauses;
- a recommendation/fusion/distance/index value;
- a config or search parameter;
- a new canonical AST variant for the new syntax;
- a new error code for a previously unspecified case.

An additive change must not alter any existing expected snapshot. It adds new
fixtures and snapshots.

Pure prose corrections that do not change accepted source, semantics, errors,
or canonical AST do not require a version increment.

## Canonical AST stability

`qql.ast/v1` remains stable for all QQL 1.x releases:

- existing tags and fields retain meaning;
- existing optional fields remain present and nullable;
- ordered arrays remain ordered;
- six-decimal float normalization remains unchanged;
- existing fixture snapshots are immutable.

A new language feature may introduce a new enum tag or fields inside that new
tag. A representation change for existing nodes requires `qql.ast/v2` and a
QQL major-version review.

## Deprecation

A v1 feature may be marked deprecated but cannot be removed in v1. Deprecation
must state:

1. the deprecated syntax/behavior;
2. its replacement;
3. the reason;
4. the earliest major release that may remove it.

At least one published minor release must contain the notice before removal.
QQL 1.0 contains no deprecated syntax. `INSERT`, `SELECT`, and `BOOST` are
pre-v1 legacy syntax, not deprecated v1 aliases.

## Change procedure

For changes after the 1.0 baseline:

1. propose the normative grammar and semantic change;
2. classify it as clarification, additive minor, or breaking major;
3. add focused valid/invalid fixtures and define AST impact;
4. regenerate the qql-core parser input;
5. implement any required AST lowering in `qql-core`;
6. regenerate snapshots only when new syntax requires new snapshots;
7. run reference conformance;
8. publish the qql-rs commit/tag.

The written spec is authoritative during this process. Reference code is the
executable verifier, not a second private specification.

## Version history

| Version | Date | Summary |
|---|---|---|
| 1.0 | 2026-07-26 | Unified QUERY/UPSERT grammar, arbitrary named-vector roles, schema-safe inference, 29 valid files, 34 invalid cases, and generated `qql.ast/v1` snapshots |
| 1.1 | 2026-07-28 | Additive minor features: ON FIELD and INTO spec modifiers, multi-spec embedding options, raw strings (r'...', r"..."), triple-quoted multiline strings ('''...''', """..."""), backtick strings (`...`), and \$ string escape sequences |
| 1.2 | 2026-07-29 | Additive minor features: ColBERT multivectors (`AS MULTI` / `AS MULTIVECTOR`), CLIP vision (`QUERY IMAGE`), `CROSS RERANK`, `USING HYBRID`, `acorn` search params, exact point counting (`COUNT WITH (exact = true)`), and specific payload deletion (`DELETE PAYLOAD key1, key2 FROM coll`).
| 1.3 | 2026-07-31 | Additive minor changes: declared `MULTI`, `MULTIVECTOR`, and `IMAGE` in `single_embedding_spec` and `embed_directive` (matching the already-supported `AS MULTI` / `QUERY IMAGE` query forms), fixed the `delete_payload` field rule to use the canonical `field` name, added `sharding_method` values (`auto`, `custom`), generated the `keywords.generated.rs` artifact from `grammar.pest`, added `embedding-multi-image.qql` fixtures, and enforced bi-directional reverse-drift CI checks. |
| 1.4 | 2026-08-05 | Additive minor features aligned with Qdrant 1.19: `SHOW QUOTAS` / `SET QUOTA (…) [WAIT bool]`; `memory` placement (`cold`/`cached`/`pinned`) on HNSW, VECTOR, SPARSE, QUANTIZATION, and indexes plus `payload_memory` in collection `PARAMS`; `WHERE field MATCH PREFIX '…'` and `WHERE SLICE (total, index)`; `PARAMS (idf = 'global' \| {corpus: …})` for per-query sparse IDF corpora; keyword index `prefix = true`; dense `datatype = 'turbo4'` (aliases `t4`, plus `f32`/`f16`/`u8`); conformance corpus 38 valid files (261 statements), 53 invalid cases, 38 AST snapshots. |
| 1.5 | 2026-08-24 | `PARAMS (idf = …)` corpus is a QQL `WHERE` filter (`idf = WHERE tenant_id = 'acme'`), stored as `FilterExpr`. The Qdrant JSON `{corpus: {must: […]}}` form is removed. Isolation remains `WHERE` / `inject_filter`; routing remains `SHARD`; IDF is scoring only. Conformance corpus 39 valid files (265 statements), 56 invalid cases, 39 AST snapshots. |
| 1.6 | 2026-09-04 | Additive minor features aligned with the Qdrant upstream API sync: formula functions `MAX(...)` / `MIN(...)` (n ≥ 1 operands) and `ACOSH(x)`; `CREATE COLLECTION` rejects vector dimensions above 65536 (`QQL-PARSE-VECTOR-SIZE`, new code for a previously unspecified case). Conformance corpus 40 valid files (276 statements), 59 invalid cases, 40 AST snapshots, 40 canonical formats. |
| 1.7 | 2026-09-06 | Placeholders (`param = { ":" ~ identifier \| "?" }`) across scalars, point IDs, query inputs and clauses incl. `SHARD` routing keys (`bind_stmt`, scoped batch maps, nested expansion); trailing `WAIT true\|false` on UPSERT, DELETE, CLEAR/DELETE PAYLOAD, DELETE VECTOR, UPDATE VECTOR/PAYLOAD and CREATE INDEX (after `SHARD`; dup rejected `QQL-PARSE-DUPLICATE-CLAUSE`); typed shard keys end-to-end (`SHARD 101`, `CREATE`/`DROP SHARD KEY 101`, int `shard_keys` keep numeric form); `ALTER COLLECTION` per-vector diffs (`WITH VECTOR [name] (HNSW, QUANTIZATION, VECTOR)`, `WITH SPARSE name (SPARSE \| INDEX)`, strict blocks, `datatype` rejected `QQL-PARSE-VECTOR-DIFF` / `QQL-PLAN-VECTOR-DIFF`, `QQL-UNKNOWN-VECTOR`, edge HNSW-only `QQL-EDGE-UNSUPPORTED-VECTOR-DIFF` / `-SPARSE-DIFF`); canonical-form additions: bare vector literals in query inputs (`QUERY [0.1, 0.2]` — `VECTOR` keyword optional) and full query inputs in `RECOMMEND` example lists (`point_id \| query_input`, bare strings/integers stay point IDs). `UPDATE … SET VECTOR` is a point list: compact `WHERE id =` (RHS may be a named vector map) and batch `VALUES {id, vector}, …` matching REST `PUT /points/vectors` / gRPC `UpdatePointVectors`; AST field is `points` (`QQL-VALIDATION-UPDATE-VECTOR`). First-class `BATCH { … }` blocks with header `WAIT` / `PARAMS` (one RPC per block, homogeneous collection and family); `MIN SHOULD`, `MATCH TOKENS`, `MATCH EXCEPT`, `u64` literals, string range bounds; `SCROLL … ORDER BY` and payload selectors, `ORDER BY … START FROM`, full `LOOKUP` selectors, `lookup_from` shard routing; upsert `UPDATE FILTER` / `UPDATE MODE`, payload `KEY` and `OVERWRITE`; inference `OPTIONS` and `OBJECT` inputs, per-point inference vectors; text-index stopwords/languages, collection `WAL` / `STRICT_MODE` / `METADATA` / read-fan-out / placement blocks; canonical `DATETIME(…)` / `DATETIME_KEY(…)` casing. Corpus 41 files (300 statements), 73 invalid, 41 snapshots, 41 formats. |
| 1.8 | 2026-10-14 | Additive point-level `WITH PAYLOAD { … }` suffix on `UPSERT … VALUES` so payload keys `id` / `vector` no longer collide with the point envelope. The formatter emits the suffix only when needed; flat point sugar is unchanged. Duplicate keys between the flat object and the suffix fail `QQL-PARSE-DUPLICATE-KEY`. Whole-point binding reserves exact-case `$payload` for those entries. Corpus 41 files (301 statements), 73 invalid, 41 snapshots, 41 formats. |
| 1.9 | 2026-12-12 | Additive minor features aligned with Qdrant 1.20.3 native text search: `USING <field> AS TEXT` targets a payload full-text index (native `TextQuery`, top level and inside `PREFETCH`), `PARAMS (bm25_k = …, bm25_b = …)` per-query BM25 overrides (`k >= 0`, `b` in [0, 1], `QQL-VALIDATION-SEARCH-PARAM`), and `CREATE INDEX … TYPE text WITH (scoring = 'bm25', tokenizer = 'code')`. Client-side BM25 was removed from the reference implementation (sparse `qdrant/bm25` is server-side inference or Qdrant Edge `EdgeBm25`). Also in 1.9 (Qdrant 1.20.0–1.20.3 surface, no version bump): `PARAMS (…)` generalized to a `key = value` bag (keys validated by the lowerer; `idf = WHERE …` keeps dedicated syntax); `WHERE field MATCH SUBSTRING '…'`; unified `PARAMS (weights = […])` for `FUSION RRF` and weighted `FUSION DBSF` (`rrf_weights` alias; canonical AST field `weights`); HNSW `indexing_algorithm` / `indexing_effort`; dense `datatype = 'turbo8' \| 'turbo16'`; TurboQuant `bits = 8`; `PARAMS (id_tracker_memory = …)`; dense `VECTOR (memory = 'pinned')` rejected; `STRICT_MODE (require_tenant_filter = …)`; `CREATE INDEX … WITH (nested = '…')` (wired on Qdrant Edge 0.9.0); `BATCH { … } PARAMS (on_error = 'fail_batch' \| 'fail_query')` on query batches only (`QQL-VALIDATION-BATCH-ON-ERROR` elsewhere; REST `QueryRequestBatch.on_error`, gRPC `QueryBatchPoints.on_error`), with per-member failures surfaced as a typed `batch_error` (`QueryBatchError { code, message, point_id? }`, `ok = false`) from REST `QueryResponse.error` / gRPC `BatchResult.error`; Qdrant Edge rejects `fail_query` (`QQL-EDGE-UNSUPPORTED-BATCH-ON-ERROR`). Qdrant 1.21 additions (no version bump; no new keywords; corpus unchanged): `PARAMS (with_prefetch_scores = true \| false)` request-level prefetch score trees (top-level REST `with_prefetch_scores` / gRPC `QueryPoints.with_prefetch_scores`; hits carry recursive per-prefetch results), `PARAMS (max_sparse_dims = N)` search ceiling (positive integer, mutually exclusive with `exact = true`), collection `WITH PARAMS (rescoring_strategy = 'auto' \| 'by_segment' \| 'by_shard')`, non-finite vector guards on `UPSERT` / `UPDATE . SET VECTOR`, `geo_distance` origin coordinate bounds, `SCROLL LIMIT 0` and sparse Turbo datatype plan guards, and snapshot `wait` proto sync. Conformance corpus unchanged: 43 valid files (317 statements), 87 invalid cases, 43 AST snapshots, 43 canonical formats. |

`qql-rs` is the supported reference implementation. An implementation version
number does not imply QQL conformance; conformance is claimed only against a
specific qql-rs language tag/commit and its unchanged fixtures.
