use crate::types::*;
use qql_core::ast::{
    ComparisonOp, FilterExpr, GeoPoint, PointIdPredicate, Value, looks_like_iso_datetime,
};
use qql_core::error::QqlError;

/// Lower a typed AST filter into the transport-neutral `FilterExpression` IR.
pub fn lower_filter(filter: &FilterExpr) -> Result<FilterExpression, QqlError> {
    Ok(match filter {
        FilterExpr::And { operands } => FilterExpression::Compound(FilterCompound {
            must: operands
                .iter()
                .map(lower_clause)
                .collect::<Result<_, _>>()?,
            must_not: Vec::new(),
            should: Vec::new(),
            min_should: None,
        }),
        FilterExpr::Or { operands } => FilterExpression::Compound(FilterCompound {
            must: Vec::new(),
            must_not: Vec::new(),
            should: operands
                .iter()
                .map(lower_clause)
                .collect::<Result<_, _>>()?,
            min_should: None,
        }),
        FilterExpr::Not { operand } => FilterExpression::Compound(FilterCompound {
            must: Vec::new(),
            must_not: vec![lower_clause(operand)?],
            should: Vec::new(),
            min_should: None,
        }),
        // Top-level at-least-N lifts to the compound object form directly:
        // nesting `{"min_should": …}` inside `must` is not a valid Condition.
        FilterExpr::MinShould {
            min_count,
            operands,
        } => FilterExpression::Compound(FilterCompound {
            must: Vec::new(),
            must_not: Vec::new(),
            should: Vec::new(),
            min_should: Some(lower_min_should(*min_count, operands)?),
        }),
        other => FilterExpression::Single(Box::new(lower_clause(other)?)),
    })
}

/// Normalize a single top-level clause into a compound envelope.
///
/// Shard routing is **not** attached to filters. Both REST and gRPC carry
/// routing on the operation request (`shard_key` / `ShardKeySelector`).
pub fn top_level_filter(filter: &FilterExpr) -> Result<FilterExpression, QqlError> {
    Ok(match lower_filter(filter)? {
        FilterExpression::Single(clause) => FilterExpression::Compound(FilterCompound {
            must: vec![*clause],
            must_not: Vec::new(),
            should: Vec::new(),
            min_should: None,
        }),
        compound => compound,
    })
}

