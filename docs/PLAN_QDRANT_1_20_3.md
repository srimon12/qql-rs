# QQL × Qdrant `v1.20.3` Replan & `qdrant-edge 0.9.0` Audit

> **TEMPORARY PLANNING DOCUMENT (`dev` branch only)**
> This file captures our consolidated `v1.20.0` → `v1.20.3` architecture, grammar rethink, and `qdrant-edge 0.9.0` audit while we iterate on `dev`. **Delete this file before merging `dev` into `main`.**

---

## 1. Context & Why We Replanned

Work on Qdrant `v1.20.0` paused in Nov 2026 with two unmerged PRs:
- **PR #239** (`feat/qdrant-1.20-api-sync`): vendored Qdrant `v1.20.0` OpenAPI + protos (no grammar changes).
- **PR #240** (`feat/qdrant-1.20-bm25-code`): SDK/convert groundwork and design note built around a proposed `QUERY BM25` keyword.

We held both PRs for three reasons:
1. **Grammar friction with `QUERY BM25`:** Introducing a new `QUERY BM25` SQL token felt redundant alongside `QUERY TEXT` and awkward next to client-side sparse BM25.
2. **Three micro-releases shipped (`v1.20.1`, `v1.20.2`, `v1.20.3`):** Rather than shipping a partial `v1.20.0` release, we are targeting **`v1.20.3`** end-to-end.
3. **`qdrant-edge 0.9.0` changes the client-vs-server BM25 story:** Upstream `qdrant/qdrant` `v1.20.3` (`lib/edge`) now ships native `TextQuery` with `TextQueryScoring::Bm25` **on Edge as well as on server**, plus `EdgeBm25` for sparse parity.

