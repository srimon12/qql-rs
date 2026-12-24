use std::collections::HashMap;

use qdrant_edge::{VectorInternal, VectorStructInternal};

use qql_core::error::QqlError;
use qql_plan::{PlanPointVectors, PlanVectorValue};

/// Convert planned point vectors into the edge engine's vector struct.
///
/// Free function, not a trait: `PlanPointVectors` is the only source type and
/// the edge backend is the only caller, so a trait would add indirection
/// without abstraction.
pub fn plan_vectors_to_edge(vectors: PlanPointVectors) -> Result<VectorStructInternal, QqlError> {
    match vectors {
        PlanPointVectors::Unnamed(v) => plan_vector_to_edge(v, None),
        PlanPointVectors::Named(entries) => {
            let mut map = HashMap::with_capacity(entries.len());
            for (name, v) in entries {
                map.insert(name, plan_vector_value_internal(v)?);
            }
            Ok(VectorStructInternal::Named(map))
        }
        PlanPointVectors::Param(name) => Err(err(format!(
            "unbound parameter ':{name}' reached edge vector parsing"
        ))),
        PlanPointVectors::PositionalParam(idx) => Err(err(format!(
            "unbound positional parameter ?{idx} reached edge vector parsing"
        ))),
    }
}

fn plan_vector_value_internal(v: PlanVectorValue) -> Result<VectorInternal, QqlError> {
    match v {
        PlanVectorValue::Dense(d) => Ok(VectorInternal::Dense(d)),
        PlanVectorValue::Sparse { indices, values } => {
            Ok(VectorInternal::Sparse(qdrant_edge::SparseVector {
                indices,
                values,
            }))
        }
        PlanVectorValue::MultiDense(rows) => {
            if rows.is_empty() {
                return Err(err("empty multivector"));
            }
            let vec = qdrant_edge::Vector::new_multi(rows)
                .map_err(|e| err(format!("invalid multivector: {e}")))?;
            Ok(vec.0)
        }
        PlanVectorValue::Param(name) => Err(err(format!(
            "unbound parameter ':{name}' reached edge vector execution"
        ))),
        PlanVectorValue::PositionalParam(idx) => Err(err(format!(
            "unbound positional parameter ?{idx} reached edge vector execution"
        ))),
        // `qdrant/bm25` documents are evaluated in-process with EdgeBm25
        // (document role); other inference vectors need an inference service.
        PlanVectorValue::Document {
            text,
            model,
            options,
        } if super::bm25_document::is_edge_bm25_document(model.as_deref()) => {
            super::bm25_document::bm25_document_vector(&text, options.as_ref())
                .and_then(plan_vector_value_internal)
        }
        // Edge has no inference service; per-point inference stays rejected.
        PlanVectorValue::Document { .. }
        | PlanVectorValue::Image { .. }
        | PlanVectorValue::Object { .. } => Err(err(
            "inference vectors require an inference service, which edge does not provide",
        )),
    }
}

fn plan_vector_to_edge(
    v: PlanVectorValue,
    name: Option<String>,
) -> Result<VectorStructInternal, QqlError> {
    match &v {
        // An unnamed multivector maps to the struct-level `MultiDense` (the
        // engine's unnamed-multi point shape); unnamed dense/sparse map to the
        // `{"": …}` named form, which qdrant-edge treats as the unnamed vector.
        // The asymmetry mirrors the engine's persisted point representations.
        PlanVectorValue::MultiDense(rows) => {
            let vec = qdrant_edge::Vector::new_multi(rows.clone())
                .map_err(|e| err(format!("invalid multivector: {e}")))?;
            Ok(qdrant_edge::Vectors::from(vec).into())
        }
        _ => {
            let internal = plan_vector_value_internal(v)?;
            let mut map = HashMap::with_capacity(1);
            map.insert(name.unwrap_or_default(), internal);
            Ok(VectorStructInternal::Named(map))
        }
    }
}

fn err(msg: impl Into<std::borrow::Cow<'static, str>>) -> QqlError {
    QqlError::execution("QQL-EDGE-VECTOR", msg, None)
}