fn lower_clause(filter: &FilterExpr) -> Result<FilterClause, QqlError> {
    Ok(match filter {
        FilterExpr::PointId(predicate) => lower_point_id(predicate),
        FilterExpr::Compare { field, op, value } => lower_compare(field, *op, value)?,
        FilterExpr::Between { field, low, high } => lower_between(field, low, high)?,
        FilterExpr::In { field, values } => lower_match_list(field, values, false)?,
        FilterExpr::IsNull { field } => FilterClause::IsNull(IsNullCondition {
            is_null: KeyOnly { key: field.clone() },
        }),
        FilterExpr::IsEmpty { field } => FilterClause::IsEmpty(IsEmptyCondition {
            is_empty: KeyOnly { key: field.clone() },
        }),
        FilterExpr::MatchText { field, text } => field_condition(field, |fc| {
            fc.r#match = Some(MatchValue::Text { text: text.clone() })
        }),
        FilterExpr::MatchAny { field, values } => lower_match_list(field, values, false)?,
        FilterExpr::MatchPhrase { field, text } => field_condition(field, |fc| {
            fc.r#match = Some(MatchValue::Phrase {
                phrase: text.clone(),
            })
        }),
        FilterExpr::MatchPrefix { field, prefix } => field_condition(field, |fc| {
            fc.r#match = Some(MatchValue::Prefix {
                prefix: prefix.clone(),
            })
        }),
        FilterExpr::MatchSubstring { field, substring } => field_condition(field, |fc| {
            fc.r#match = Some(MatchValue::Substring {
                substring: substring.clone(),
            })
        }),
        FilterExpr::MatchTokens { field, text } => field_condition(field, |fc| {
            fc.r#match = Some(MatchValue::TextAny {
                text_any: text.clone(),
            })
        }),
        FilterExpr::MatchExcept { field, values } => lower_match_list(field, values, true)?,
        FilterExpr::MinShould {
            min_count,
            operands,
        } => {
            // A bare `{"min_should": …}` is not a valid nested Condition, so
            // nested occurrences ride the `Filter` variant of `Condition` as a
            // bare `{min_should: …}` object (top-level `MIN SHOULD` lifts to
            // the same compound in `lower_filter`).
            let min_should = lower_min_should(*min_count, operands)?;
            FilterClause::Filter(Box::new(FilterCompound {
                must: Vec::new(),
                must_not: Vec::new(),
                should: Vec::new(),
                min_should: Some(min_should),
            }))
        }
        FilterExpr::Nested { path, filter } => FilterClause::Nested(NestedCondition {
            nested: NestedParams {
                key: path.clone(),
                filter: Box::new(lower_filter(filter)?),
            },
        }),
        FilterExpr::HasVector { name } => FilterClause::HasVector(HasVectorCondition {
            has_vector: name.clone(),
        }),
        FilterExpr::Slice { total, index } => lower_slice(*total, *index)?,
        FilterExpr::ValuesCount { field, op, count } => {
            let mut fc = empty_field_condition(field);
            fc.values_count = Some(values_count_params(*op, *count));
            FilterClause::Field(Box::new(fc))
        }
        FilterExpr::GeoBoundingBox {
            field,
            top_left,
            bottom_right,
        } => field_condition(field, |fc| {
            fc.geo_bounding_box = Some(GeoBoundingBox {
                top_left: geo_point_req(top_left),
                bottom_right: geo_point_req(bottom_right),
            })
        }),
        FilterExpr::GeoRadius {
            field,
            center,
            radius,
        } => field_condition(field, |fc| {
            fc.geo_radius = Some(GeoRadius {
                center: geo_point_req(center),
                radius: *radius,
            })
        }),
        FilterExpr::GeoPolygon {
            field,
            exterior,
            interiors,
        } => field_condition(field, |fc| {
            fc.geo_polygon = Some(GeoPolygon {
                exterior: GeoLineString {
                    points: exterior.iter().map(geo_point_req).collect(),
                },
                interiors: interiors
                    .iter()
                    .map(|ring| GeoLineString {
                        points: ring.iter().map(geo_point_req).collect(),
                    })
                    .collect(),
            })
        }),
        FilterExpr::And { operands } => FilterClause::Filter(Box::new(FilterCompound {
            must: operands
                .iter()
                .map(lower_clause)
                .collect::<Result<_, _>>()?,
            must_not: Vec::new(),
            should: Vec::new(),
            min_should: None,
        })),
        FilterExpr::Or { operands } => FilterClause::Filter(Box::new(FilterCompound {
            must: Vec::new(),
            must_not: Vec::new(),
            should: operands
                .iter()
                .map(lower_clause)
                .collect::<Result<_, _>>()?,
            min_should: None,
        })),
        FilterExpr::Not { operand } => FilterClause::Filter(Box::new(FilterCompound {
            must: Vec::new(),
            must_not: vec![lower_clause(operand)?],
            should: Vec::new(),
            min_should: None,
        })),
    })
}

/// Lower a `MIN SHOULD` clause set, enforcing the OpenAPI `MinShould`
/// `min_count` minimum of 1 (0 would match every point and is never what the
/// statement means).
fn lower_min_should(min_count: u64, operands: &[FilterExpr]) -> Result<MinShould, QqlError> {
    if min_count == 0 {
        return Err(QqlError::validation(
            "QQL-PLAN-MIN-SHOULD",
            "MIN SHOULD requires min_count >= 1",
            None,
        ));
    }
    Ok(MinShould {
        conditions: operands
            .iter()
            .map(lower_clause)
            .collect::<Result<_, _>>()?,
        min_count,
    })
}

/// Lower a deterministic id-space `SLICE` predicate, enforcing the OpenAPI
/// `Slice` bounds (uint32 `total`, `total >= 1`, `index < total`).
fn lower_slice(total: u64, index: u64) -> Result<FilterClause, QqlError> {
    if total == 0 || total > u32::MAX as u64 || index >= total {
        return Err(QqlError::validation(
            "QQL-PLAN-SLICE",
            format!(
                "SLICE requires 1 <= total <= {} and index < total, got total={total}, index={index}",
                u32::MAX
            ),
            None,
        ));
    }
    Ok(FilterClause::Slice(SliceCondition {
        slice: SliceParams { total, index },
    }))
}

fn empty_field_condition(field: &str) -> FieldCondition {
    FieldCondition {
        key: field.into(),
        r#match: None,
        range: None,
        geo_bounding_box: None,
        geo_radius: None,
        geo_polygon: None,
        values_count: None,
        is_empty: None,
        is_null: None,
    }
}

fn field_condition(field: &str, f: impl FnOnce(&mut FieldCondition)) -> FilterClause {
    let mut fc = empty_field_condition(field);
    f(&mut fc);
    FilterClause::Field(Box::new(fc))
}

fn lower_point_id(predicate: &PointIdPredicate) -> FilterClause {
    let ids = match predicate {
        PointIdPredicate::Eq(id) => vec![point_id_req_typed(id)],
        PointIdPredicate::In(ids) => ids.iter().map(point_id_req_typed).collect(),
    };
    FilterClause::HasId(HasIdCondition { has_id: ids })
}

