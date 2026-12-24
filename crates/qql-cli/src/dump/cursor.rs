//! Scroll page extraction and point ID parsing for scroll pagination.

use std::error::Error;

use qql::executor::BackendResponse;
use qql_plan::semantic::PlanPointId;
use serde_json::Value;

/// Extract JSON points from a typed scroll response.
///
/// The transport-neutral [`ExecData::Hits`](qql::executor::ExecData::Hits)
/// IR does not carry Qdrant's `next_page_offset` (REST, gRPC, and edge all
/// drop it), so [`ScrollPages`](super::ScrollPages) paginates from the last
/// point id and removes the inclusive-offset repeat itself.
///
/// A hit that fails to serialize is an error, never a silently dropped point.
pub fn extract_scroll_page(response: &BackendResponse) -> Result<Vec<Value>, Box<dyn Error>> {
    let Some(hits) = response.data.hits() else {
        return Ok(Vec::new());
    };
    hits.iter()
        .map(|hit| {
            serde_json::to_value(hit).map_err(|err| -> Box<dyn Error> {
                format!("failed to serialize scroll point {:?}: {err}", hit.id).into()
            })
        })
        .collect()
}

/// Convert a JSON number or string point identifier to typed `PlanPointId`.
pub fn json_to_plan_point_id(v: &Value) -> Option<PlanPointId> {
    match v {
        Value::Number(n) => n.as_u64().map(PlanPointId::Number),
        Value::String(s) => Some(PlanPointId::String(s.clone())),
        _ => None,
    }
}
