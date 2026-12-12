use super::AstLowerer;
use super::helpers::point_id_from_value;
use crate::ast::{ComparisonOp, FilterExpr, GeoPoint, PointIdPredicate, Value};
use crate::error::{QqlError, Span};
use crate::token::TokenKind;
use alloc::boxed::Box;
use alloc::vec::Vec;

impl<'a> AstLowerer<'a> {
    pub fn parse_filter_expr(&mut self) -> Result<FilterExpr, QqlError> {
        let first = self.parse_filter_and()?;
        if self.peek()?.kind != TokenKind::Or {
            return Ok(first);
        }
        let mut operands = alloc::vec![first];
        while self.peek()?.kind == TokenKind::Or {
            self.advance()?;
            operands.push(self.parse_filter_and()?);
        }
        Ok(FilterExpr::Or { operands })
    }

    fn parse_filter_and(&mut self) -> Result<FilterExpr, QqlError> {
        let first = self.parse_filter_not()?;
        if self.peek()?.kind != TokenKind::And {
            return Ok(first);
        }
        let mut operands = alloc::vec![first];
        while self.peek()?.kind == TokenKind::And {
            self.advance()?;
            operands.push(self.parse_filter_not()?);
        }
        Ok(FilterExpr::And { operands })
    }

    fn parse_filter_not(&mut self) -> Result<FilterExpr, QqlError> {
        if self.peek()?.kind == TokenKind::Not {
            self.advance()?;
            return Ok(FilterExpr::Not {
                operand: Box::new(self.parse_filter_not()?),
            });
        }
        self.parse_filter_primary()
    }

    fn parse_filter_primary(&mut self) -> Result<FilterExpr, QqlError> {
        if self.peek()?.kind == TokenKind::Lparen {
            self.advance()?;
            let expression = self.parse_filter_expr()?;
            self.expect(TokenKind::Rparen)?;
            return Ok(expression);
        }
        if self.peek()?.kind == TokenKind::Nested {
            self.advance()?;
            self.expect(TokenKind::Lparen)?;
            let path = self.parse_string()?;
            self.expect(TokenKind::Comma)?;
            let filter = self.parse_filter_expr()?;
            self.expect(TokenKind::Rparen)?;
            return Ok(FilterExpr::Nested {
                path,
                filter: Box::new(filter),
            });
        }
        if self.peek()?.kind == TokenKind::HasVector {
            self.advance()?;
            return Ok(FilterExpr::HasVector {
                name: self.parse_identifier()?,
            });
        }
        if self.peek()?.kind == TokenKind::Slice {
            let start = self.peek()?.span;
            self.advance()?;
            self.expect(TokenKind::Lparen)?;
            let total = self.parse_non_negative_u64("SLICE")?;
            self.expect(TokenKind::Comma)?;
            let index = self.parse_non_negative_u64("SLICE")?;
            self.expect(TokenKind::Rparen)?;
            if total == 0 {
                return Err(QqlError::validation(
                    "QQL-VALIDATION-SLICE",
                    "SLICE total must be >= 1",
                    Some(start),
                ));
            }
            if index >= total {
                return Err(QqlError::validation(
                    "QQL-VALIDATION-SLICE",
                    alloc::format!("SLICE index ({index}) must be less than total ({total})"),
                    Some(start),
                ));
            }
            return Ok(FilterExpr::Slice { total, index });
        }
        // `MIN` is also a plausible field name (`min = 5`), so only treat it
        // as the `MIN SHOULD` opener when `SHOULD` follows.
        if self.peek()?.kind == TokenKind::Min && self.peek_nth(1).kind == TokenKind::Should {
            let start = self.peek()?.span;
            self.advance()?;
            self.advance()?;
            let min_count = self.parse_non_negative_u64("MIN SHOULD")?;
            if min_count == 0 {
                return Err(QqlError::validation(
                    "QQL-VALIDATION-MIN-SHOULD",
                    "MIN SHOULD count must be >= 1",
                    Some(start),
                ));
            }
            self.expect(TokenKind::Lparen)?;
            let mut operands = alloc::vec![self.parse_filter_expr()?];
            while self.peek()?.kind == TokenKind::Comma {
                self.advance()?;
                operands.push(self.parse_filter_expr()?);
            }
            self.expect(TokenKind::Rparen)?;
            return Ok(FilterExpr::MinShould {
                min_count,
                operands,
            });
        }
        self.parse_predicate()
    }

