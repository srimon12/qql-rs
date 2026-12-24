# QQL installation

QQL 1.9 targets **Qdrant `1.21`** (OpenAPI and protobuf pinned to `v1.21.0`) and embeds **`qdrant-edge` `0.10.0`**. Minimum server is 1.19.0: 1.19 features work on 1.19+, 1.20 features need 1.20+, and 1.21 features need 1.21.0. Deep docs: [installation](https://qql.veristamp.in/docs/getting-started/installation/), [backend compatibility](https://qql.veristamp.in/docs/reference/backend-compatibility/).

```bash
docker run --rm -p 6333:6333 -p 6334:6334 qdrant/qdrant:v1.21.0
```

| Feature | Minimum |
|---|---|
| Core search, hybrid, multivector, memory tiers, `turbo4`, `MATCH PREFIX`, `SLICE`, `idf` | Qdrant 1.19 |
| Native BM25 `AS TEXT`, `MATCH SUBSTRING`, PiPNN, `turbo8`/`turbo16`, TurboQuant `bits = 8`, `id_tracker_memory`, `require_tenant_filter`, nested indexes | Qdrant 1.20.0 |
| Weighted `FUSION DBSF`, `BATCH ... PARAMS (on_error)` + `QueryBatchError` | Qdrant 1.20.3 |
| `PARAMS (with_prefetch_scores)`, `PARAMS (max_sparse_dims)`, `rescoring_strategy` | Qdrant 1.21.0 |
| Edge (BM25, `MATCH SUBSTRING`, turbo datatypes, nested indexes, `with_prefetch_scores`) | `qdrant-edge` 0.10.0 |
| Quotas | REST only (not gRPC or edge) |

## CLI

```bash
curl -fsSL https://qql.veristamp.in/install.sh | bash             # Standard: REST, gRPC, record, convert, migrate
curl -fsSL https://qql.veristamp.in/install.sh | bash -s -- --full # Full: + FastEmbed + qdrant-edge
cargo install qql-cli --locked [--features edge|full]
qql version && qql setup && qql doctor
qql check "QUERY [0.1] FROM docs LIMIT 1"   # per-query 5-stage triage
```

Windows: `irm https://qql.veristamp.in/install.ps1 | iex`. From source: `cargo build --release -p qql-cli [--no-default-features --features rest,grpc]`. Features: `rest`, `grpc`, `fastembed`, `edge`, `full` (`record` and `convert` are built into the standard CLI).

## SDKs

| SDK | Install | Edge build |
|---|---|---|
| Rust | `cargo add qql qql-core` | `qql-edge` crate |
| Python | `pip install pyqql` | `pyqql-edge` |
| Node | `npm install @veristamp/nqql` | `@veristamp/nqql-edge` |
| WASM | `npm install qql-wasm` (call `init()` first) | — |

Embeddings need an OpenAI-compatible endpoint (`EMBED_URL`, `EMBED_MODEL`, `EMBED_DIM`); literal-vector queries skip it. Per-SDK usage: [SKILL.md](../SKILL.md#routing-table).