fn lower_compare(field: &str, op: ComparisonOp, value: &Value) -> Result<FilterClause, QqlError> {
    if op == ComparisonOp::Eq {
        // Qdrant `match` rejects floats at runtime (MatchInterface has no
        // float variant); exact float equality is `range` with gte == lte.
        if let Value::Float(_) = value {
            let bound = range_bound(value)?;
            return Ok(field_condition(field, |fc| {
                fc.range = Some(RangeParams {
                    gt: None,
                    gte: Some(bound.clone()),
                    lt: None,
                    lte: Some(bound),
                })
            }));
        }
        // `ValueVariants` (REST) and the gRPC/edge `Match` integer are int64:
        // a `u64` above `i64::MAX` cannot be represented by any transport, and
        // widening it to a double range would round above 2^53. Fail closed
        // instead of shipping a body the backend rejects.
        if let Value::UInt(n) = value
            && i64::try_from(*n).is_err()
        {
            return Err(oversized_match_error(value));
        }
        return Ok(field_condition(field, |fc| {
            fc.r#match = Some(MatchValue::Value {
                value: value.clone(),
            })
        }));
    }
    let range = comparison_range(op, value)?;
    Ok(field_condition(field, |fc| {
        fc.range = Some(range);
    }))
}

fn lower_between(field: &str, low: &Value, high: &Value) -> Result<FilterClause, QqlError> {
    let gte = range_bound(low)?;
    let lte = range_bound(high)?;
    Ok(field_condition(field, |fc| {
        fc.range = Some(RangeParams {
            gt: None,
            gte: Some(gte),
            lt: None,
            lte: Some(lte),
        })
    }))
}

/// Element kind an OpenAPI `AnyVariants` / gRPC `Match` list can carry:
/// `string[]` or `int64[]` only — no floats, bools, nulls, or mixed lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MatchListKind {
    String,
    Integer,
}

/// One match-list entry's canonical kind + key (for duplicate detection).
fn match_list_entry(value: &Value) -> Result<(MatchListKind, String), QqlError> {
    match value {
        Value::Str(s) => Ok((MatchListKind::String, format!("s:{s}"))),
        Value::Int(n) => Ok((MatchListKind::Integer, format!("i:{n}"))),
        Value::UInt(n) if i64::try_from(*n).is_ok() => {
            Ok((MatchListKind::Integer, format!("i:{n}")))
        }
        _ => Err(match_list_entry_error(value)),
    }
}

/// Structured error for a match-list entry no transport can represent.
fn match_list_entry_error(value: &Value) -> QqlError {
    let message = if matches!(value, Value::UInt(_)) {
        format!(
            "match list entry {} is above the int64 range match lists support; use a range filter",
            crate::value_serde::value_error_text(value)
        )
    } else {
        format!(
            "match list entry {} cannot be represented on any transport: match lists are \
             homogeneous string or int64 arrays; use a range filter for floats",
            crate::value_serde::value_error_text(value)
        )
    };
    QqlError::validation("QQL-PLAN-MATCH-TYPE", message, value.param_span())
}

/// Structured error for an oversized single `=` match value.
fn oversized_match_error(value: &Value) -> QqlError {
    QqlError::validation(
        "QQL-PLAN-MATCH-TYPE",
        format!(
            "match value {} is above the int64 range match values support; use a range filter",
            crate::value_serde::value_error_text(value)
        ),
        value.param_span(),
    )
}

/// Lower an `IN` / `MATCH ANY` / `MATCH EXCEPT` value list.
///
/// OpenAPI `AnyVariants` is `string[] (uniqueItems) | int64[] (uniqueItems)`;
/// the gRPC/edge `Match` carries the same homogeneous string-or-int64 pair.
/// Floats, bools, nulls, mixed kinds, and oversized `u64` produce a stable
/// plan error (`QQL-PLAN-MATCH-TYPE`) instead of a schema-invalid body some
/// transports reject and others reinterpret. Duplicate entries are valid SQL
/// (`x IN ('a', 'b', 'a')`), so they are deduped order-preservingly: the wire
/// list keeps the first occurrence of each value and satisfies `uniqueItems`.
fn lower_match_list(field: &str, values: &[Value], except: bool) -> Result<FilterClause, QqlError> {
    let mut kind: Option<MatchListKind> = None;
    let mut seen = alloc::collections::BTreeSet::new();
    let mut lowered: Vec<Value> = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        let (entry_kind, key) = match_list_entry(value)?;
        match kind {
            None => kind = Some(entry_kind),
            Some(known) if known != entry_kind => {
                return Err(QqlError::validation(
                    "QQL-PLAN-MATCH-TYPE",
                    format!(
                        "match list mixes strings and integers at entry {} ({}): match lists must \
                         be all strings or all integers",
                        index + 1,
                        crate::value_serde::value_error_text(value)
                    ),
                    value.param_span(),
                ));
            }
            Some(_) => {}
        }
        if seen.insert(key) {
            lowered.push(value.clone());
        }
    }
    Ok(field_condition(field, |fc| {
        fc.r#match = Some(if except {
            MatchValue::Except { except: lowered }
        } else {
            MatchValue::Any { any: lowered }
        })
    }))
}