    fn parse_predicate(&mut self) -> Result<FilterExpr, QqlError> {
        let field_token = self.peek()?;
        let field = self.parse_field_path()?;
        let point_id = field.eq_ignore_ascii_case("id");
        let operator = self.peek()?;

        if operator.kind == TokenKind::Is {
            if point_id {
                return Err(id_operator_error(operator.span));
            }
            self.advance()?;
            let negate = if self.peek()?.kind == TokenKind::Not {
                self.advance()?;
                true
            } else {
                false
            };
            let expression = match self.peek()?.kind {
                TokenKind::Null => {
                    self.advance()?;
                    FilterExpr::IsNull { field }
                }
                TokenKind::Empty => {
                    self.advance()?;
                    FilterExpr::IsEmpty { field }
                }
                _ => {
                    return Err(QqlError::parse(
                        "QQL-PARSE-FILTER",
                        "IS requires NULL, EMPTY, NOT NULL, or NOT EMPTY",
                        self.peek()?.span,
                    ));
                }
            };
            return Ok(if negate { not(expression) } else { expression });
        }

        if operator.kind == TokenKind::In {
            self.advance()?;
            let list_start = self.peek()?.span.start;
            let values = self.parse_literal_list()?;
            if values.is_empty() {
                return Err(QqlError::parse(
                    "QQL-PARSE-IN",
                    "IN requires a non-empty value list",
                    Span::new(list_start, self.peek()?.span.end),
                ));
            }
            return if point_id {
                point_ids(values, field_token.span)
                    .map(|ids| FilterExpr::PointId(PointIdPredicate::In(ids)))
            } else {
                Ok(FilterExpr::In { field, values })
            };
        }

        if operator.kind == TokenKind::Not {
            self.advance()?;
            self.expect(TokenKind::In)?;
            let list_start = self.peek()?.span.start;
            let values = self.parse_literal_list()?;
            if values.is_empty() {
                return Err(QqlError::parse(
                    "QQL-PARSE-IN",
                    "NOT IN requires a non-empty value list",
                    Span::new(list_start, self.peek()?.span.end),
                ));
            }
            let expression = if point_id {
                FilterExpr::PointId(PointIdPredicate::In(point_ids(values, field_token.span)?))
            } else {
                FilterExpr::In { field, values }
            };
            return Ok(not(expression));
        }

        if operator.kind == TokenKind::Between {
            if point_id {
                return Err(id_operator_error(operator.span));
            }
            self.advance()?;
            let low_start = self.peek()?.span;
            let low = self.parse_literal()?;
            let low_span = Span::new(low_start.start, self.prev_span().end);
            self.expect(TokenKind::And)?;
            let high_start = self.peek()?.span;
            let high = self.parse_literal()?;
            let high_span = Span::new(high_start.start, self.prev_span().end);
            // `BETWEEN` lowers to a range (`gte`/`lte`), so its bounds take
            // the same restriction as the inequality operators below.
            reject_non_range_bound(&low, low_span)?;
            reject_non_range_bound(&high, high_span)?;
            return Ok(FilterExpr::Between { field, low, high });
        }

        if operator.kind == TokenKind::GeoBbox {
            if point_id {
                return Err(id_operator_error(operator.span));
            }
            self.advance()?;
            let span = self.peek()?.span;
            let Value::Dict(items) = self.parse_value()? else {
                return Err(geo_error("GEO_BBOX requires an object", span));
            };
            let top_left = geo_point(dict_value(&items, "top_left"), "top_left", span)?;
            let bottom_right = geo_point(dict_value(&items, "bottom_right"), "bottom_right", span)?;
            return Ok(FilterExpr::GeoBoundingBox {
                field,
                top_left,
                bottom_right,
            });
        }

        if operator.kind == TokenKind::GeoRadius {
            if point_id {
                return Err(id_operator_error(operator.span));
            }
            self.advance()?;
            let span = self.peek()?.span;
            let Value::Dict(items) = self.parse_value()? else {
                return Err(geo_error("GEO_RADIUS requires an object", span));
            };
            let center = geo_point(dict_value(&items, "center"), "center", span)?;
            let radius = number(dict_value(&items, "radius"), "radius", span)?;
            if radius <= 0.0 {
                return Err(geo_error("radius must be greater than zero", span));
            }
            return Ok(FilterExpr::GeoRadius {
                field,
                center,
                radius,
            });
        }

        if operator.kind == TokenKind::GeoPolygon {
            if point_id {
                return Err(id_operator_error(operator.span));
            }
            self.advance()?;
            let span = self.peek()?.span;
            let Value::Dict(items) = self.parse_value()? else {
                return Err(geo_error("GEO_POLYGON requires an object", span));
            };
            let exterior = geo_point_list(dict_value(&items, "exterior"), "exterior", span)?;
            if exterior.len() < 3 {
                return Err(geo_error(
                    "exterior polygon ring must have at least 3 points",
                    span,
                ));
            }
            let interiors = match dict_value(&items, "interiors") {
                Some(Value::List(rings)) => {
                    let mut parsed = Vec::new();
                    for ring in rings {
                        let ring_points = geo_point_list_from_value(ring, "interior ring", span)?;
                        if ring_points.len() < 3 {
                            return Err(geo_error(
                                "each interior polygon ring must have at least 3 points",
                                span,
                            ));
                        }
                        parsed.push(ring_points);
                    }
                    parsed
                }
                Some(_) => {
                    return Err(geo_error("interiors must be a list of point-rings", span));
                }
                None => Vec::new(),
            };
            return Ok(FilterExpr::GeoPolygon {
                field,
                exterior,
                interiors,
            });
        }

        if operator.kind == TokenKind::ValuesCount {
            if point_id {
                return Err(id_operator_error(operator.span));
            }
            self.advance()?;
            let comparison = self.parse_comparison_operator()?;
            let count = self.parse_non_negative_u64("VALUES_COUNT")?;
            let expression = FilterExpr::ValuesCount {
                field,
                op: comparison.0,
                count,
            };
            return Ok(if comparison.1 {
                not(expression)
            } else {
                expression
            });
        }

        if operator.kind == TokenKind::Match {
            if point_id {
                return Err(id_operator_error(operator.span));
            }
            self.advance()?;
            if self.peek()?.kind == TokenKind::Any {
                self.advance()?;
                let list_tok = self.peek()?;
                let values = self.parse_literal_list()?;
                if values.is_empty() {
                    return Err(QqlError::parse(
                        "QQL-PARSE-MATCH-ANY",
                        "MATCH ANY requires a non-empty exact-value list",
                        list_tok.span,
                    ));
                }
                return Ok(FilterExpr::MatchAny { field, values });
            }
            if self.peek()?.kind == TokenKind::Phrase {
                self.advance()?;
                return Ok(FilterExpr::MatchPhrase {
                    field,
                    text: self.parse_string()?,
                });
            }
            if self.peek()?.kind == TokenKind::Prefix {
                self.advance()?;
                return Ok(FilterExpr::MatchPrefix {
                    field,
                    prefix: self.parse_string()?,
                });
            }
            if self.peek()?.kind == TokenKind::Substring {
                self.advance()?;
                return Ok(FilterExpr::MatchSubstring {
                    field,
                    substring: self.parse_string()?,
                });
            }
            if self.peek()?.kind == TokenKind::Tokens {
                self.advance()?;
                return Ok(FilterExpr::MatchTokens {
                    field,
                    text: self.parse_string()?,
                });
            }
            if self.peek()?.kind == TokenKind::Except {
                self.advance()?;
                let list_tok = self.peek()?;
                let values = self.parse_literal_list()?;
                if values.is_empty() {
                    return Err(QqlError::parse(
                        "QQL-PARSE-MATCH-EXCEPT",
                        "MATCH EXCEPT requires a non-empty exact-value list",
                        list_tok.span,
                    ));
                }
                return Ok(FilterExpr::MatchExcept { field, values });
            }
            return Ok(FilterExpr::MatchText {
                field,
                text: self.parse_string()?,
            });
        }

        if matches!(
            operator.kind,
            TokenKind::Equals
                | TokenKind::NotEquals
                | TokenKind::Gt
                | TokenKind::Gte
                | TokenKind::Lt
                | TokenKind::Lte
        ) {
            let (comparison, negate) = self.parse_comparison_operator()?;
            let value_start = self.peek()?.span;
            let value = self.parse_value()?;
            let value_span = Span::new(value_start.start, self.prev_span().end);
            // Inequality operators lower to typed range bounds (number,
            // string, datetime); bool/null/array/object have no range
            // semantics and fail closed here, not at the backend. `=`/`!=`
            // keep accepting any value (exact `match`), and placeholders
            // keep working — they are validated when bound.
            if matches!(
                comparison,
                ComparisonOp::Gt | ComparisonOp::Gte | ComparisonOp::Lt | ComparisonOp::Lte
            ) {
                reject_non_range_bound(&value, value_span)?;
            }
            let expression = if point_id {
                if comparison != ComparisonOp::Eq {
                    return Err(id_operator_error(operator.span));
                }
                FilterExpr::PointId(PointIdPredicate::Eq(point_id_from_value(
                    value, value_span,
                )?))
            } else {
                FilterExpr::Compare {
                    field,
                    op: comparison,
                    value,
                }
            };
            return Ok(if negate { not(expression) } else { expression });
        }

        Err(QqlError::parse(
            "QQL-PARSE-FILTER",
            alloc::format!("expected a filter operator after '{}'", field),
            operator.span,
        ))
    }

