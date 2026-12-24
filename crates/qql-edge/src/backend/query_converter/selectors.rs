//! Search params, output selectors, and order-by lowering for edge queries.
//!
//! Split out of `query_converter` so each file stays near the repo's size
//! target. Module path and callers are unchanged (re-exported by the parent).

use qdrant_edge::external::ordered_float::OrderedFloat;
use qdrant_edge::{
    Direction, JsonPath, OrderBy, OrderByInterface, PayloadSelectorExclude, PayloadSelectorInclude,
    SearchParams, StartFrom, WithPayloadInterface, WithVector,
};

use qql_core::ast::Value;
use qql_core::error::QqlError;
use qql_plan::types::{OrderByQuery, PayloadSelectorReq, SearchParamsRequest, VectorSelectorReq};

use super::{edge_error, limit_error};

pub(crate) fn convert_search_params(
    params: &SearchParamsRequest,
) -> Result<SearchParams, QqlError> {
    if params.max_sparse_dims.is_some() {
        return Err(edge_error(
            "PARAMS max_sparse_dims is not supported by the edge backend yet",
        ));
    }
    let idf = params
        .idf
        .as_ref()
        .map(|idf| match idf {
            qql_plan::types::IdfSearchParams::Global => {
                Ok(qdrant_edge::IdfParams::Scope(qdrant_edge::IdfScope::Global))
            }
            qql_plan::types::IdfSearchParams::Corpus { corpus } => Ok(
                qdrant_edge::IdfParams::Corpus(qdrant_edge::IdfCorpusParams {
                    corpus: crate::backend::convert_edge_filter(Some(corpus))?.unwrap(),
                }),
            ),
        })
        .transpose()?;
    Ok(SearchParams {
        hnsw_ef: params
            .hnsw_ef
            .map(usize::try_from)
            .transpose()
            .map_err(limit_error)?,
        exact: params.exact.unwrap_or(false),
        quantization: params.quantization.as_ref().map(|quantization| {
            qdrant_edge::QuantizationSearchParams {
                ignore: quantization.ignore.unwrap_or(false),
                rescore: quantization.rescore,
                oversampling: quantization.oversampling,
            }
        }),
        indexed_only: params.indexed_only.unwrap_or(false),
        acorn: params
            .acorn
            .as_ref()
            .map(|acorn| qdrant_edge::AcornSearchParams {
                enable: acorn.enable,
                max_selectivity: acorn.max_selectivity.map(OrderedFloat),
            }),
        idf,
        max_sparse_dims: None,
    })
}

pub(crate) fn convert_with_payload(
    selector: &PayloadSelectorReq,
) -> Result<WithPayloadInterface, QqlError> {
    match selector {
        PayloadSelectorReq::All(value) => Ok(WithPayloadInterface::Bool(*value)),
        PayloadSelectorReq::Include { include } => Ok(PayloadSelectorInclude::new(
            include
                .iter()
                .map(|path| parse_json_path(path))
                .collect::<Result<_, _>>()?,
        )
        .into()),
        PayloadSelectorReq::Exclude { exclude } => Ok(PayloadSelectorExclude::new(
            exclude
                .iter()
                .map(|path| parse_json_path(path))
                .collect::<Result<_, _>>()?,
        )
        .into()),
    }
}

pub(crate) fn convert_with_vector(selector: &VectorSelectorReq) -> WithVector {
    match selector {
        VectorSelectorReq::All(value) => WithVector::Bool(*value),
        VectorSelectorReq::Names(names) => WithVector::Selector(names.clone()),
    }
}

/// Lower an `ORDER BY` clause to the engine's [`OrderBy`], shared by the query
/// path (`QUERY … ORDER BY`) and the scroll interface (`SCROLL … ORDER BY`).
///
/// `START FROM` accepts the same value kinds the server accepts (integer,
/// float, ISO-8601 datetime); every other plan value fails closed so the bound
/// is never silently dropped.
pub(crate) fn convert_order_by(order_by: &OrderByQuery) -> Result<OrderBy, QqlError> {
    let direction = match order_by.direction.as_deref() {
        None | Some("asc") => Some(Direction::Asc),
        Some("desc") => Some(Direction::Desc),
        Some(other) => {
            return Err(edge_error(format!(
                "unsupported order_by direction '{other}'"
            )));
        }
    };
    let key: JsonPath = serde_json::from_value(serde_json::Value::String(order_by.key.clone()))
        .map_err(|e| edge_error(format!("invalid order_by key: {e}")))?;
    let start_from = order_by
        .start_from
        .as_ref()
        .map(convert_start_from)
        .transpose()?;
    Ok(OrderBy {
        key,
        direction,
        start_from,
    })
}

/// Lower one `START FROM` bound to the engine's typed [`StartFrom`].
fn convert_start_from(value: &Value) -> Result<StartFrom, QqlError> {
    match value {
        Value::Int(n) => Ok(StartFrom::Integer(*n)),
        Value::UInt(n) => i64::try_from(*n)
            .map(StartFrom::Integer)
            .map_err(|_| edge_error(format!("order_by start_from {n} exceeds i64"))),
        Value::Float(f) => Ok(StartFrom::Float(*f)),
        Value::Str(text) => text
            .parse::<qdrant_edge::DateTimeWrapper>()
            .map(StartFrom::Datetime)
            .map_err(|_| {
                edge_error(format!(
                    "order_by start_from '{text}' must be an integer, float, or ISO-8601 datetime"
                ))
            }),
        Value::Param(name, _) => {
            panic!("invariant violation: unbound parameter :{name} reached edge order_by lowering");
        }
        Value::PositionalParam(idx, _) => {
            panic!(
                "invariant violation: unbound positional parameter ?{idx} reached edge order_by lowering"
            );
        }
        other => Err(edge_error(format!(
            "order_by start_from {} must be an integer, float, or ISO-8601 datetime",
            qql_plan::value_error_text(other)
        ))),
    }
}

pub(crate) fn convert_order_by_interface(
    order_by: &OrderByQuery,
) -> Result<OrderByInterface, QqlError> {
    Ok(OrderByInterface::Struct(convert_order_by(order_by)?))
}

pub(crate) fn parse_json_path(path: &str) -> Result<JsonPath, QqlError> {
    serde_json::from_value(serde_json::Value::String(path.to_string()))
        .map_err(|error| edge_error(format!("invalid payload path '{path}': {error}")))
}
