# qql-cli

CLI + REPL for QQL: remote Qdrant (REST/gRPC), convert, dump, migrate, doctor, optional edge.

## Install

The CLI command is always **`qql`**, available in two installation editions:
- **Standard**: Lightweight (~15MB), remote Qdrant daily driver with REST, gRPC, built-in transparent traffic recorder (`qql record`), AST converter (`qql convert`), collection migrator (`qql migrate`), dump/restore, REPL, formatter, and linter.
- **Full**: Includes all Standard features plus local client-side FastEmbed ONNX inference and the in-process `qdrant-edge` embedded database (`--features full`).
*(On GitHub Releases, the prebuilt archives are named `qql-*.tar.gz` and `qql-full-*.tar.gz`; both install the single `qql` executable).*

### Quick Install (Prebuilt Binaries)

```bash
# Linux / macOS (Standard)
curl -fsSL https://qql.veristamp.in/install.sh | bash

# Linux / macOS (Full: with ONNX embeddings & embedded edge)
curl -fsSL https://qql.veristamp.in/install.sh | bash -s -- --full

# Windows PowerShell (Standard)
irm https://qql.veristamp.in/install.ps1 | iex

# Windows PowerShell (Full: with ONNX embeddings & embedded edge)
& ([scriptblock]::Create((irm https://qql.veristamp.in/install.ps1))) -Full
```

### Install from crates.io

```bash
# Standard: REST + gRPC + record + convert + migrate + restore (matches qql release archives)
cargo install qql-cli --locked

# Full: Standard + local FastEmbed ONNX embeddings + in-process qdrant-edge (matches qql-full-* archives; archive contains qql exe)
cargo install qql-cli --locked --features full

# REST only (smallest footprint)
cargo install qql-cli --locked --no-default-features --features rest

# Local edge backend only, no server (`--edge`, `qql edge`, `qql config edge`)
cargo install qql-cli --locked --features edge

# Local zero-server ONNX embeddings only (for remote Qdrant and migrations)
cargo install qql-cli --locked --features fastembed

# From a local checkout instead
cargo build --release -p qql-cli
cargo build --release -p qql-cli --features full
```

Check what's installed: `qql version` reports the `edition` ("standard" or "full") and enabled `features` array.
Binary: `target/release/qql` (or `~/.cargo/bin/qql` for installs).

## Commands

| Command | Role |
|---------|------|
| `qql lint [path]` | Offline syntax + plan check, `--fix` autofix, `--json` for CI |
| `qql run "…"` | One statement (`--json`, `--quiet`, `--param`, `--params-file`) |
| `qql run file.qql` | Script: one-line human summary by default, full `ScriptResponse` JSON with `--json` (`--stop-on-error`) |
| `qql explain [--analyze] "…" \| file \| -` | Offline plan tree; `--analyze` executes one statement and reports phase timings, server time, and usage (WARNING: mutates data for writes/DDL) |
| `qql repl` | REPL (alias: `connect`) |
| `qql check "<query>" \| file \| -` | 5-stage query triage (format, plan, embedder, topology, backend); `qql doctor "<query>"` is a hidden compatibility alias |
| `qql doctor [--json]` | Health + embed host snapshot (connectivity, embedder dimensions, indexing lag) |
| `qql setup` | Connection wizard → `~/.qql/config.json` (`0600`) |
| `qql config …` | Persistent settings (`show`, `get`, `set`, `path`, `edge`) |
| `qql convert [file.json]` | REST JSON / curl / JSONL → QQL; `--out <path>` atomic write, `--check` verify (fails on stale `--out`); legacy `/points/{search,recommend,discover}` reads and `PUT /points/payload` are input-only |
| `qql dump <coll> out.qql` | Export collection as QQL (schema DDL via the canonical formatter; custom-sharded collections emit `CREATE SHARD KEY` + `SHARD`-routed batches). `--schema-only`, `--where <filter>`, `--shard-key <key>`, and `-` (stdout) narrow or stream the dump |
| `qql restore <dump.qql>` | Stream a dump back in (`--to <name>`, `--recreate`, `--resume`, `--workers`, `--max-rps`; stops on the first DDL failure; `-` reads stdin) |
| `qql migrate <coll> --to <name>` | Version-agnostic collection migration (schema + points) |
| `qql record` | Transparent REST recorder → JSONL + QQL (built-in) |
| `qql --edge …` | Use configured local edge backend |
| `qql edge optimize <coll>` | Run qdrant-edge optimizers (merge segments, build HNSW/sparse indexes) |
| `qql edge bootstrap <coll> --from <url>` | Seed a local edge collection from a remote shard snapshot |
| `qql version` | Version |