    fn parse_comparison_operator(&mut self) -> Result<(ComparisonOp, bool), QqlError> {
        let token = self.advance()?;
        match token.kind {
            TokenKind::Equals => Ok((ComparisonOp::Eq, false)),
            TokenKind::NotEquals => Ok((ComparisonOp::Eq, true)),
            TokenKind::Gt => Ok((ComparisonOp::Gt, false)),
            TokenKind::Gte => Ok((ComparisonOp::Gte, false)),
            TokenKind::Lt => Ok((ComparisonOp::Lt, false)),
            TokenKind::Lte => Ok((ComparisonOp::Lte, false)),
            _ => Err(QqlError::parse(
                "QQL-PARSE-COMPARISON",
                "expected a comparison operator",
                token.span,
            )),
        }
    }
}

fn not(expression: FilterExpr) -> FilterExpr {
    FilterExpr::Not {
        operand: Box::new(expression),
    }
}

fn point_ids(values: Vec<Value>, span: Span) -> Result<Vec<crate::ast::PointId>, QqlError> {
    values
        .into_iter()
        .map(|value| point_id_from_value(value, span))
        .collect()
}

fn dict_value<'a>(values: &'a [(alloc::string::String, Value)], key: &str) -> Option<&'a Value> {
    values
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
        .map(|(_, value)| value)
}