fn comparison_range(op: ComparisonOp, value: &Value) -> Result<RangeParams, QqlError> {
    let bound = range_bound(value)?;
    Ok(match op {
        ComparisonOp::Gt => RangeParams {
            gt: Some(bound),
            gte: None,
            lt: None,
            lte: None,
        },
        ComparisonOp::Gte => RangeParams {
            gt: None,
            gte: Some(bound),
            lt: None,
            lte: None,
        },
        ComparisonOp::Lt => RangeParams {
            gt: None,
            gte: None,
            lt: Some(bound),
            lte: None,
        },
        ComparisonOp::Lte => RangeParams {
            gt: None,
            gte: None,
            lt: None,
            lte: Some(bound),
        },
        // `lower_compare` diverts `Eq` before this point, so this arm is a
        // drift guard, not a live path. Lower equality as an exact range
        // (`gte == lte`), mirroring the float-`Eq` handling in
        // `lower_compare` and the `Eq` arm of `values_count_params`.
        ComparisonOp::Eq => RangeParams {
            gt: None,
            gte: Some(bound.clone()),
            lt: None,
            lte: Some(bound),
        },
    })
}

/// Convert a filter `Value` into a typed range bound.
///
/// The parser rejects bool/null/array/object literals as inequality and
/// `BETWEEN` bounds, and both `plan()` (`ensure_no_unbound_params`) and
/// `plan_template()` reject unbound placeholders before lowering. A *bound*
/// placeholder resolving to a mistyped value (`bind_value` substitutes
/// blindly) is a type error at the placeholder, so it fails here with
/// `QQL-PLAN-RANGE-TYPE` instead of stringifying into a bound that matches
/// wrong rows or 400s downstream.
fn range_bound(value: &Value) -> Result<PlanRangeBound, QqlError> {
    // JSON has no NaN/infinity: a non-finite bound would serialize as `null`
    // and compare against null-valued rows instead of failing.
    crate::value_serde::validate_finite_value(value)?;
    Ok(match value {
        Value::Int(n) => PlanRangeBound::Int(*n),
        // The parser only produces `UInt` for literals overflowing `i64`;
        // small programmatic values keep their integer wire shape, huge ones
        // ride a double like the f64-based edge/gRPC paths already do.
        Value::UInt(n) => i64::try_from(*n)
            .map(PlanRangeBound::Int)
            .unwrap_or(PlanRangeBound::Float(*n as f64)),
        Value::Float(f) => PlanRangeBound::Float(*f),
        // Same split the formula parser uses for `DATETIME('…')` versus a
        // variable (`parse_formula_string`): ISO-looking strings are datetime
        // bounds, everything else opaque text. The original text is preserved
        // either way — never parsed into a timestamp.
        Value::Str(s) => {
            if looks_like_iso_datetime(s) {
                PlanRangeBound::DateTime(s.clone())
            } else {
                PlanRangeBound::Text(s.clone())
            }
        }
        // Unreachable through the supported entry points (see above);
        // mirrors the boundary-serialization invariant panic for unbound placeholders.
        Value::Param(name, _) => {
            panic!("invariant violation: unbound parameter :{name} reached range lowering");
        }
        Value::PositionalParam(idx, _) => {
            panic!(
                "invariant violation: unbound positional parameter ?{idx} reached range lowering"
            );
        }
        // Parser-rejected literals, reachable only as a bound placeholder's
        // resolved value: a type error at the placeholder.
        other => {
            return Err(QqlError::validation(
                "QQL-PLAN-RANGE-TYPE",
                format!(
                    "range bound has non-scalar value {other:?}; expected a number, string, or datetime"
                ),
                value.param_span(),
            ));
        }
    })
}

fn values_count_params(op: ComparisonOp, count: u64) -> ValuesCountParams {
    match op {
        ComparisonOp::Gt => ValuesCountParams {
            gt: Some(count),
            gte: None,
            lt: None,
            lte: None,
        },
        ComparisonOp::Gte => ValuesCountParams {
            gt: None,
            gte: Some(count),
            lt: None,
            lte: None,
        },
        ComparisonOp::Lt => ValuesCountParams {
            gt: None,
            gte: None,
            lt: Some(count),
            lte: None,
        },
        ComparisonOp::Lte => ValuesCountParams {
            gt: None,
            gte: None,
            lt: None,
            lte: Some(count),
        },
        ComparisonOp::Eq => ValuesCountParams {
            gt: None,
            gte: Some(count),
            lt: None,
            lte: Some(count),
        },
    }
}