```bash
qql run "SHOW COLLECTIONS"
qql run --json "QUERY TEXT 'ml' FROM docs USING dense LIMIT 5"
qql run "QUERY TEXT :q FROM docs LIMIT :lim" -p q=ml -p lim=5
qql check "QUERY 'ml' FROM docs USING dense LIMIT 5" --json
qql run "UPSERT INTO docs VALUES :rows WAIT true" --params-file rows.json
qql run script.qql          # prints "Ran script script.qql (N succeeded, M failed)"
qql run --json script.qql   # machine-readable ScriptResponse for CI
qql explain "QUERY TEXT 'ml' FROM docs USING HYBRID LIMIT 5"
qql explain queries.qql
qql explain --analyze "QUERY TEXT 'ml' FROM docs USING dense LIMIT 5"
qql doctor --json

# Guide: /docs/operations/cluster-migration/ (migrate)
# Guide: /docs/operations/backup-restore/ (dump)
# Cross-version / cross-cluster migrate (schema + points, not snapshots)
qql migrate docs --url http://old:6333 --target-url http://new:6334 --to docs
qql migrate docs --to docs_q --quantize scalar --shard-number 12 --dry-run
qql migrate docs --to docs --restart   # discard a checkpoint and start over
qql migrate docs --to docs_v2 --cutover docs --shard-key-field tenant_id --on-missing-shard-key skip

# Cluster quotas (Qdrant ≥ 1.19, REST only — use :6333, not gRPC :6334)
qql run "SHOW QUOTAS"
qql run "SET QUOTA (enabled = true, max_resident_memory_percent = 80, max_disk_usage_percent = 90, release_margin_percent = 5) WAIT true"
```

## Configuration

### Remote HTTP Embedder (Environment Variables)

| Variable | Default | Role |
|----------|---------|------|
| `QDRANT_URL` | `http://localhost:6333` | REST/gRPC URL (`:6334` selects gRPC when enabled) |
| `QDRANT_API_KEY` | — | Auth |
| `EMBED_URL` | — | OpenAI-compatible embeddings endpoint |
| `EMBED_KEY` | — | Bearer token for the embedding endpoint |
| `EMBED_MODEL` | `all-minilm:l6-v2` | Remote embedding model ID |
| `EMBED_DIM` | `384` | Remote embedding vector dimension |
| `MULTI_EMBED_URL` / `MULTI_EMBED_KEY` / `MULTI_EMBED_MODEL` / `MULTI_EMBED_DIM` | — | Multi/ColBERT embedding endpoint |
| `IMAGE_EMBED_URL` / `IMAGE_EMBED_KEY` / `IMAGE_EMBED_MODEL` / `IMAGE_EMBED_DIM` | — | Image/CLIP embedding endpoint |
| `RERANK_URL` / `RERANK_KEY` / `RERANK_MODEL` | — | Cross-encoder reranking endpoint |

Sparse `qdrant/bm25` legs run as Qdrant server-side inference (no local
encoder or `bm25_*` settings). For BM25 over a payload field use
`USING <field> AS TEXT` against a text index with `scoring = 'bm25'`.

### Local Edge Backend (`qql config edge`)

Edge-specific variables start with `QQL_EDGE_`; the `EMBED_*`, `MULTI_EMBED_*`, and
`IMAGE_EMBED_*` variables above are shared with the HTTP embedder.

| Variable | Flag | Default | Role |
|----------|------|---------|------|
| `QQL_EDGE_DATA_DIR` | `--data-dir` | `~/.qql/edge-data` | Directory for persistent edge data |
| `QQL_EDGE_EMBEDDER` | `--embedder` | `fastembed` | Embedder engine (`fastembed` or `http`) |
| `QQL_EDGE_MODEL` | `--model` | `BGESmallENV15` | Dense FastEmbed model ID/alias |
| `QQL_EDGE_SPARSE_MODEL` | `--sparse-model` | — | Offline sparse model (e.g. `splade`) |
| `QQL_EDGE_MULTI_MODEL` | `--multi-model` | — | Offline multi/ColBERT model (e.g. `bge-m3`) |
| `QQL_EDGE_IMAGE_MODEL` | `--image-model` | — | Offline CLIP vision model (e.g. `clip-vision`) |
| `QQL_EDGE_RERANKER_MODEL` | `--reranker-model` | — | Offline cross-encoder (also falls back to `RERANK_MODEL`) |
| `QQL_EDGE_CACHE_DIR` | `--cache-dir` | — | Model download cache directory |
| `QQL_EDGE_ON_DISK` | `--in-memory` | `true` | `true`/`false`/`1`/`0` — payloads on disk |
| `QQL_EDGE_WAL_SEGMENT_MB` | `--wal-segment-mb` | qdrant-edge 32 MiB | WAL segment capacity in MiB (> 0; seeds shards without a persisted capacity, a persisted value wins; also exposed by the Python/Node edge SDKs) |
| `EMBED_URL` | `--embed-url` | — | HTTP embedding endpoint |
| `EMBED_KEY` | `--embed-key` | — | HTTP Bearer token |
| `EMBED_MODEL` | `--embed-model` | `nomic-embed-text` | HTTP embedding model ID |
| `EMBED_DIM` | `--embed-dim` | `768` | HTTP embedding vector dimension |
| `MULTI_EMBED_URL` / `MULTI_EMBED_KEY` / `MULTI_EMBED_MODEL` / `MULTI_EMBED_DIM` | `--multi-embed-*` | — | Multi/ColBERT HTTP endpoint |
| `IMAGE_EMBED_URL` / `IMAGE_EMBED_KEY` / `IMAGE_EMBED_MODEL` / `IMAGE_EMBED_DIM` | `--image-embed-*` | — | Image/CLIP HTTP endpoint |

