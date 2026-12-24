# QQL CLI reference

Precedence: `--url` / `--api-key` > `QDRANT_URL` / `QDRANT_API_KEY` > `~/.qql/config.json` > `http://localhost:6333`. `:6334` URLs select gRPC. Deep docs: [CLI](https://qql.veristamp.in/docs/tools/cli/), [edge CLI](https://qql.veristamp.in/docs/edge/cli/).

| Tier | Command | Purpose |
|---|---|---|
| Offline | `qql lint [path] [--fix\|--write] [--json] [-p k=v \| --params-file f]` | Parse + plan check, codeframes, autofix; params also via `-- qql-params: {...}` header |
| Offline | `qql fmt [file\|-] [--check\|--write]` | Canonical formatter; `--write` needs a file (stdin is a usage error), writes atomically |
| Offline / Live | `qql explain [--analyze] "<query>\|<file>\|-" [--json] [-p k=v]` | Offline plan tree; `--analyze` executes one statement and reports phase timings, server time, and usage (writes/DDL mutate data — no rollback) |
| Offline | `qql convert [file] [--collection c] [--var K=V] [--out path] [--check]` | REST JSON / curl / JSONL → QQL ([convert-migration.md](convert-migration.md)); `--out` atomic, `--check` validates or fails on stale `--out` |
| Capture | `qql record [--listen 127.0.0.1:6335] [--target http://127.0.0.1:6333] [--out capture.jsonl] [--qql-out f.qql]` | Capture live REST traffic; non-2xx responses are forwarded but not recorded |
| Live | `qql run <query\|file.qql> [-p k=v] [--json] [--stop-on-error]` | Run inline query or script (auto-detected) |
| Live | `qql check "<query>\|<file>\|-" [--json] [-p k=v]` | 5-stage triage: format, plan, embedder, topology, backend (`qql doctor "<query>"` is a hidden compatibility alias) |
| Cluster | `qql setup [--url U] [--yes]` · `qql config show\|get\|set\|path\|edge` | Config wizard / settings |
| Cluster | `qql doctor [--json]` | Reachability, auth, embedder, dimensions |
| Cluster | `qql repl` (alias `connect`) | REPL (`\f` format, `\d` doctor, `\p` params, `explain --analyze`) |
| Cluster | `qql dump <coll> <out.qql\|-> [--schema-only] [--where F] [--shard-key K] [--json]` | Backup script (typed schema + points) |
| Cluster | `qql restore <file\|-> [--to c] [--recreate] [--resume] [--checkpoint f] [--workers N] [--max-rps N]` | Stream a dump back in; stops on first DDL failure, retries transient UPSERT errors |
| Cluster | `qql migrate <coll> --to X` | Live schema + point copy |
| Edge | `qql --edge run ...` · `qql edge bootstrap <coll> --from <url>` · `qql edge optimize <coll>` | Local `qdrant-edge` |
| — | `qql version` | Edition and `features` |

`--json` prints exactly one JSON document on stdout; failures use `{"ok": false, "error": {kind, exit_code, message, code?}}`. Exit codes: `0` success, `1` runtime/validation, `2` usage. Convert and fmt errors stay plain stderr unless the command has `--json`.

Environment: `QDRANT_URL`, `QDRANT_API_KEY`, `QDRANT_TARGET_API_KEY`, `EMBED_URL`, `EMBED_MODEL`, `EMBED_DIM`, `QQL_EDGE_WAL_SEGMENT_MB`. Build features: `rest`, `grpc`, `fastembed`, `edge`, `full` ([qql-install.md](qql-install.md)).
