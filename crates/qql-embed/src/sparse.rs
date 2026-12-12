//! Transport-neutral sparse vectors and the Qdrant `qdrant/bm25` model name.
//!
//! QQL does not run BM25 itself. Sparse BM25 text is either passed through to
//! Qdrant's server-side `qdrant/bm25` inference as a `Document` (remote
//! runtimes) or embedded by `qdrant_edge::EdgeBm25` (the edge runtime).
//! Native full-text BM25 uses Qdrant's `TextQuery` over a payload text index
//! and needs no client-side embedding at all.

/// Sparse embedding (indices + values). Transport-neutral — not a protobuf type.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SparseVector {
    /// Sorted token/dimension IDs.
    pub indices: Vec<u32>,
    /// Per-index weights aligned with `indices`.
    pub values: Vec<f32>,
}

/// Canonical name of Qdrant's built-in BM25 sparse model.
pub const QDRANT_BM25_MODEL: &str = "qdrant/bm25";

/// Whether `model` selects Qdrant's built-in BM25 sparse model: empty,
/// `"default"`, or `qdrant/bm25` (ASCII case-insensitive).
pub fn is_qdrant_bm25_model(model: &str) -> bool {
    model.is_empty()
        || model.eq_ignore_ascii_case("default")
        || model.eq_ignore_ascii_case(QDRANT_BM25_MODEL)
}
