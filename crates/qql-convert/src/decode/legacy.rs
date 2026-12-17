//! Legacy (pre-Query-API) read routes: search / recommend / discover.
//!
//! Older Qdrant SDKs still call `POST …/points/search`, `…/recommend`, and
//! `…/discover` (plus their `/batch` and `/groups` variants). QQL has no
//! legacy statement: each body is rewritten into the equivalent
//! `QueryRequest` and decoded by the strict Query-API decoders, so the emitted
//! QQL plans to `/points/query` (or `/query/groups`, `/query/batch`).
//!
//! Unlike bare-body detection, these routes are unambiguous: unknown fields
//! fail closed instead of being dropped.

use serde_json::{Map, Value};

use crate::ConvertError;
use crate::decode::{DecodeCtx, batch, query};
use crate::json::{self, child, index, invalid};
use qql_core::ast::Stmt;

/// Which legacy request schema a route carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacyKind {
    /// `SearchRequest`: top-level `vector` (plain or `{name, vector}`).
    Search,
    /// `RecommendRequest`: `positive` / `negative` / `strategy`.
    Recommend,
    /// `DiscoverRequest`: `target` / `context`.
    Discover,
}

/// Route shape: single request, `/batch`, or `/groups`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacyShape {
    /// One request → one `QUERY`.
    Single,
    /// `{searches: [...]}` → one query `BATCH` block.
    Batch,
    /// Grouped request → `QUERY … GROUP BY`.
    Groups,
}

/// Fields every legacy read schema shares with `QueryRequest`.
const COMMON: &[&str] = &[
    "filter",
    "params",
    "limit",
    "offset",
    "with_payload",
    "with_vector",
    "score_threshold",
    "shard_key",
];

/// Extra fields accepted on `/groups` routes.
const GROUPS: &[&str] = &["group_by", "group_size", "with_lookup"];

/// Decode a legacy route body into statements.
pub(crate) fn decode(
    kind: LegacyKind,
    shape: LegacyShape,
    body: &Value,
    ctx: DecodeCtx<'_>,
) -> Result<Vec<Stmt>, ConvertError> {
    match shape {
        LegacyShape::Single => {
            let rewritten = query_body(kind, false, body, "body")?;
            Ok(vec![Stmt::Query(Box::new(query::query_request(
                &rewritten, ctx,
            )?))])
        }
        LegacyShape::Groups => {
            let rewritten = query_body(kind, true, body, "body")?;
            Ok(vec![Stmt::Query(Box::new(query::query_groups_request(
                &rewritten, ctx,
            )?))])
        }
        LegacyShape::Batch => {
            let path = "body";
            let obj = json::object(body, path)?;
            json::reject_unknown(obj, path, &["searches"])?;
            let searches_path = child(path, "searches");
            let searches = json::array(json::required(obj, "searches", path)?, &searches_path)?;
            let rewritten = searches
                .iter()
                .enumerate()
                .map(|(i, search)| query_body(kind, false, search, &index(&searches_path, i)))
                .collect::<Result<Vec<_>, _>>()?;
            let body = serde_json::json!({ "searches": rewritten });
            batch::query_batch(&body, ctx)
        }
    }
}

/// Rewrite one legacy request object into a `QueryRequest` object.
pub(crate) fn query_body(
    kind: LegacyKind,
    grouped: bool,
    body: &Value,
    path: &str,
) -> Result<Value, ConvertError> {
    let obj = json::object(body, path)?;
    let specific: &[&str] = match kind {
        LegacyKind::Search => &["vector"],
        LegacyKind::Recommend => &["positive", "negative", "strategy", "using", "lookup_from"],
        LegacyKind::Discover => &["target", "context", "using", "lookup_from"],
    };
    let mut known: Vec<&str> = COMMON.iter().chain(specific).copied().collect();
    if grouped {
        known.extend_from_slice(GROUPS);
    }
    json::reject_unknown(obj, path, &known)?;

    let mut out = Map::new();
    for key in COMMON
        .iter()
        .chain(if grouped { GROUPS } else { &[] })
        .chain(&["using", "lookup_from"])
    {
        if let Some(value) = obj.get(*key) {
            out.insert((*key).to_string(), value.clone());
        }
    }
    let query = match kind {
        LegacyKind::Search => {
            let vector = json::required(obj, "vector", path)?;
            let (using, nearest) = split_named_vector(vector, &child(path, "vector"))?;
            if let Some(using) = using {
                out.insert("using".to_string(), Value::String(using));
            }
            serde_json::json!({ "nearest": nearest })
        }
        LegacyKind::Recommend => {
            if !obj.contains_key("positive") && !obj.contains_key("negative") {
                return Err(invalid(
                    path,
                    "recommend request requires 'positive' or 'negative' examples",
                ));
            }
            serde_json::json!({ "recommend": pick(obj, &["positive", "negative", "strategy"]) })
        }
        LegacyKind::Discover => {
            json::required(obj, "target", path)?;
            json::required(obj, "context", path)?;
            serde_json::json!({ "discover": pick(obj, &["target", "context"]) })
        }
    };
    out.insert("query".to_string(), query);
    Ok(Value::Object(out))
}

/// Copy the present `keys` of `obj` into a new object.
fn pick(obj: &Map<String, Value>, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|key| obj.get(*key).map(|v| ((*key).to_string(), v.clone())))
            .collect(),
    )
}

/// Legacy `NamedVectorStruct`: a plain vector, or `{name, vector}` naming the
/// target vector (which becomes the Query API's `using`).
fn split_named_vector(vector: &Value, path: &str) -> Result<(Option<String>, Value), ConvertError> {
    match vector {
        Value::Object(named) if named.contains_key("name") => {
            json::reject_unknown(named, path, &["name", "vector"])?;
            let name = json::required_str(named, "name", path)?;
            let inner = json::required(named, "vector", path)?;
            Ok((Some(name), inner.clone()))
        }
        other => Ok((None, other.clone())),
    }
}