Baseline state on `dev` / `main` (as of Dec 12, 2026):
- Rust toolchain & workspace MSRV upgraded to **`1.100.1`** (#249).
- Dependabot + CodeQL cleanup merged to `dev` and synced to `main` (#250).
- `qdrant-edge` intentionally held at **`0.8.0`** until the audit in Section 5 is complete.

---

## 2. Upstream Qdrant `v1.20.0` → `v1.20.3` Surface

### 2.1 Carried over from the `v1.20.0` plan
These were scoped during `v1.20.0` (and stubbed fail-closed in #240's `qql-convert/src/decode/pending.rs`):
- **API sync:** `python3 scripts/sync_qdrant_api.py --update --ref v1.20.3` (OpenAPI + public protos + manifest).
- **Native full-text BM25 (`TextQuery` + `TextIndexParams.scoring`):**
  - Payload text index config: `scoring: { "type": "bm25" }`.
  - Query payload: REST `query: { "text": "..." }` or `{ "text": { "query": "...", "scoring": { "bm25": { "k": 1.2, "b": 0.75 } } } }`; gRPC `TextQuery { query, oneof scoring { Bm25Params bm25 } }`; targeted by `using: "<payload_field>"`.
- **`code` tokenizer:** `TokenizerType::Code` on `TextIndexParams` (`tokenizer = 'code'`).
- **Substring matching:** `match.substring` filter condition.
- **Nested payload support:** `nested` index/filter shapes introduced in 1.20.
- **Vector storage datatypes:** `turbo8` and `turbo16` (`VectorStorageDatatype::{Turbo8, Turbo16}`).
- **Binary quantization:** `bits8` quantization option.
- **Memory placement:** `Memory` enum (`memory` field superseding deprecated `on_disk` on HNSW/vector/sparse configs).
- **`id_tracker` & storage config updates** from `v1.20.0` schema.

### 2.2 New API & engine additions in `v1.20.1`, `v1.20.2`, `v1.20.3`
Inspected directly from `qdrant/qdrant` `v1.20.0..v1.20.3`:
- **Weighted DBSF fusion (`lib/api/src/rest/schema.rs`, `points.proto`):** `Dbsf { weights: Option<Vec<f32>> }` — mirrors weighted RRF (`FUSION DBSF ...` with per-prefetch weights).
- **Batch query partial error handling (`QueryRequestBatch` / `QueryResponse`):**
  - `on_error: Option<BatchErrorMode>` (`fail_batch` default | `fail_query`).
  - Per-query `error: Option<QueryBatchError>` (`code: QueryBatchErrorCode`, `message`, optional point id).
- **Graph indexing controls (`HnswConfigDiff` in `collections.proto` / OpenAPI):**
  - `indexing_algorithm`: `Auto` (PiPNN for large segments, HNSW otherwise) | `Hnsw`.
  - `indexing_effort`: `Low` (64) | `Medium` (100) | `High` (200) | `XHigh` (400).
- **Strict mode tenant enforcement (`StrictModeConfig`):**
  - `require_tenant_filter: Option<bool>` (requires top-level `must` match on an `is_tenant: true` key).
- **Notable upstream runtime/perf/security wins (no QQL grammar needed, worth noting in release docs):**
  - 1.7×–4.9× faster sparse search and faster BM25 scans (`v1.20.3`).
  - 2× faster Turbo8/Turbo16 quantization (`v1.20.1`).
  - Faster cold on-disk filtered reads and full-text filters (`v1.20.1`, `v1.20.3`).
  - Security fixes: payload nesting limit (100), unauthenticated gRPC health check size cap, snapshot sparse/PQ validation, JWT snapshot telemetry scoping.

---

## 3. Rethinking BM25 & `QUERY TEXT` Grammar (Dropping `QUERY BM25`)

### 3.1 What Qdrant actually does
In `qdrant/qdrant` (`lib/api/src/rest/schema.rs`, `lib/collection/src/operations/universal_query/collection_query.rs`, `lib/shard/src/query/text.rs`, `lib/edge/src/types/text_query.rs`):
- Qdrant does **not** have a `bm25` query variant. It has **`Query::Text(TextQuery)`**.
- The payload field's text index declares the scorer (`scoring: { "type": "bm25" }`), and the query selects that field via `using: "<field>"` and optionally overrides `k` (default `1.2`) and `b` (default `0.75`).
- `qdrant-edge 0.9.0` exposes the **exact same** `TextQuery` + `TextQueryScoring::Bm25(Bm25Params)` + `TextQueryBuilder` over local edge shards.

### 3.2 Candidate QQL grammar options (for Srimon's review before coding)

| Option | Query Syntax | Pros | Trade-offs |
|---|---|---|---|
| **A. Unified `QUERY TEXT` (recommended)** | `QUERY TEXT 'time travel' FROM books USING title [PARAMS (k = 1.2, b = 0.75)]` | **Zero new `QUERY` keyword.** Mirrors Qdrant's `TextQuery` 1:1. Clean split: `MODEL '...'` → embed (dense/sparse); no `MODEL` (or `USING <field>` with text index / `k`/`b` params) → native `TextQuery`. | Need crisp disambiguation for stateless/offline planning (`qql-plan` / `qql-convert`) when a user writes `QUERY TEXT 'q' FROM c USING dense` without `MODEL` (today that emits `PlanQueryInput::Document` / expects a default embedder). |
| **B. `QUERY TEXT` + explicit `SCORING` / `AS TEXT` modifier** | `QUERY TEXT 'time travel' FROM books USING title [AS TEXT \| SCORING BM25 (k = 1.2, b = 0.75)]` | Still no `QUERY BM25` keyword. 100% unambiguous in offline `qql-plan`, `qql-convert` round-trips, and hybrid `PREFETCH` even without live collection schema. | Slightly more verbose if always required; best combined with Option A where `USING title` works with schema/runtime and `SCORING BM25 (...)` or `ON FIELD` disambiguates offline. |
| **C. Keep `QUERY BM25` (status quo in #240)** | `QUERY BM25 'time travel' FROM books USING title [PARAMS (k = 1.2, b = 0.75)]` | Zero ambiguity in parser/planner. | Introduces a scorer-specific SQL token that doesn't match Qdrant's `TextQuery` abstraction (and breaks if Qdrant adds another text scorer later). |

### 3.3 Exact disambiguation rules to lock before implementation
1. **Server vs. Edge vs. Legacy Sparse BM25:**
   - **Qdrant `>= 1.20` (Docker/Cloud) AND `qdrant-edge >= 0.9.0`:** Use native `TextQuery` over a `TYPE text WITH (scoring = 'bm25', ...)` payload index. No client-side BM25 inference needed.
   - **Pre-1.20 Qdrant servers & existing `qdrant/bm25` sparse-vector collections:** Keep `qql-embed` client-side sparse BM25 (and optionally `EdgeBm25` where relevant) purely for backward compatibility — never double-score (`idf` stays sparse-only, rejected on native `TextQuery`).
2. **Offline / stateless planning (`qql-plan` & `qql-convert`):**
   - Decide whether `QUERY TEXT 'q' FROM c USING title` without `MODEL` defaults to native `TextQuery` (breaking change if anyone relied on omitting `MODEL` with a default runtime embedder) OR requires an explicit hint like `SCORING BM25` / `ON FIELD title` when no live schema is attached.
   - Lock how `CREATE INDEX` specifies BM25 + `code` tokenizer:
     `CREATE INDEX ON COLLECTION c FOR title TYPE text WITH (scoring = 'bm25', tokenizer = 'code', lowercase = true)` (already clean and matches Qdrant's `TextIndexParams`).
3. **Hybrid search (`PREFETCH` + `FUSION RRF` / weighted `FUSION DBSF`):**
   - Ensure native `QUERY TEXT` works cleanly inside `PREFETCH (...)` alongside dense `QUERY TEXT ... MODEL '...' USING dense` and combines with weighted `FUSION DBSF` (new in 1.20.x) or `FUSION RRF`.

---

## 4. `qdrant-edge 0.9.0` Careful Audit Plan (Before Raising Any PR)

Per Srimon's instruction, **`qdrant-edge` stays at `0.8.0` until this audit is completed and reviewed**.

### 4.1 Known breaking API changes from `0.8.0` → `0.9.0` (17 compile errors observed on PR #235)
- `crates/qql-edge/src/backend/config_builder/vectors.rs`:
  - `EdgeVectorParams` and `EdgeSparseVectorParams` added required `memory` field (`Memory` enum).
- `crates/qql-edge/src/backend/conversions.rs`:
  - `ScoredPoint` added required `location` field.
- `crates/qql-edge/src/backend/error_map.rs`:
  - New `OperationError::MalformedPayloadBlob { .. }` variant.
- `crates/qql-edge/src/backend/ops.rs`:
  - New `VectorStorageDatatype::Turbo8` and `VectorStorageDatatype::Turbo16` variants.

### 4.2 New capabilities unlocked by `0.9.0`
- Native `TextQuery` + `TextQueryScoring::Bm25(Bm25Params)` + `TextQueryBuilder` (`lib/edge/src/types/text_query.rs`).
- `EdgeBm25` (`lib/edge/src/bm25_embed.rs`) matching server `qdrant/bm25` sparse vectors bit-for-bit.
- `Memory` placement configuration and `Turbo8` / `Turbo16` vector storage datatypes.
- `serverless` shard variants (`ReadOnlyEdgeShard`, `UpdateOnlyEdgeShard`, `DeleteOnlyEdgeShard`) — evaluate whether QQL needs any exposure or leaves them internal.

### 4.3 Audit checklist before opening a `qdrant-edge 0.9.0` PR
- [ ] **On-disk compatibility:** Verify whether existing `qdrant-edge 0.8.0` local shard directories/WALs open cleanly under `0.9.0`, or if a migration note is required.
- [ ] **Transitive dependency & security check:** Confirm whether `0.9.0` drops `permutation_iterator 0.1.2` / `rand 0.7.3` (upstream `qdrant/qdrant` `v1.20.3` has no `permutation_iterator` in `Cargo.lock` — if `0.9.0` drops it, Dependabot alert #3 clears completely!).
- [ ] **Licenses & advisories:** Run `cargo deny check` and `cargo audit` on the `0.9.0` lockfile (check `bincode`, `serde_cbor`, `zbus` unmaintained entries in `deny.toml`).
- [ ] **MSRV & bindings:** Verify compilation on Rust `1.100.1` across `qql-edge`, `pyqql-edge`, `nqql-edge`, and `qql-cli --features full`, plus full `qql-edge` integration tests.
- [ ] **Memory/default semantics:** Confirm what `Memory` default maps to our existing `on_disk` behavior so no silent storage regression happens.

---

## 5. Phased Execution Roadmap (Once Srimon Approves Decisions)

1. **Phase 1 — Lock decisions with Srimon:**
   - Pick final `QUERY TEXT` disambiguation rule (Option A vs. Option B above).
   - Review `qdrant-edge 0.9.0` audit findings (Section 4.3).
2. **Phase 2 — Foundation PRs onto `dev`:**
   - **PR A (`qdrant-edge 0.9.0`):** Land audited `0.9.0` upgrade cleanly (replacing closed/superseded #235).
   - **PR B (API sync to `v1.20.3`):** Re-sync #239 from `v1.20.0` → `v1.20.3` (`openapi.json`, protos, manifest, compile fixes, pin wording to `v1.20.3`).
3. **Phase 3 — Core Rust + Conformance (`v1.20.3` grammar & planner):**
   - Implement approved `QUERY TEXT` native BM25 path on both remote `v1.20.3` (REST + gRPC) and `qdrant-edge 0.9.0`.
   - Implement `v1.20.0`–`v1.20.3` DDL/query/filter features (`tokenizer = 'code'`, `scoring = 'bm25'`, `SUBSTRING`, `nested`, `turbo8`/`turbo16`, `bits8`, `memory`, weighted `FUSION DBSF`, batch `on_error`, `indexing_algorithm`/`indexing_effort`, `require_tenant_filter`).
   - Update `qql-grammar-gen` and `qql-conformance`.
4. **Phase 4 — SDKs, `qql-convert`, Docs & VS Code:**
   - Replace #240's `QUERY BM25` / `pending(...)` stubs with real round-trip mappings in `qql-convert`.
   - Update `pyqql`, `pyqql-edge`, `nqql`, `nqql-edge`, `qql-wasm`, examples, website docs, and VS Code extension syntax/snippets.
5. **Phase 5 — Pre-`main` cleanup:**
   - Remove this temporary `docs/PLAN_QDRANT_1_20_3.md` file before merging `dev` → `main`.