Global: `qql --url http://host:6333 run "…"`.

### Edge

```bash
qql config edge \
  --data-dir ./qql-data \
  --embedder http \
  --embed-url http://localhost:11434/v1/embeddings \
  --embed-model all-minilm:l6-v2 \
  --embed-dim 384

qql --edge run "QUERY TEXT 'search' FROM docs USING dense LIMIT 5"
qql --edge doctor
qql edge optimize docs
qql edge bootstrap docs --from http://localhost:6333
```

Config: `~/.qql/edge.json`. Edge does **not** support custom `SHARD` / `CREATE SHARD KEY` or
**`SHOW QUOTAS` / `SET QUOTA`** — use remote Qdrant (REST) for those. `GROUP BY` (without
`LOOKUP FROM`), sparse `PARAMS (idf = …)`, `PARAMS (max_sparse_dims = N)`, ACORN, and
`PARAMS (with_prefetch_scores = true)` are available offline (`qdrant-edge` 0.10);
`rescoring_strategy` fails closed.

Edge → edge `migrate` is rejected before any executor starts; publish edge data to a remote
target with `qql --edge migrate <coll> --target-url <url>` (or `--source-edge`), and seed other
devices with `qql edge bootstrap`. Continuous sync is not provided (dual-write + partial
snapshots per the edge sync guide). Run `qql edge optimize` after bulk writes — the engine has
no background optimizer.

## Multitenancy examples

```sql
CREATE SHARD KEY 'acme' ON COLLECTION docs WITH (shards_number = 2);

QUERY TEXT 'risks' FROM docs USING dense
WHERE tenant_id = 'acme'
SHARD 'acme'
LIMIT 10;
```

## Recorder (`qql record`, built-in)

Zero-code-change capture for migration: Qdrant keeps its address, point the
app at the recorder instead, change nothing else. Every request is forwarded
to `--target` (status, headers, body — auth included; repeated headers are
preserved); collection and quota routes are appended as wrapped
`{"method","path","query"?,"body"?}` JSONL for later `qql convert` use.
Bodyless `SHOW` / `DROP` routes are recorded with no `body`.

`qql record` is built directly into the CLI:

```bash
# Qdrant stays on :6333, the app now points at the recorder on :6335:
qql record --listen 127.0.0.1:6335 --target http://127.0.0.1:6333 \
  --out capture.jsonl --qql-out capture.qql
# ... run the app ...
qql convert --collection docs capture.jsonl --out docs.qql --check
```

Bare `qql record` uses those defaults. Notes: query strings are forwarded
upstream and recorded as a `"query"` object (`wait`, `timeout`,
`consistency`) so `qql convert` recovers `WAIT` and `PARAMS`; non-2xx upstream
responses are forwarded unchanged but not recorded; a trailing `/` is stripped
from the recorded path only; non-JSON bodies are forwarded, not recorded;
bodies are buffered in RAM (multi-hundred-MB single upserts sit in memory —
fine for ColBERT-size batches); `--qql-out` converts at record time and
failures become `-- ERROR <file:line> <error>` comments (valid QQL comments,
so the capture replays without hand-editing). Ctrl-C stops the recorder;
files are fsynced per line so nothing is lost.

## Script format

Semicolon-separated statements. `--` comments OK.

```qql
CREATE COLLECTION docs (
  dense VECTOR(384, COSINE)
    WITH VECTOR (memory = 'cached', datatype = 'float16')
) WITH HNSW (memory = 'cold')
  WITH PARAMS (payload_memory = 'cached');

CREATE INDEX ON COLLECTION docs FOR title TYPE keyword
  WITH (prefix = true, memory = 'cached');

UPSERT INTO docs VALUES {id: 1, text: 'first document'}
  USING DENSE MODEL 'all-minilm:l6-v2';

QUERY TEXT 'search' FROM docs USING dense
WHERE title MATCH PREFIX 'fir'
LIMIT 10;
```

## Features

| Feature | Default | Role |
|---------|---------|------|
| `rest` | yes | REST |
| `grpc` | yes | gRPC |
| `fastembed` | no | Local zero-server ONNX embeddings (for remote Qdrant and migrations) |
| `edge` | no | In-process embedded Qdrant edge database |
| `full` | no | Convenience alias for `fastembed,edge` |

## Docs

- [Syntax](https://github.com/srimon12/qql-rs/blob/main/docs/syntax.md) · [Install skill](https://github.com/srimon12/qql-rs/blob/main/skills/qql-skill/references/qql-install.md) · [Gaps](https://github.com/srimon12/qql-rs/blob/main/skills/qql-skill/references/qql-gaps.md)
