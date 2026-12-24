# QQL installation

QQL 1.9 targets **Qdrant `1.20.x`** (OpenAPI and protobuf pinned to `v1.20.3`) and embeds **`qdrant-edge` `0.9.0`**. Deep docs: [installation](https://qql.veristamp.in/docs/getting-started/installation/), [backend compatibility](https://qql.veristamp.in/docs/reference/backend-compatibility/).

```bash
docker run --rm -p 6333:6333 -p 6334:6334 qdrant/qdrant:v1.20.3
```

| Feature | Minimum |
|---|---|
| Core search, hybrid, multivector, memory tiers, `turbo4`, `MATCH PREFIX`, `SLICE`, `idf` | Qdrant 1.19 |
| Native BM25 `AS TEXT`, `MATCH SUBSTRING`, PiPNN, `turbo8`/`turbo16`, TurboQuant `bits = 8`, `id_tracker_memory`, `require_tenant_filter`, nested indexes | Qdrant 1.20.0 |
| Weighted `FUSION DBSF`, `BATCH ... PARAMS (on_error)` + `QueryBatchError` | Qdrant 1.20.3 |
| Edge (BM25, `MATCH SUBSTRING`, turbo datatypes, nested indexes) | `qdrant-edge` 0.9.0 |
| Quotas | REST only (not gRPC or edge) |

## CLI

```bash
curl -fsSL https://qql.veristamp.in/install.sh | bash             # Standard: REST, gRPC, record, convert, migrate
curl -fsSL https://qql.veristamp.in/install.sh | bash -s -- --full # Full: + FastEmbed + qdrant-edge
cargo install qql-cli --locked [--features edge|full]
qql version && qql setup && qql doctor
```

Windows: `irm https://qql.veristamp.in/install.ps1 | iex`. From source: `cargo build --release -p qql-cli [--no-default-features --features rest,grpc]`. Features: `rest`, `grpc`, `edge`, `record`, `full`.

## SDKs

| SDK | Install | Edge build |
|---|---|---|
| Rust | `cargo add qql qql-core` | `qql-edge` crate |
| Python | `pip install pyqql` | `pyqql-edge` |
| Node | `npm install @veristamp/nqql` | `@veristamp/nqql-edge` |
| WASM | `npm install qql-wasm` (call `init()` first) | — |

Embeddings need an OpenAI-compatible endpoint (`EMBED_URL`, `EMBED_MODEL`, `EMBED_DIM`); literal-vector queries skip it. Per-SDK usage: [SKILL.md](../SKILL.md#routing-table).
