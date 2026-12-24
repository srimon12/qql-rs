<div align="center">

  <img src="https://raw.githubusercontent.com/srimon12/qql-rs/main/docs/assets/qql-banner.png" alt="QQL: Query Language and Ops CLI for Qdrant" width="600" />

  # QQL: The missing CLI and query layer for Qdrant

  [![CI](https://github.com/srimon12/qql-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/srimon12/qql-rs/actions/workflows/ci.yml)
  [![Release](https://img.shields.io/github/v/release/srimon12/qql-rs?color=blue)](https://github.com/srimon12/qql-rs/releases)
  [![Crates.io](https://img.shields.io/crates/v/qql.svg)](https://crates.io/crates/qql)
  [![PyPI](https://img.shields.io/pypi/v/pyqql.svg)](https://pypi.org/project/pyqql/)
  [![npm](https://img.shields.io/npm/v/@veristamp/nqql.svg)](https://www.npmjs.com/package/@veristamp/nqql)
  [![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

  [Docs](https://qql.veristamp.in/docs/) • [Install](#install) • [Migrate vs Dump vs Snapshots](#snapshots-vs-qql-dump-vs-qql-migrate) • [CLI](#cli) • [Playground](https://qql.veristamp.in/playground/) • [VS Code](https://marketplace.visualstudio.com/items?itemName=srimon12.qql-lang) • [Agent Skill](skills/qql-skill/SKILL.md)

  <sub>Release 0.6.0 · QQL 1.9 · Qdrant v1.21.0 · qdrant-edge 0.10.0</sub>

</div>

**Keep your existing Qdrant SDK.** Add zero-downtime migrations, diffable schema and point backups, live REST traffic capture, `EXPLAIN ANALYZE`, offline CI linting, and a REPL — all built on one typed grammar that also ships as Rust, Python, Node.js, WASM, and `qdrant-edge` SDKs.

## 30-second wins (no app rewrite)

**1. Migrate, quantize, reshard, and cut over atomically**
```bash
# Preview the full DDL plan first (creates zero data)
qql migrate docs --to docs_v2 --quantize scalar --shard-key-field tenant_id --cutover docs --dry-run

# Run with crash-safe checkpointing, fast-bulk HNSW threshold, verify, and alias swap
qql migrate docs --to docs_v2 --quantize scalar --shard-key-field tenant_id --cutover docs --workers 4
```

**2. Debug your existing Python/Node/Rust app**
```bash
# Keep Qdrant on :6333, point your app at :6335 — captures live REST calls as QQL
qql record --out capture.jsonl --qql-out capture.qql

# Profile a single slow query (client phases + Qdrant server time + hardware/inference usage)
qql explain --analyze "QUERY TEXT 'zero downtime' FROM docs USING dense LIMIT 5"
```

**3. Track schema in Git, stream backups to storage**
```bash
# Small DDL file (CREATE COLLECTION / INDEX / SHARD KEY) — commit this to Git
qql dump docs schema.qql --schema-only

# Portable full backup (text floats expand ~2.5–3.5× vs raw f32 — compress, don't commit to Git)
qql dump docs - | zstd > docs.qql.zst
```

## Snapshots vs `qql dump` vs `qql migrate`

| Job | Qdrant Snapshot | `qql dump` / `restore` | `qql migrate` |
|---|---|---|---|
| Same-version fast DR restore | **Best** (raw segments) | Slower (rebuilds HNSW) | Slower (rebuilds HNSW) |
| Cross-minor version leap (skip versions) | No (`1.x → 1.x+1` only) | Yes | **Yes** |
| Change shards, replication, or quantization in flight | No | Edit DDL, then restore | **Yes** (`--quantize`, `--shard-number`, `--shard-key-field`) |
| Extract one tenant / filtered subset (`--where`) | No | Yes | **Yes** |
| Git-tracked schema DDL (PR reviews) | No (binary) | **Yes** (`--schema-only`) | `--dry-run` plan |
| Crash-safe resume & atomic alias cutover | Manual | Resumable `restore` | **Yes** (fingerprinted checkpoint + `--cutover`) |
| Disk footprint (multi-GB `f32` vectors) | Compact binary | **~2.5–3.5× text** (pipe to `zstd`) | Streaming (no dump file) |
| Publish local `qdrant-edge` → remote Qdrant | No | Yes | **Yes** (`qql --edge migrate`) |

Full guide: [Cluster migration](https://qql.veristamp.in/docs/operations/cluster-migration/) · [Dump and restore](https://qql.veristamp.in/docs/operations/backup-restore/) · [Convert & record](https://qql.veristamp.in/docs/operations/convert/).

## Why one typed grammar underneath

Without one shared AST, you cannot do dry-run DDL plans, AST-rewritten `restore --to`, REST-to-QQL conversion, offline CI linting, browser WASM parsing, or fail-closed tenant filter injection (`inject_filter`). The grammar is the contract every tool shares.

**Qdrant REST JSON:**
```json
POST /collections/articles/points/query
{
  "query": [0.12, 0.45, 0.78, 0.03],
  "using": "dense",
  "filter": {
    "must": [
      { "key": "category", "match": { "value": "tech" } },
      { "key": "year", "range": { "gte": 2024 } }
    ]
  },
  "with_payload": true,
  "limit": 5
}
```

**QQL:**
```sql
QUERY [0.12, 0.45, 0.78, 0.03]
FROM articles
USING dense
WHERE category = 'tech' AND year >= 2024
LIMIT 5;
```

Supports hybrid `PREFETCH` + weighted `FUSION RRF`/`DBSF`, native BM25 (`AS TEXT`), `with_prefetch_scores`, `RERANK`, `CROSS RERANK`, `GROUP BY`, `FACET`, `MMR`, formulas, `SHARD` routing, and `:name`/`?` parameters across REST, gRPC, and `qdrant-edge`.

## Install

```bash
# Linux / macOS — Standard, or add --full for local FastEmbed ONNX + in-process qdrant-edge
curl -fsSL https://qql.veristamp.in/install.sh | bash
curl -fsSL https://qql.veristamp.in/install.sh | bash -s -- --full

# Windows PowerShell — Standard / Full
irm https://qql.veristamp.in/install.ps1 | iex
& ([scriptblock]::Create((irm https://qql.veristamp.in/install.ps1))) -Full

# Cargo
cargo install qql-cli --locked
cargo install qql-cli --locked --features full
```

| Target | Install | README |
|---|---|---|
| Rust | `cargo add qql qql-core` | [runtime](crates/qql-runtime/README.md) · [core](crates/qql-core/README.md) · [plan](crates/qql-plan/README.md) |
| Python | `pip install pyqql` | [pyqql](crates/pyqql/README.md) |
| Node.js | `npm install @veristamp/nqql` | [nqql](crates/nqql/README.md) |
| WASM | `npm install qql-wasm` | [qql-wasm](crates/qql-wasm/README.md) |
| Edge | `cargo add qql-edge` · `pip install pyqql-edge` · `npm install @veristamp/nqql-edge` | [Rust](crates/qql-edge/README.md) · [Python](crates/pyqql-edge/README.md) · [Node](crates/nqql-edge/README.md) |
| VS Code | `code --install-extension srimon12.qql-lang` | [extension](editors/vscode/README.md) |

## CLI

Full flag reference: [crates/qql-cli/README.md](crates/qql-cli/README.md) · [CLI docs](https://qql.veristamp.in/docs/tools/cli/).

| Command | Purpose |
|---|---|
| `qql migrate` | Cross-version copy with `--quantize`, `--shard-key-field`, `--where`, `--dry-run`, and `--cutover` |
| `qql dump` / `restore` | Export DDL (`--schema-only`) or full collection to `.qql`; stream back with resume |
| `qql record` / `convert` | Proxy live REST traffic to JSONL/QQL; convert REST JSON, JSONL, or curl to QQL |
| `qql explain [--analyze]` | Offline plan tree; `--analyze` executes one statement with phase timings, server time, and usage (writes/DDL mutate data) |
| `qql run` | Execute an inline statement or `.qql` script |
| `qql lint [--fix]` | Offline parse + plan checks, idiom rules, and safe autofix |
| `qql fmt` | Canonical formatter (`--check`, `--write`) |
| `qql check` | 5-stage live triage (format, plan, embedder, topology, backend) |
| `qql doctor` | Cluster health, auth, embedder probe, and dimension checks |
| `qql --edge` / `qql edge` | Run supported commands on local `qdrant-edge` (`optimize`, `bootstrap`) |
| `qql setup` / `config` | Connection wizard and persistent settings (`~/.qql/config.json`, `edge.json`) |
| `qql repl` | Interactive multiline shell (`fmt`, `explain [--analyze]`, `doctor`, `param`, `run`, `dump`) |
| `qql version` | Print version, edition (`standard`/`full`), and enabled features |

## Documentation & Compatibility

- **Docs**: [qql.veristamp.in/docs](https://qql.veristamp.in/docs/) · [Playground](https://qql.veristamp.in/playground/) · [Changelog](CHANGELOG.md) · [Error codes](https://qql.veristamp.in/docs/reference/error-codes/) · [Backend compatibility](https://qql.veristamp.in/docs/reference/backend-compatibility/)
- **Agent skill**: `npx skills add srimon12/qql-rs --skill qql-skill` ([SKILL.md](skills/qql-skill/SKILL.md))
- **Qdrant**: pinned to `v1.21.0` (minimum `1.19.0`; quotas are REST only).
- **Edge**: `qdrant-edge` `0.10.0` (no server). Supports remote publishing via `qql --edge migrate <coll> --target-url <url>`; edge → edge migration is refused (use `qql edge bootstrap`).
- **Runtimes**: Rust `1.100.1+` · Python `3.10+` · Node.js `18+` · VS Code `1.138+`.

---

<div align="center">
  <sub>QQL is open source under the MIT License. Not affiliated with Qdrant.</sub>
</div>