/// Map an AST point ID to its typed plan representation.
pub fn point_id_req_typed(id: &qql_core::ast::PointId) -> crate::semantic::PlanPointId {
    crate::semantic::PlanPointId::from(id)
}

fn geo_point_req(point: &GeoPoint) -> crate::types::GeoPoint {
    crate::types::GeoPoint {
        lat: point.lat,
        lon: point.lon,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn assert_json(lowered: &FilterExpression, expected: serde_json::Value) {
        let json = serde_json::to_value(lowered).unwrap();
        assert_eq!(json, expected);
    }

    #[test]
    fn top_level_filter_normalizes_single_clause() {
        // Guards the replacement for the removed `top_level_filter_with_shard`:
        // a single clause lowers to a compound envelope, and shard routing stays
        // on the operation request (never on the filter).
        let f = FilterExpr::Compare {
            field: "status".into(),
            op: ComparisonOp::Eq,
            value: Value::Str("active".into()),
        };
        assert_json(
            &top_level_filter(&f).unwrap(),
            json!({"must": [{"key": "status", "match": {"value": "active"}}]}),
        );
    }

    #[test]
    fn eq_comparison() {
        let f = FilterExpr::Compare {
            field: "status".into(),
            op: ComparisonOp::Eq,
            value: Value::Str("active".into()),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "status", "match": {"value": "active"}}),
        );
    }

    #[test]
    fn eq_float_lowers_to_range() {
        // Qdrant `match` has no float variant; exact float equality must be
        // `range` with gte == lte or the backend 400s (MatchInterface).
        let f = FilterExpr::Compare {
            field: "rating".into(),
            op: ComparisonOp::Eq,
            value: Value::Float(4.5),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "rating", "range": {"gte": 4.5, "lte": 4.5}}),
        );
    }

    #[test]
    fn comparison_range_eq_is_an_exact_range() {
        // Drift guard for the `Eq` fallback in `comparison_range`
        // (`lower_compare` diverts `Eq` first): equality must lower to an
        // exact range, never panic.
        let range = comparison_range(ComparisonOp::Eq, &Value::Int(5)).unwrap();
        let json = serde_json::to_value(&range).unwrap();
        assert_eq!(json, json!({"gte": 5, "lte": 5}));
    }

    #[test]
    fn range_gt() {
        let f = FilterExpr::Compare {
            field: "count".into(),
            op: ComparisonOp::Gt,
            value: Value::Int(5),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "count", "range": {"gt": 5}}),
        );
    }

    #[test]
    fn mistyped_bound_placeholder_fails_closed() {
        // A bool can only reach range lowering as a bound placeholder's
        // resolved value; it must error, never stringify into a bound.
        let f = FilterExpr::Compare {
            field: "age".into(),
            op: ComparisonOp::Gt,
            value: Value::Bool(true),
        };
        let err = lower_filter(&f).unwrap_err();
        assert_eq!(err.code, "QQL-PLAN-RANGE-TYPE");
    }

    #[test]
    fn point_id_eq() {
        let f = FilterExpr::PointId(PointIdPredicate::Eq(qql_core::ast::PointId::Number(42)));
        assert_json(&lower_filter(&f).unwrap(), json!({"has_id": [42]}));
    }

    #[test]
    fn point_id_in() {
        let f = FilterExpr::PointId(PointIdPredicate::In(vec![
            qql_core::ast::PointId::Number(1),
            qql_core::ast::PointId::String("uuid".into()),
        ]));
        assert_json(&lower_filter(&f).unwrap(), json!({"has_id": [1, "uuid"]}));
    }

    #[test]
    fn match_text() {
        let f = FilterExpr::MatchText {
            field: "title".into(),
            text: "search".into(),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "title", "match": {"text": "search"}}),
        );
    }

    #[test]
    fn match_phrase() {
        let f = FilterExpr::MatchPhrase {
            field: "content".into(),
            text: "exact match".into(),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "content", "match": {"phrase": "exact match"}}),
        );
    }

    #[test]
    fn match_prefix() {
        let f = FilterExpr::MatchPrefix {
            field: "title".into(),
            prefix: "Comp".into(),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "title", "match": {"prefix": "Comp"}}),
        );
    }

    #[test]
    fn match_any() {
        let f = FilterExpr::MatchAny {
            field: "tags".into(),
            values: vec![Value::Str("rust".into()), Value::Str("go".into())],
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "tags", "match": {"any": ["rust", "go"]}}),
        );
    }

    #[test]
    fn match_tokens_lowers_to_text_any() {
        let f = FilterExpr::MatchTokens {
            field: "title".into(),
            text: "red shoes".into(),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "title", "match": {"text_any": "red shoes"}}),
        );
    }

    #[test]
    fn match_except() {
        let f = FilterExpr::MatchExcept {
            field: "tags".into(),
            values: vec![Value::Str("red".into()), Value::Str("blue".into())],
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "tags", "match": {"except": ["red", "blue"]}}),
        );
    }

    #[test]
    fn match_except_integer_values() {
        let f = FilterExpr::MatchExcept {
            field: "code".into(),
            values: vec![Value::Int(1), Value::Int(2)],
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "code", "match": {"except": [1, 2]}}),
        );
    }

    #[test]
    fn min_should_lowers_to_object_form() {
        let f = FilterExpr::MinShould {
            min_count: 2,
            operands: vec![
                FilterExpr::Compare {
                    field: "a".into(),
                    op: ComparisonOp::Eq,
                    value: Value::Int(1),
                },
                FilterExpr::Compare {
                    field: "b".into(),
                    op: ComparisonOp::Eq,
                    value: Value::Int(2),
                },
            ],
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"min_should": {"conditions": [
                {"key": "a", "match": {"value": 1}},
                {"key": "b", "match": {"value": 2}}
            ], "min_count": 2}}),
        );
    }

    #[test]
    fn uint_value_within_i64_serializes_as_json_number() {
        let f = FilterExpr::Compare {
            field: "big".into(),
            op: ComparisonOp::Eq,
            value: Value::UInt(42),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "big", "match": {"value": 42}}),
        );
    }

    #[test]
    fn uint_value_above_i64_fails_closed() {
        // OpenAPI `ValueVariants` / gRPC `Match` integers are int64: a u64
        // above `i64::MAX` has no wire representation and must not be shipped
        // as a schema-invalid number (nor rounded through a double range).
        let f = FilterExpr::Compare {
            field: "big".into(),
            op: ComparisonOp::Eq,
            value: Value::UInt(18446744073709551615),
        };
        let err = lower_filter(&f).unwrap_err();
        assert_eq!(err.code, "QQL-PLAN-MATCH-TYPE");
        assert!(err.message.contains("18446744073709551615"), "{err:?}");
    }

    #[test]
    fn float_lists_fail_closed() {
        // `AnyVariants` is `string[] | int64[]`; the `=` path already lowers
        // floats to an exact range, so lists must reject them too instead of
        // emitting a schema-invalid `any` / `except` array.
        let cases = [
            FilterExpr::In {
                field: "price".into(),
                values: vec![Value::Float(4.5), Value::Float(9.9)],
            },
            FilterExpr::MatchAny {
                field: "price".into(),
                values: vec![Value::Float(4.5)],
            },
            FilterExpr::MatchExcept {
                field: "price".into(),
                values: vec![Value::Float(4.5)],
            },
        ];
        for filter in cases {
            let err = lower_filter(&filter).unwrap_err();
            assert_eq!(err.code, "QQL-PLAN-MATCH-TYPE", "{filter:?}");
        }
    }

    #[test]
    fn mixed_match_lists_fail_closed() {
        let f = FilterExpr::In {
            field: "code".into(),
            values: vec![Value::Str("a".into()), Value::Int(1)],
        };
        let err = lower_filter(&f).unwrap_err();
        assert_eq!(err.code, "QQL-PLAN-MATCH-TYPE");
        assert!(err.message.contains("mixes"), "{err:?}");
    }

    #[test]
    fn duplicate_match_lists_dedupe_in_order() {
        // SQL allows `x IN ('a', 'b', 'a')`; the wire list is a set
        // (`uniqueItems`), so duplicates collapse to the first occurrence
        // without reordering the rest.
        let f = FilterExpr::MatchAny {
            field: "code".into(),
            values: vec![
                Value::Int(2),
                Value::Int(1),
                Value::Int(2),
                Value::Int(3),
                Value::Int(1),
            ],
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "code", "match": {"any": [2, 1, 3]}}),
        );

        // `Int(1)` and a small `UInt(1)` are the same wire integer: the first
        // spelling wins, the duplicate is dropped.
        let f = FilterExpr::In {
            field: "code".into(),
            values: vec![Value::Int(1), Value::UInt(1)],
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "code", "match": {"any": [1]}}),
        );

        // `MATCH EXCEPT` dedupes through the same path.
        let f = FilterExpr::MatchExcept {
            field: "tag".into(),
            values: vec![
                Value::Str("old".into()),
                Value::Str("stale".into()),
                Value::Str("old".into()),
            ],
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "tag", "match": {"except": ["old", "stale"]}}),
        );
    }

    #[test]
    fn oversized_uint_list_entries_fail_closed() {
        let f = FilterExpr::In {
            field: "code".into(),
            values: vec![Value::Int(1), Value::UInt(i64::MAX as u64 + 1)],
        };
        let err = lower_filter(&f).unwrap_err();
        assert_eq!(err.code, "QQL-PLAN-MATCH-TYPE");
        assert!(err.message.contains("int64"), "{err:?}");
    }

    #[test]
    fn bool_list_entries_fail_closed() {
        // `AnyVariants` has no bool array arm.
        let f = FilterExpr::MatchAny {
            field: "flag".into(),
            values: vec![Value::Bool(true)],
        };
        assert_eq!(lower_filter(&f).unwrap_err().code, "QQL-PLAN-MATCH-TYPE");
    }

    #[test]
    fn string_range_bounds_pass_through() {
        let f = FilterExpr::Compare {
            field: "name".into(),
            op: ComparisonOp::Gt,
            value: Value::Str("m".into()),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "name", "range": {"gt": "m"}}),
        );
    }

    #[test]
    fn not_simple() {
        let f = FilterExpr::Not {
            operand: Box::new(FilterExpr::Compare {
                field: "status".into(),
                op: ComparisonOp::Eq,
                value: Value::Str("deleted".into()),
            }),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"must_not": [{"key": "status", "match": {"value": "deleted"}}]}),
        );
    }

    #[test]
    fn not_compound() {
        let f = FilterExpr::Not {
            operand: Box::new(FilterExpr::And {
                operands: vec![
                    FilterExpr::Compare {
                        field: "a".into(),
                        op: ComparisonOp::Eq,
                        value: Value::Bool(true),
                    },
                    FilterExpr::Compare {
                        field: "b".into(),
                        op: ComparisonOp::Gt,
                        value: Value::Int(10),
                    },
                ],
            }),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"must_not": [{"must": [
                {"key": "a", "match": {"value": true}},
                {"key": "b", "range": {"gt": 10}}
            ]}]}),
        );
    }

    #[test]
    fn not_in() {
        let f = FilterExpr::Not {
            operand: Box::new(FilterExpr::In {
                field: "tag".into(),
                values: vec![Value::Str("old".into())],
            }),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"must_not": [{"key": "tag", "match": {"any": ["old"]}}]}),
        );
    }

    #[test]
    fn is_null() {
        let f = FilterExpr::IsNull {
            field: "desc".into(),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"is_null": {"key": "desc"}}),
        );
    }

    #[test]
    fn is_empty() {
        let f = FilterExpr::IsEmpty {
            field: "tags".into(),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"is_empty": {"key": "tags"}}),
        );
    }

    #[test]
    fn has_vector() {
        let f = FilterExpr::HasVector {
            name: "dense".into(),
        };
        assert_json(&lower_filter(&f).unwrap(), json!({"has_vector": "dense"}));
    }

    #[test]
    fn slice_condition() {
        let f = FilterExpr::Slice { total: 4, index: 1 };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"slice": {"total": 4, "index": 1}}),
        );
    }

    #[test]
    fn slice_bounds_fail_closed() {
        // OpenAPI `Slice`: uint32, total >= 1, index < total.
        for filter in [
            FilterExpr::Slice { total: 0, index: 0 },
            FilterExpr::Slice {
                total: u32::MAX as u64 + 1,
                index: 0,
            },
            FilterExpr::Slice { total: 4, index: 4 },
        ] {
            let err = lower_filter(&filter).unwrap_err();
            assert_eq!(err.code, "QQL-PLAN-SLICE", "{filter:?}");
        }
    }

    #[test]
    fn min_should_zero_fails_closed() {
        // OpenAPI `MinShould.min_count` minimum is 1; 0 would match every
        // point and is never what the statement means.
        let nested = FilterExpr::MinShould {
            min_count: 0,
            operands: vec![FilterExpr::Compare {
                field: "a".into(),
                op: ComparisonOp::Eq,
                value: Value::Int(1),
            }],
        };
        let err = lower_filter(&nested).unwrap_err();
        assert_eq!(err.code, "QQL-PLAN-MIN-SHOULD");
        assert!(err.message.contains("min_count"), "{err:?}");

        let top = FilterExpr::Not {
            operand: Box::new(FilterExpr::MinShould {
                min_count: 0,
                operands: vec![],
            }),
        };
        assert_eq!(lower_filter(&top).unwrap_err().code, "QQL-PLAN-MIN-SHOULD");
    }

    #[test]
    fn non_finite_range_bound_fails_closed() {
        // JSON has no NaN; the boundary renderer would emit `null` and match
        // null-valued rows instead of failing.
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let f = FilterExpr::Compare {
                field: "x".into(),
                op: ComparisonOp::Gt,
                value: Value::Float(value),
            };
            let err = lower_filter(&f).unwrap_err();
            assert_eq!(err.code, "QQL-PLAN-NON-FINITE", "{value}");
        }
    }

    #[test]
    fn and_conjunction() {
        let f = FilterExpr::And {
            operands: vec![
                FilterExpr::Compare {
                    field: "a".into(),
                    op: ComparisonOp::Eq,
                    value: Value::Bool(true),
                },
                FilterExpr::Compare {
                    field: "b".into(),
                    op: ComparisonOp::Gt,
                    value: Value::Int(0),
                },
            ],
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"must": [
                {"key": "a", "match": {"value": true}},
                {"key": "b", "range": {"gt": 0}}
            ]}),
        );
    }

    #[test]
    fn between() {
        let f = FilterExpr::Between {
            field: "age".into(),
            low: Value::Int(18),
            high: Value::Int(65),
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "age", "range": {"gte": 18, "lte": 65}}),
        );
    }

    #[test]
    fn values_count() {
        let f = FilterExpr::ValuesCount {
            field: "tags".into(),
            op: ComparisonOp::Gt,
            count: 3,
        };
        assert_json(
            &lower_filter(&f).unwrap(),
            json!({"key": "tags", "values_count": {"gt": 3}}),
        );
    }

    #[test]
    fn nested() {
        let f = FilterExpr::Nested {
            path: "comments".into(),
            filter: Box::new(FilterExpr::Compare {
                field: "author".into(),
                op: ComparisonOp::Eq,
                value: Value::Str("alice".into()),
            }),
        };
        let json = serde_json::to_value(lower_filter(&f).unwrap()).unwrap();
        assert_eq!(json["nested"]["key"], "comments");
        assert_eq!(
            json["nested"]["filter"],
            json!({"key": "author", "match": {"value": "alice"}})
        );
    }

    #[test]
    fn geo_radius() {
        let f = FilterExpr::GeoRadius {
            field: "loc".into(),
            center: qql_core::ast::GeoPoint {
                lat: 52.5,
                lon: 13.4,
            },
            radius: 1000.0,
        };
        let json = serde_json::to_value(lower_filter(&f).unwrap()).unwrap();
        assert_eq!(json["key"], "loc");
        assert_eq!(json["geo_radius"]["radius"], 1000.0);
    }

    #[test]
    fn geo_bbox() {
        let f = FilterExpr::GeoBoundingBox {
            field: "area".into(),
            top_left: qql_core::ast::GeoPoint { lat: 1.0, lon: 2.0 },
            bottom_right: qql_core::ast::GeoPoint { lat: 3.0, lon: 4.0 },
        };
        let json = serde_json::to_value(lower_filter(&f).unwrap()).unwrap();
        assert_eq!(json["key"], "area");
        assert_eq!(json["geo_bounding_box"]["top_left"]["lat"], 1.0);
    }

    #[test]
    fn geo_polygon() {
        let f = FilterExpr::GeoPolygon {
            field: "area".into(),
            exterior: vec![
                qql_core::ast::GeoPoint {
                    lat: -70.0,
                    lon: -70.0,
                },
                qql_core::ast::GeoPoint {
                    lat: 60.0,
                    lon: -70.0,
                },
                qql_core::ast::GeoPoint {
                    lat: 60.0,
                    lon: 60.0,
                },
                qql_core::ast::GeoPoint {
                    lat: -70.0,
                    lon: 60.0,
                },
            ],
            interiors: vec![vec![
                qql_core::ast::GeoPoint {
                    lat: -50.0,
                    lon: -50.0,
                },
                qql_core::ast::GeoPoint {
                    lat: 50.0,
                    lon: -50.0,
                },
                qql_core::ast::GeoPoint {
                    lat: 50.0,
                    lon: 50.0,
                },
                qql_core::ast::GeoPoint {
                    lat: -50.0,
                    lon: 50.0,
                },
            ]],
        };
        let json = serde_json::to_value(lower_filter(&f).unwrap()).unwrap();
        assert_eq!(json["key"], "area");
        let polygon = &json["geo_polygon"];
        assert_eq!(polygon["exterior"]["points"][0]["lat"], -70.0);
        assert_eq!(polygon["exterior"]["points"][0]["lon"], -70.0);
        assert_eq!(polygon["exterior"]["points"].as_array().unwrap().len(), 4);
        assert_eq!(polygon["interiors"].as_array().unwrap().len(), 1);
        assert_eq!(
            polygon["interiors"][0]["points"].as_array().unwrap().len(),
            4
        );
    }
}
