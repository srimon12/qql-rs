//! Sparse helpers: Qdrant `qdrant/bm25` via `qdrant_edge::EdgeBm25` (no QQL-side BM25),
//! model gating, and the fastembed sparse (SPLADE / BGE-M3) batch runner.

use qql_core::error::QqlError;
use qql_embed::SparseVector;

use super::FastEmbedder;
use super::err;

/// Convert an edge BM25 sparse vector into the transport-neutral type.
pub(crate) fn to_qql_sparse(sv: qdrant_edge::SparseVector) -> SparseVector {
    SparseVector {
        indices: sv.indices,
        values: sv.values,
    }
}

/// Validate `model` against the embedder's sparse configuration: with a
/// fastembed sparse model locked in, only that model (or default/empty) is
/// allowed; without one, only default/empty/`qdrant/bm25` is allowed (local
/// qdrant_edge::EdgeBm25 handles it).
pub(crate) fn ensure_sparse_model_allowed(
    embedder: &FastEmbedder,
    model: &str,
) -> Result<(), QqlError> {
    let Some(ref sparse) = embedder.sparse else {
        if !qql_embed::is_qdrant_bm25_model(model) {
            return Err(qql_embed::sparse_model_unsupported_error(model));
        }
        return Ok(());
    };
    if !(embedder.accepts_sparse_model(model)
        || model.is_empty()
        || model.eq_ignore_ascii_case("default"))
    {
        return Err(err(format!(
            "local sparse embedder is locked to '{}' ({}); cannot satisfy MODEL '{model}'",
            sparse.model_name, sparse.model_code
        )));
    }
    Ok(())
}

/// Run the configured fastembed sparse model over a batch of texts.
pub(crate) async fn embed_sparse_fastembed_batch(
    embedder: &FastEmbedder,
    texts: Vec<String>,
) -> Result<Vec<SparseVector>, QqlError> {
    let Some(ref sparse) = embedder.sparse else {
        return Err(err("no fastembed sparse model configured"));
    };
    let model_arc = sparse.model.clone();

    let embeddings = tokio::task::spawn_blocking(move || {
        let mut model = model_arc
            .lock()
            .map_err(|e| err(format!("fastembed sparse mutex poisoned: {e}")))?;
        model
            .embed(texts, None)
            .map_err(|e| err(format!("fastembed SparseTextEmbedding failed: {e}")))
    })
    .await
    .map_err(|e| err(format!("spawn_blocking failed: {e}")))??;

    Ok(embeddings
        .into_iter()
        .map(|e| SparseVector {
            indices: e.indices.iter().map(|&i| i as u32).collect(),
            values: e.values,
        })
        .collect())
}
