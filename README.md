<div align="center">

  <img src="https://raw.githubusercontent.com/srimon12/qql-rs/main/docs/assets/qql-banner.png" alt="QQL: Query Language for Qdrant" width="600" />

  # QQL: SQL for Qdrant and vector search

  [![CI](https://github.com/srimon12/qql-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/srimon12/qql-rs/actions/workflows/ci.yml)
  [![Release](https://img.shields.io/github/v/release/srimon12/qql-rs?color=blue)](https://github.com/srimon12/qql-rs/releases)
  [![Crates.io](https://img.shields.io/crates/v/qql.svg)](https://crates.io/crates/qql)
  [![PyPI](https://img.shields.io/pypi/v/pyqql.svg)](https://pypi.org/project/pyqql/)
  [![npm](https://img.shields.io/npm/v/@veristamp/nqql.svg)](https://www.npmjs.com/package/@veristamp/nqql)
  [![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

  [Docs](https://qql.veristamp.in/docs/) • [Install](#install) • [CLI](#cli) • [Playground](https://qql.veristamp.in/playground/) • [VS Code](https://marketplace.visualstudio.com/items?itemName=srimon12.qql-lang) • [Agent Skill](skills/qql-skill/SKILL.md)

  <sub>Release 0.6.0 · QQL 1.9 · Qdrant v1.21.0 · qdrant-edge 0.10.0</sub>

</div>

One SQL-like grammar for [Qdrant](https://qdrant.tech) — vector search, hybrid fusion, BM25, filtering, mutations, DDL, and multitenancy. Every query compiles to one typed plan that runs over REST, gRPC, or in-process `qdrant-edge`.

## Before / After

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

## Install

```bash
# Linux / macOS (Standard, or add --full for local FastEmbed ONNX + qdrant-edge)
curl -fsSL https://qql.veristamp.in/install.sh | bash
curl -fsSL https://qql.veristamp.in/install.sh | bash -s -- --full

# Windows PowerShell (Standard / Full)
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

## Why QQL

- **One grammar everywhere** — REST, gRPC, and in-process `qdrant-edge` share the same AST, planner, and typed reports.
- **Modern retrieval built in** — dense/sparse/multivector/image search, CTE `PREFETCH` pipelines, weighted `FUSION RRF`/`DBSF`, native BM25 (`AS TEXT`), `with_prefetch_scores`, `RERANK`, `CROSS RERANK`, `GROUP BY`, `FACET`, `MMR`, and formulas.
- **`EXPLAIN` & `EXPLAIN ANALYZE`** — offline plan trees (`qql explain`), plus live per-phase client timings (`parse`, `prepare+plan`, `dispatch`, `decode`), server time, and hardware/inference usage (`qql explain --analyze`, REPL, Rust, Python, Node).
- **Safer queries by default** — built-in embeddings, `:name`/`?` parameter binding, reusable prepared statements, and fail-closed AST tenant-filter injection (`inject_filter`).
- **Capture, convert, move data** — proxy live REST traffic (`qql record`), convert REST JSON/curl to QQL (`qql convert`), and run resumable `dump`/`restore`/`migrate`.
- **Editor & agent ready** — offline `lint --fix`, canonical `fmt`, 5-stage live `check`, VS Code extension, and [`qql-skill`](skills/qql-skill/SKILL.md) (`npx skills add srimon12/qql-rs --skill qql-skill`).

## CLI

Full flag reference: [crates/qql-cli/README.md](crates/qql-cli/README.md) · [CLI docs](https://qql.veristamp.in/docs/tools/cli/).

| Command | Purpose |
|---|---|
| `qql run` | Execute an inline statement or `.qql` script |
| `qql explain [--analyze]` | Offline plan tree; `--analyze` executes one statement with phase timings, server time, and usage (writes/DDL mutate data) |
| `qql lint [--fix]` | Offline parse + plan checks, idiom rules, and safe autofix |
| `qql fmt` | Canonical formatter (`--check`, `--write`) |
| `qql check` | 5-stage live triage (format, plan, embedder, topology, backend) |
| `qql doctor` | Cluster health, auth, embedder probe, and dimension checks |
| `qql convert` | Convert REST JSON, JSONL captures, or curl commands into QQL |
| `qql record` | Transparent REST proxy capturing live traffic to JSONL/QQL |
| `qql dump` / `restore` | Export a collection as replayable QQL and stream it back in |
| `qql migrate` | Copy schema + points across clusters, versions, or quantization |
| `qql --edge` / `qql edge` | Run supported commands on local `qdrant-edge` (`optimize`, `bootstrap`) |
| `qql setup` / `config` | Connection wizard and persistent settings (`~/.qql/config.json`, `edge.json`) |
| `qql repl` | Interactive multiline shell (built-ins: `fmt`, `explain [--analyze]`, `doctor`, `param`, `run`, `dump`) |
| `qql version` | Print version, edition (`standard`/`full`), and enabled features |

```bash
qql run "QUERY TEXT 'zero downtime' FROM docs USING dense LIMIT 5"
qql explain --analyze "QUERY TEXT 'zero downtime' FROM docs USING dense LIMIT 5"
qql lint queries/ --fix
qql record --out capture.jsonl --qql-out capture.qql
qql migrate docs --to docs_v2 --target-url grpc://new-host:6334 --dry-run
```

## Documentation & Compatibility

- **Docs**: [qql.veristamp.in/docs](https://qql.veristamp.in/docs/) · [Playground](https://qql.veristamp.in/playground/) · [Changelog](CHANGELOG.md) · [Error codes](https://qql.veristamp.in/docs/reference/error-codes/) · [Backend compatibility](https://qql.veristamp.in/docs/reference/backend-compatibility/)
- **Qdrant**: pinned to `v1.21.0` (minimum `1.19.0`; quotas are REST only).
- **Edge**: `qdrant-edge` `0.10.0` (no server). Supports remote publishing via `qql --edge migrate <coll> --target-url <url>`; edge → edge migration is refused (use `qql edge bootstrap`).
- **Runtimes**: Rust `1.100.1+` · Python `3.10+` · Node.js `18+` · VS Code `1.138+`.

---

<div align="center">
  <sub>QQL is open source under the MIT License. Not affiliated with Qdrant.</sub>
</div>