fn geo_point(value: Option<&Value>, name: &str, span: Span) -> Result<GeoPoint, QqlError> {
    let Some(Value::Dict(values)) = value else {
        return Err(geo_error(
            alloc::format!("{} must be an object with lat and lon", name),
            span,
        ));
    };
    let lat = number(dict_value(values, "lat"), "lat", span)?;
    let lon = number(dict_value(values, "lon"), "lon", span)?;
    if !(-90.0..=90.0).contains(&lat) {
        return Err(geo_error("latitude must be between -90 and 90", span));
    }
    if !(-180.0..=180.0).contains(&lon) {
        return Err(geo_error("longitude must be between -180 and 180", span));
    }
    Ok(GeoPoint { lat, lon })
}

/// Parse a `Value::List` of point-objects into a `Vec<GeoPoint>`.
/// Returns an error if the value is not a list.
fn geo_point_list(
    value: Option<&Value>,
    name: &str,
    span: Span,
) -> Result<Vec<GeoPoint>, QqlError> {
    let Some(list) = value else {
        return Err(geo_error(alloc::format!("{} is required", name), span));
    };
    geo_point_list_from_value(list, name, span)
}

/// Convert a single `Value` that must be a list of point-objects into `Vec<GeoPoint>`.
fn geo_point_list_from_value(
    value: &Value,
    name: &str,
    span: Span,
) -> Result<Vec<GeoPoint>, QqlError> {
    let Value::List(items) = value else {
        return Err(geo_error(
            alloc::format!("{} must be a list of geo-point objects", name),
            span,
        ));
    };
    items
        .iter()
        .enumerate()
        .map(|(i, item)| geo_point(Some(item), &alloc::format!("{}[{}]", name, i), span))
        .collect()
}

fn number(value: Option<&Value>, name: &str, span: Span) -> Result<f64, QqlError> {
    let value = match value {
        Some(Value::Int(value)) => *value as f64,
        Some(Value::Float(value)) => *value,
        _ => {
            return Err(geo_error(alloc::format!("{} must be numeric", name), span));
        }
    };
    if !value.is_finite() {
        return Err(geo_error(alloc::format!("{} must be finite", name), span));
    }
    Ok(value)
}

fn id_operator_error(span: Span) -> QqlError {
    QqlError::validation(
        "QQL-VALIDATION-ID-PREDICATE",
        "point ID predicates support only =, !=, IN, and NOT IN",
        Some(span),
    )
}

/// Fail closed on bool/null/array/object inequality bounds.
///
/// `>`/`>=`/`<`/`<=` (and `BETWEEN`) lower to typed range bounds, so only
/// numbers, strings (including datetimes), and `:param` / `?` placeholders
/// are accepted. Reuses the filter-clause family code: like the other
/// `QQL-PARSE-FILTER` errors in this function, the clause itself is
/// malformed — no new code needed.
fn reject_non_range_bound(value: &Value, span: Span) -> Result<(), QqlError> {
    let kind = match value {
        Value::Bool(_) => Some("boolean"),
        Value::Null => Some("null"),
        Value::List(_) | Value::F32Array(_) => Some("array"),
        Value::Dict(_) => Some("object"),
        _ => None,
    };
    match kind {
        Some(kind) => Err(QqlError::parse(
            "QQL-PARSE-FILTER",
            alloc::format!(
                "range comparison requires a number, string, datetime, or parameter bound, got {kind}"
            ),
            span,
        )),
        None => Ok(()),
    }
}

fn geo_error(message: impl Into<alloc::borrow::Cow<'static, str>>, span: Span) -> QqlError {
    QqlError::validation("QQL-VALIDATION-GEO", message, Some(span))
}
