//! In-process `qdrant/bm25` evaluation for edge.
//!
//! Hosts whose embedder keeps the default
//! `Embedder::server_side_sparse_model` (`HttpEmbedder`, test embedders,
//! custom hosts) hand sparse `qdrant/bm25` legs to the backend as
//! `Document` inference inputs, exactly as they would for a Qdrant server.
//! Edge has no inference service, so it evaluates those documents itself with
//! qdrant-edge `EdgeBm25` at default parameters — the same encoder
//! `FastEmbedder` uses when no sparse ONNX model is configured.

use std::sync::OnceLock;

use qdrant_edge::bm25_embed::{EdgeBm25, EdgeBm25Config};
use qql_core::error::QqlError;
use qql_embed::is_qdrant_bm25_model;

/// Whether a `Document` names the BM25 model edge can evaluate locally
/// (`None` / empty / `default` / `qdrant/bm25`, case-insensitive).
pub(crate) fn is_edge_bm25_document(model: Option<&str>) -> bool {
    is_qdrant_bm25_model(model.unwrap_or(""))
}

fn edge_bm25() -> Result<&'static EdgeBm25, QqlError> {
    static BM25: OnceLock<Result<EdgeBm25, String>> = OnceLock::new();
    BM25.get_or_init(|| EdgeBm25::new(EdgeBm25Config::default()).map_err(|e| format!("{e}")))
        .as_ref()
        .map_err(|e| bm25_error(format!("EdgeBm25 init failed: {e}")))
}

fn bm25_error(message: String) -> QqlError {
    QqlError::execution("QQL-EDGE-VECTOR", message, None)
}

fn to_sparse(sv: qdrant_edge::SparseVector) -> qql_plan::PlanVectorValue {
    qql_plan::PlanVectorValue::Sparse {
        indices: sv.indices,
        values: sv.values,
    }
}

/// Document-role BM25 (point upserts): term-frequency saturated weights.
pub(crate) fn bm25_document_vector(
    text: &str,
    options: Option<&Vec<(String, qql_core::ast::Value)>>,
) -> Result<qql_plan::PlanVectorValue, QqlError> {
    reject_options(options)?;
    Ok(to_sparse(edge_bm25()?.embed_document(text)))
}

/// Query-role BM25 (sparse queries): unit term weights.
pub(crate) fn bm25_query_vector(
    text: &str,
    options: Option<&Vec<(String, qql_core::ast::Value)>>,
) -> Result<qql_plan::PlanVectorValue, QqlError> {
    reject_options(options)?;
    Ok(to_sparse(edge_bm25()?.embed_query(text)))
}

/// Per-document BM25 options are not forwarded to `EdgeBm25`; fail closed
/// instead of silently scoring with different parameters.
fn reject_options(options: Option<&Vec<(String, qql_core::ast::Value)>>) -> Result<(), QqlError> {
    if options.is_some_and(|o| !o.is_empty()) {
        return Err(bm25_error(
            "qdrant/bm25 Document options are not supported on edge".to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bm25_aliases_are_evaluated_locally() {
        for model in [None, Some(""), Some("default"), Some("Qdrant/BM25")] {
            assert!(is_edge_bm25_document(model), "{model:?}");
        }
        assert!(!is_edge_bm25_document(Some("splade")));
    }

    #[test]
    fn query_and_document_roles_share_indices() {
        let qql_plan::PlanVectorValue::Sparse {
            indices: q,
            values: qv,
        } = bm25_query_vector("vector database search", None).unwrap()
        else {
            panic!("sparse")
        };
        let qql_plan::PlanVectorValue::Sparse { indices: d, .. } =
            bm25_document_vector("vector database search", None).unwrap()
        else {
            panic!("sparse")
        };
        assert!(!q.is_empty());
        assert_eq!(q, d);
        assert!(qv.iter().all(|v| *v == 1.0));
    }
}
