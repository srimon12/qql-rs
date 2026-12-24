# QQL embeddings reference

How text becomes vectors. Roles are tabled in [SKILL.md](../SKILL.md#vector-roles). Deep docs: [embeddings and reranking](https://qql.veristamp.in/docs/guides/embeddings-reranking/), [hybrid retrieval](https://qql.veristamp.in/docs/guides/hybrid-retrieval/).

## Prepare order

```text
parse -> fetch collection topology -> fill USING kinds -> batch dense texts by model
  -> sparse BM25 legs delegated to Qdrant -> multi legs via embed_multi -> plan
```

Offline (no schema) needs explicit `AS ...`; unknown kind fails `QQL-VECTOR-KIND`; a missing embedder fails `QQL-EMBEDDING` (never zero vectors).

## Dense

`MODEL '...'`, `ON FIELD`, `INTO` pick model, source field, and target vector (see [qql-mutations.md](qql-mutations.md)). WASM serves one dense model per client; another `MODEL` fails `QQL-EMBEDDING`.

## Sparse BM25 vs native text BM25

| | Sparse vector (`USING sparse`) | Native text (`USING field AS TEXT`) |
|---|---|---|
| Needs | sparse vector column | `TYPE text` index with `scoring = 'bm25'` |
| Engine | remote: `qdrant/bm25` inference `Document` (Qdrant 1.15+); edge: `EdgeBm25` | Qdrant `TextQuery` (1.20+ / `qdrant-edge` 0.10.0) |
| Tuning | Qdrant inference `OPTIONS` | `PARAMS (bm25_k, bm25_b)` |
| Fusion | hybrid / `PREFETCH` | `PREFETCH` stage |

- QQL has **no client-side BM25** (no tokenizer, stemmer, or `bm25*` host options). Explicit sparse vectors always work.
- `USING bm25` defaults the model to `Qdrant/bm25`. Edge `sparse_model` (`splade`, `bge-m3`) is for real ONNX sparse inference only.
- Tenant IDF is a search param: `PARAMS (idf = WHERE tenant_id = 'acme')`.

## Multivector (ColBERT) and CLIP

- Multivector is a dense role with multi shape (`WITH MULTIVECTOR (comparator = 'max_sim')`). Token dim must match the model. Host needs `embed_multi`, else pass `VECTOR [[...]]`. Edge: opt-in `multi_model`.
- CLIP text and image share one dense space (`QUERY TEXT|IMAGE ... USING image`). Edge: opt-in `image_model`, local paths only.
- `CROSS RERANK` needs `rerank_pairs` (edge: `reranker_model` / `rerank_endpoint`). `qql doctor` lists loaded hosts; `qql check "<query>"` triages one query against live hosts.

## Embedder config

Python `HttpEmbedder(endpoint, model, dim)`; Node `{endpoint, apiKey, model, dimension}`; WASM `setHttpEmbedder(url, model, dim, key)` or `setEmbedder(fn)`; Rust `HttpEmbedder` + `Executor::new`; CLI `EMBED_URL`, `EMBED_MODEL`, `EMBED_DIM`.
