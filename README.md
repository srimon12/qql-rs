<div align="center">

  <img src="https://raw.githubusercontent.com/srimon12/qql-rs/main/docs/assets/qql-banner.png" alt="QQL banner: the QQL wordmark, the words Query Language for Qdrant, a sample search.qql query, and the host list Rust, Python, Node, WASM, and Edge" width="600" />

  # QQL: SQL for Qdrant and vector search

  [![CI](https://github.com/srimon12/qql-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/srimon12/qql-rs/actions/workflows/ci.yml)
  [![Release](https://img.shields.io/github/v/release/srimon12/qql-rs?color=blue)](https://github.com/srimon12/qql-rs/releases)
  [![Crates.io](https://img.shields.io/crates/v/qql.svg)](https://crates.io/crates/qql)
  [![PyPI](https://img.shields.io/pypi/v/pyqql.svg)](https://pypi.org/project/pyqql/)
  [![npm](https://img.shields.io/npm/v/@veristamp/nqql.svg)](https://www.npmjs.com/package/@veristamp/nqql)
  [![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

  [Documentation](https://qql.veristamp.in/docs/) • [Install](#install) • [CLI workflows](#cli-workflows) • [Language and SDKs](#language-and-sdks) • [Playground](https://qql.veristamp.in/playground/) • [VS Code extension](https://marketplace.visualstudio.com/items?itemName=srimon12.qql-lang) • [qql-skill](skills/qql-skill/SKILL.md)

  <sub>Release 0.6.0 · QQL 1.9 · Qdrant v1.21.0 · qdrant-edge 0.10.0</sub>

</div>

QQL is a typed query language for [Qdrant](https://qdrant.tech): one SQL-like grammar for vector and hybrid search, reranking, filtering, mutations, collections, and multitenancy. Every statement compiles to one typed plan that runs unchanged over REST, gRPC, or an in-process `qdrant-edge` database, from the `qql` CLI and the official Rust, Python, Node.js, and WebAssembly SDKs. Embeddings, parameter binding, fail-closed validation, and AST tenant-filter injection live in the pipeline, so application code sends queries instead of hand-built JSON or ad-hoc embedding glue.

## Install

```bash
# Linux / macOS — Standard edition (REST, gRPC, record, convert, migrate, dump/restore)
curl -fsSL https://qql.veristamp.in/install.sh | bash
# Linux / macOS — Full edition (+ local FastEmbed ONNX + in-process qdrant-edge)
curl -fsSL https://qql.veristamp.in/install.sh | bash -s -- --full

# Windows PowerShell — Standard / Full
irm https://qql.veristamp.in/install.ps1 | iex
& ([scriptblock]::Create((irm https://qql.veristamp.in/install.ps1))) -Full

# From crates.io
cargo install qql-cli --locked
cargo install qql-cli --locked --features full
```

| Component | Install | What you get |
|---|---|---|
| Rust | `cargo add qql qql-core` | Async executor for REST/gRPC, embedders, typed reports, plus parser, AST, validation, and `inject_filter` ([runtime](crates/qql-runtime/README.md) · [core](crates/qql-core/README.md) · [plan](crates/qql-plan/README.md)) |
| Python | `pip install pyqql` | PyO3 client + parser, parameters, `inject_filter`, PEP 249 cursor, async execute, `fmt`, `explain_analyze` ([README](crates/pyqql/README.md)) |
| Node.js | `npm install @veristamp/nqql` | N-API client + parser, TypeScript types, `formatQuery`, `scrollCursor` / `scrollStream`, `injectFilter`, BigInt-safe IDs ([README](crates/nqql/README.md)) |
| WebAssembly | `npm install qql-wasm` | Browser/JS parser, planner, REST `Client`, `analyze`, `formatQuery`, HTTP/JS embedders, structured errors ([README](crates/qql-wasm/README.md)) |
| Edge | `cargo add qql-edge` · `pip install pyqql-edge` · `npm install @veristamp/nqql-edge` | In-process `qdrant-edge` 0.10 executor with optional FastEmbed, no Qdrant server required ([Rust](crates/qql-edge/README.md) · [Python](crates/pyqql-edge/README.md) · [Node.js](crates/nqql-edge/README.md)) |
| CLI | see above (`qql-cli`) | `qql` binary for run, lint, fmt, explain, check, doctor, convert, record, dump, restore, migrate, edge, config, repl, and version ([README](crates/qql-cli/README.md)) |
| VS Code extension | `code --install-extension srimon12.qql-lang` | Extension 0.6.0: syntax highlighting, live WASM diagnostics, hover plans, CodeLens (Explain/REST/curl), formatting, run, add tenant filter, validate workspace, params profiles; VS Code 1.138+ ([Marketplace](https://marketplace.visualstudio.com/items?itemName=srimon12.qql-lang) · [README](editors/vscode/README.md)) |

## Quick example

With Qdrant running on `localhost:6333` (`docker run --rm -p 6333:6333 -p 6334:6334 qdrant/qdrant:v1.21.0`):

```sql
QUERY [0.12, 0.45, 0.78, 0.03]
FROM articles
USING dense
WHERE category = 'tech' AND year >= 2024
LIMIT 5;
```

```bash
qql run "QUERY [0.12, 0.45, 0.78, 0.03] FROM articles USING dense WHERE category = 'tech' LIMIT 5"
```

```python
import pyqql

report = pyqql.Client("http://localhost:6333").execute(
    "QUERY [0.12, 0.45, 0.78, 0.03] FROM articles USING dense LIMIT 5"
)
for hit in report.hits():
    print(hit.id, hit.score, hit.get("title"))
```

## CLI workflows

| Command | What it does |
|---|---|
| `qql run <query\|file.qql>` | Execute an inline statement or `.qql` script; `-p/--param`, `--params-file`, `--json`, `--stop-on-error`, `--quiet`; scripts exit non-zero if any statement fails |
| `qql lint [path] [--fix\|--write]` | Offline parse + plan lint for a file, directory, stdin, or inline statement; codeframes, idiom rules, safe autofix, `-p/--param`, `--params-file`, `-- qql-params: {...}` header, `--json` |
| `qql fmt [file\|-] [--check\|--write]` | Canonical formatter from file or stdin; `--check` fails when changes are needed; `--write` rewrites a file atomically |
| `qql explain <query\|file\|->` | Print the hierarchical plan tree offline without touching the network; `-p/--param`, `--params-file`, `--json` |
| `qql check <query\|file\|->` | Five-stage live triage: format, offline plan, embedder probe, vector topology, backend/auth; `--edge` adds `edge-indexing`; `-p/--param`, `--params-file`, `--json` |
| `qql doctor` | Cluster health/auth, embedder probe, per-collection dimension mismatch scan, edge model slots and indexing lag hints (`--edge`); `--json`; `qql doctor <query>` is a hidden alias for `qql check` |
| `qql convert [file]` | Wrapped REST JSON, bare bodies (`--collection`), JSONL captures, `METHOD /path` snippets, and curl commands → canonical QQL; `--var`, atomic `--out`, `--check`; legacy routes accepted as input only |
| `qql record` | Transparent REST proxy capturing live requests to JSONL and optional per-request QQL; defaults `--listen 127.0.0.1:6335`, `--target http://127.0.0.1:6333`, `--out capture.jsonl`; `--qql-out`; non-2xx responses forwarded but not recorded |
| `qql dump <coll> <out.qql\|->` | Typed schema DDL + points as a replayable script; atomic file output or `-` stdout; `--where`, `--shard-key`, `--batch-size`, `--bulk-threshold-kb`, `--json` |
| `qql restore <file\|->` | Stream a dump back in; stops on first DDL failure, retries transient upserts, checkpoints progress; `--to`, `--recreate`, `--resume`, `--checkpoint`, `--workers`, `--max-rps`, `--json` |
| `qql migrate <coll> --to <name>` | Logical schema + point copy across clusters, versions, shards, or quantization; `--target-url`, `--dry-run`, `--resume`/`--restart`, `--quantize`, `--shard-key-field`, `--where`, `--cutover`, `--drop-source-after-cutover`, `--source-edge`/`--target-edge`, `--workers`, `--max-rps`, `--json` |
| `qql --edge ...` · `qql edge optimize\|bootstrap` | Route `run`, `repl`, `dump`, `restore`, `doctor`, and `check` to local `qdrant-edge`; `migrate` uses edge as source (`--target-url` publishes to remote, `--target-edge` targets local edge); `edge optimize <coll>` merges segments/builds indexes; `edge bootstrap <coll> --from <url>` seeds from a remote shard snapshot (`--shard-id` for multi-shard, `--force`) |
| `qql setup` · `qql config show\|get\|set\|path\|edge` | Onboarding wizard (`--embed-url`, `--embed-model`, `--embed-dim`, `-y/--yes`) and persistent settings (`~/.qql/config.json`; edge: `edge.json`); `config edge` patches data dir, on-disk/in-memory payloads, WAL segment, fastembed/HTTP embedder, dense/sparse/multi/image/reranker models, cache, and HTTP embedding endpoints |
| `qql repl` (alias `connect`) | Multiline REPL with persisted history and built-ins `help`, `fmt`/`\f`, `doctor`/`\d`, `explain`, `run`/`\e`, `param`/`\p` (including `load`/`clear`), `dump`, `exit`; bare `qql` opens it |
| `qql version` | Print version, edition (`standard`/`full`/`custom`), and enabled features (`rest`, `grpc`, `fastembed`, `edge`) |

```bash
# Author, lint, and explain offline
qql lint queries/ --fix
qql fmt queries/search.qql --check
qql explain queries/search.qql

# Capture live REST traffic as JSONL and converted QQL
qql record --out capture.jsonl --qql-out capture.qql

# Convert a wrapped request, a bare body, or a curl command
qql convert search.json
qql convert --collection docs body.json
qql convert curl.txt --var TENANT=acme

# Backup, restore, and migrate
qql dump docs docs-backup.qql
qql restore docs-backup.qql --to docs_restored --workers 4
qql migrate docs --to docs_v2 --target-url grpc://new-host:6334 --dry-run
qql migrate docs --to docs_v2 --target-url grpc://new-host:6334 --cutover docs_live
```

Global flags: `--url`, `--api-key`, `--edge`; precedence is CLI flags > `QDRANT_URL`/`QDRANT_API_KEY` (embedders also read `EMBED_*`, `MULTI_EMBED_*`, `IMAGE_EMBED_*`, `RERANK_*`) > `~/.qql/config.json` > `http://localhost:6333`. URLs containing `:6334` select gRPC when the `grpc` feature is enabled. `qql config edge` / `QQL_EDGE_*` configures the local backend. Standard edition includes `record`, `convert`, `dump/restore`, and `migrate`; edge commands and local FastEmbed models need the Full build (or `--features edge` / `fastembed`). Edge → remote publishing uses `qql --edge migrate <coll> --target-url <url>`; edge → edge migration is refused — seed each device with `qql edge bootstrap`. Commands that support `--json` emit one machine-readable document on stdout; exit codes are `0` success, `1` runtime/validation, `2` usage.

## Language and SDKs

One grammar covers the full Qdrant surface; the same AST and typed plan feed every host.

| Area | Highlights |
|---|---|
| **Retrieval** | `QUERY` by text, vector, image, object, `POINT`, or `POINTS`; dense, sparse, multivector, image, and hybrid search; `RECOMMEND`, `CONTEXT`, `DISCOVER`, `RELEVANCE FEEDBACK`, `RERANK`, `CROSS RERANK`, `MMR`, `FORMULA`, `ORDER BY`/`START FROM`, `SAMPLE RANDOM`, `GROUP BY` (+ `LOOKUP FROM`), `SCORE THRESHOLD`; CTE `PREFETCH` pipelines; `FUSION RRF`/`DBSF` with per-stage `weights`; native BM25 `AS TEXT`; `SCROLL`, `COUNT`, `FACET`; query and mutation `BATCH`. |
| **Filters** | Comparisons, `BETWEEN`, `IN`, `AND`/`OR`/`NOT`, `MIN SHOULD`, `IS NULL`/`IS EMPTY` (and negations), `NESTED`, `VALUES_COUNT`, `HAS_VECTOR`, `SLICE`; text/keyword `MATCH`, `MATCH ANY`, `MATCH PHRASE`, `MATCH TOKENS`, `MATCH PREFIX`, `MATCH SUBSTRING`, `MATCH EXCEPT`; geo `GEO_RADIUS`, `GEO_BBOX`, `GEO_POLYGON`. |
| **Mutations** | `UPSERT` payloads + explicit vectors or embedding directives (`USING ... MODEL` / `EMBED ... INTO ... USING`, `ON FIELD`, `OPTIONS`, `OBJECT`), conditional `UPDATE FILTER`/`UPDATE MODE`, point-level `WITH PAYLOAD`; `UPDATE` vectors by ID or `VALUES`; payload by ID/filter, merge/`KEY`, or `OVERWRITE` inside `BATCH`; `DELETE`, `CLEAR PAYLOAD`, `DELETE PAYLOAD`, `DELETE VECTOR`; `WAIT`; payload/vector projections (`WITH PAYLOAD`, `WITH VECTOR`). |
| **Schema and tuning** | `CREATE`/`ALTER`/`DROP`/`SHOW` collections; dense/sparse/multivector specs (`COSINE`/`DOT`/`EUCLID`); memory tiers, HNSW, PiPNN (`indexing_algorithm`, `indexing_effort`), quantization (scalar/binary/product/turbo incl. 8-bit) and datatypes (`float32`/`float16`/`uint8`/`turbo4`/`turbo8`/`turbo16`); `WAL`, `METADATA`, `OPTIMIZERS`, `STRICT_MODE`; payload indexes (keyword/integer/float/geo/text/bool/datetime/uuid; prefix, tenant, nested, tokenizer/scoring/stopwords/stemmer); shard keys; REST quotas (`SHOW QUOTAS`, `SET QUOTA`). |
| **Embeddings** | Schema-resolved or explicit vector/text targets (`AS DENSE`/`AS SPARSE`/`AS MULTI`/`AS TEXT`), dense/sparse/multi/image models, `OPTIONS`/`OBJECT` inference inputs, per-point `vector: {text\|image\|object, model, options}`; sparse `qdrant/bm25` delegated to Qdrant server inference (or `EdgeBm25`); native text BM25 via `scoring = 'bm25'` + `USING <field> AS TEXT`; client-side `CROSS RERANK` pair scoring. |
| **Tenancy, params, scripts** | `SHARD 'key'`/`SHARD 101` routing, custom shard keys, tenant indexes (`is_tenant = true`), `STRICT_MODE` (`enabled = true, require_tenant_filter = true`); fail-closed `inject_filter` AST rewrite (queries + CTEs/prefetches, selectors, upsert stamping; rejects unsupported statements/operators); `:name`/`?` placeholders, nested binding, packed vectors, whole-point `:rows`, reusable prepared statements; `;`-separated scripts with `--` comments (max 256 statements), strict clause order, typed error codes, server telemetry. |

Search behavior rides validated `PARAMS (...)` (`hnsw_ef`, `exact`, `acorn`, `max_selectivity`, `indexed_only`, `quantization`, sparse `idf`, `bm25_k`/`bm25_b`, fusion `weights`/`rrf_k`, `with_prefetch_scores`, `max_sparse_dims`, `timeout`, `consistency`, batch `on_error`) and DDL `WITH` blocks (`HNSW`, `VECTOR`, `SPARSE`, `QUANTIZATION`, `PARAMS`, `STRICT_MODE`, `WAL`, `METADATA`, `OPTIMIZERS`). Queries return payloads by default; `WITH PAYLOAD false`, `INCLUDE`/`EXCLUDE`, and `WITH VECTOR` trim results.

**SDK host APIs.** Every SDK shares parsing/tokenization/AST JSON, strict validation (`is_valid`/`isValid`; parser + planner in Rust), offline `compile`/`explain`, parameter binding and reusable prepared statements, `inject_filter`, typed reports with accessors (`hits`, `points`, `ids`, `count`, `facet`, `groups`, `collections`, `collection`, `shard_keys`, `quotas`), hits shortcuts, hit `prefetch` trees (`SearchHit.prefetch` in Rust; `ScoredPoint.prefetch` in Python, Node.js, and WASM), `batch_error`, bulk `upsert_many`/`upsertMany` over `:rows`, and typed errors with stable codes. Remote Rust/Python/Node clients support REST and gRPC; WASM is REST/fetch only; all remote clients support HTTP embedders and route affinity. Host extras: Python `fmt`, async twins, `Client.explain_analyze`, lazy `scroll_cursor`, and a PEP 249 `connect()` cursor; Node `formatQuery`, `Client.explainAnalyze`, `scrollCursor`/`scrollStream`, and BigInt-safe integers; WASM `analyze`, `formatQuery`, `compileBytes`/`explainBytes`, `qql-wasm/dx` helpers (`ExecutionReport`, `executeHits`, `scrollCursor`/`scrollStream`), and structured errors; Rust `qql-plan`, `PreparedStatement`, `execute_batch`, `Executor::explain_analyze`, custom `QdrantOps`/`Embedder`, and route affinity. Edge SDKs run the same language in-process on `qdrant-edge` with optional FastEmbed models.

## Qdrant 1.21 highlights

- **Native BM25 (`AS TEXT`)** — create a text index with `scoring = 'bm25'` and query with `USING <field> AS TEXT`; `bm25_k` / `bm25_b` override per query. Client-side BM25 is removed in 0.6.0: sparse `qdrant/bm25` delegates to Qdrant server inference or `qdrant-edge` `EdgeBm25`. Needs Qdrant 1.20+.
- **Prefetch scores (`with_prefetch_scores`)** — `PARAMS (with_prefetch_scores = true)` returns each hit's raw score in every `PREFETCH` stage as a recursive `prefetch` tree across REST, gRPC, and edge; exposed on hits as `SearchHit.prefetch` in Rust and `ScoredPoint.prefetch` in Python, Node.js, and WASM. Needs Qdrant 1.21.
- **PiPNN and Turbo storage** — `WITH HNSW (indexing_algorithm = ..., indexing_effort = ...)` controls graph builds; `turbo8` / `turbo16` datatypes and 8-bit TurboQuant (`WITH QUANTIZATION (type = 'turbo', bits = 8)`) reduce storage. Needs Qdrant 1.20+.
- **Weighted fusion** — `PARAMS (weights = [...])` assigns one weight per `PREFETCH` stage for both `FUSION RRF` and `FUSION DBSF` (`rrf_weights` remains an RRF alias). Weighted DBSF needs 1.20.3+.
- **Batch error isolation** — `BATCH { ... } PARAMS (on_error = 'fail_query')` gives a failed member `ok = false` and a typed `batch_error` while other queries still return hits. Needs 1.20.3+ on REST/gRPC; edge supports `fail_batch` only.
- **1.21 controls** — `PARAMS (max_sparse_dims = N)` caps sparse search dimensions; collection `WITH PARAMS (rescoring_strategy = 'auto' | 'by_segment' | 'by_shard')` chooses quantized rescoring scope. REST/gRPC only; edge fails closed.
- **Edge 0.10** — the in-process `qdrant-edge` 0.10 engine supports native text BM25 and `with_prefetch_scores` (plus ACORN, per-query IDF, `GROUP BY`); cluster-only features fail closed with typed `QQL-EDGE-*` errors.

Native BM25 hybrid retrieval with per-stage scores:

```sql
CREATE INDEX ON COLLECTION runbooks FOR body TYPE text WITH (tokenizer = 'code', scoring = 'bm25');

WITH
  semantic AS (QUERY 'zero downtime deployment' USING dense LIMIT 100),
  lexical AS (QUERY TEXT 'zero downtime deployment' USING body AS TEXT LIMIT 100)
QUERY FUSION RRF
FROM runbooks
PREFETCH (semantic, lexical)
PARAMS (rrf_k = 40, weights = [0.6, 0.4], with_prefetch_scores = true)
LIMIT 10;
```

## Documentation

- [Documentation site](https://qql.veristamp.in/docs/) — language, SDK, edge, and operations guides
- [Playground](https://qql.veristamp.in/playground/) — run QQL in the browser and inspect AST/REST routes with WASM
- [qql-skill](skills/qql-skill/SKILL.md) — compact QQL 1.9 reference and intent map for coding agents (`npx skills add srimon12/qql-rs --skill qql-skill`)
- [CLI reference](crates/qql-cli/README.md) · [Convert and record](https://qql.veristamp.in/docs/operations/convert/) · [Migration](https://qql.veristamp.in/docs/operations/cluster-migration/) · [Backup and restore](https://qql.veristamp.in/docs/operations/backup-restore/)
- [Backend compatibility](https://qql.veristamp.in/docs/reference/backend-compatibility/) · [Error codes](https://qql.veristamp.in/docs/reference/error-codes/) · [Examples](https://qql.veristamp.in/docs/tools/examples/) · [Language contract](language/v1/)

## Compatibility

- **Qdrant**: API pinned to `v1.21.0`, minimum `1.19.0`. 1.20 features need 1.20+; weighted DBSF and batch `on_error` need 1.20.3+; `with_prefetch_scores`, `max_sparse_dims`, and `rescoring_strategy` need 1.21.0. Quotas are REST only.
- **Runtimes**: Rust 1.100.1+ (2024 edition) · Python 3.10+ · Node.js 18+ · VS Code 1.138+.
- **Edge**: `qdrant-edge` 0.10.0, no server. Cluster-only features such as custom `SHARD`, shard-key administration, quotas, `GROUP BY ... LOOKUP FROM`, PiPNN, `max_sparse_dims`, `rescoring_strategy`, weighted DBSF, batch `fail_query`, and timeout/consistency fail closed with typed `QQL-EDGE-*` errors.

---

<div align="center">
  <sub>QQL is open source under the MIT License. Not affiliated with Qdrant.</sub>
</div>
