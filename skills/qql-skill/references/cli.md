# QQL CLI reference

Precedence: `--url` / `--api-key` > `QDRANT_URL` / `QDRANT_API_KEY` > `~/.qql/config.json` > `http://localhost:6333`. `:6334` URLs select gRPC. Deep docs: [CLI](https://qql.veristamp.in/docs/tools/cli/), [edge CLI](https://qql.veristamp.in/docs/edge/cli/).

| Tier | Command | Purpose |
|---|---|---|
| Offline | `qql lint [path] [--fix] [--write] [--json]` | Parse + plan check, codeframes, autofix; params via `-p`, `--params-file`, or `-- qql-params: {...}` header |
| Offline | `qql fmt [file] [--check\|--write]` | Canonical formatter |
| Offline | `qql explain "<query>" [--json]` | Plan tree, no I/O |
| Offline | `qql convert [file] [--collection c] [--var K=V]` | REST JSON / curl → QQL ([convert-migration.md](convert-migration.md)) |
| Offline | `qql record --listen A --target B --out f.jsonl --qql-out f.qql` | Capture live traffic |
| Live | `qql run <query\|file.qql> [-p k=v] [--json] [--stop-on-error]` | Run inline query or script (auto-detected) |
| Live | `qql doctor "<query>"` (alias `check`) | 5-stage triage: format, plan, embedder, topology, backend |
| Cluster | `qql setup [--url U] [--yes]` · `qql config show\|get\|set\|path\|edge` | Config wizard / settings |
| Cluster | `qql doctor [--json]` | Reachability, auth, embedder, dimensions |
| Cluster | `qql repl` (alias `connect`) | REPL (`\f` format, `\d` doctor, `\p` params) |
| Cluster | `qql dump <coll> <out.qql>` · `qql migrate <coll> --to X` | Backup / copy |
| Edge | `qql --edge run ...` · `qql edge bootstrap <coll> --from <url>` · `qql edge optimize <coll>` | Local `qdrant-edge` |
| — | `qql version` | Edition and `features` |

Environment: `QDRANT_URL`, `QDRANT_API_KEY`, `QDRANT_TARGET_API_KEY`, `EMBED_URL`, `EMBED_MODEL`, `EMBED_DIM`, `QQL_EDGE_WAL_SEGMENT_MB`. Build features: [qql-install.md](qql-install.md).
