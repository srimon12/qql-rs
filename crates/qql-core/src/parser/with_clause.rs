use super::AstLowerer;
use crate::ast::{
    IdfParams, PayloadSelector, QuantizationSearchParams, ReadConsistency, SearchParams, Value,
    VectorSelector,
};
use crate::error::{QqlError, Span};
use crate::token::TokenKind;
use alloc::string::String;
use alloc::vec::Vec;

impl<'a> AstLowerer<'a> {
    pub fn parse_search_params(&mut self) -> Result<SearchParams, QqlError> {
        self.expect(TokenKind::Lparen)?;
        let mut params = SearchParams::default();
        let mut keys: Vec<String> = Vec::new();
        if self.peek()?.kind == TokenKind::Rparen {
            return Err(QqlError::parse(
                "QQL-PARSE-SEARCH-PARAMS",
                "PARAMS requires at least one search parameter",
                self.peek()?.span,
            ));
        }
        let mut max_selectivity_span = None;
        let mut max_sparse_dims_span = None;
        loop {
            let key_token = self.parse_object_key()?;
            let key = key_token.text.to_string();
            let key_span = key_token.span;
            if keys
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(&key))
            {
                return Err(QqlError::parse(
                    "QQL-PARSE-DUPLICATE-KEY",
                    alloc::format!("duplicate configuration key '{}'", key),
                    key_span,
                ));
            }
            self.expect(TokenKind::Equals)?;
            match key.to_ascii_lowercase().as_str() {
                "idf" => params.idf = Some(self.parse_idf_params()?),
                other => {
                    let value = self.parse_value()?;
                    match other {
                        "hnsw_ef" => {
                            params.hnsw_ef = Some(positive_integer(value, &key, key_span)?)
                        }
                        "exact" => params.exact = Some(boolean(value, &key, key_span)?),
                        "acorn" => params.acorn = Some(boolean(value, &key, key_span)?),
                        "max_selectivity" => {
                            params.max_selectivity = Some(unit_interval(value, &key, key_span)?);
                            max_selectivity_span = Some(key_span);
                        }
                        "indexed_only" => {
                            params.indexed_only = Some(boolean(value, &key, key_span)?)
                        }
                        "max_sparse_dims" => {
                            params.max_sparse_dims = Some(positive_integer(value, &key, key_span)?);
                            max_sparse_dims_span = Some(key_span);
                        }
                        "rrf_k" => params.rrf_k = Some(positive_integer(value, &key, key_span)?),
                        "bm25_k" => params.bm25_k = Some(bm25_k(value, &key, key_span)?),
                        "bm25_b" => params.bm25_b = Some(bm25_b(value, &key, key_span)?),
                        // Unified fusion weights (RRF + DBSF); rrf_weights is the
                        // backward-compatible RRF alias. Setting both is ambiguous.
                        "weights" | "rrf_weights" => {
                            if params.weights.is_some() {
                                return Err(QqlError::validation(
                                    "QQL-VALIDATION-SEARCH-PARAM",
                                    "set either weights or rrf_weights, not both",
                                    Some(key_span),
                                ));
                            }
                            params.weights = Some(fusion_weights(value, &key, key_span)?)
                        }
                        "quantization" => {
                            params.quantization = Some(quantization(value, key_span)?);
                        }
                        // OpenAPI query param / proto field — seconds, minimum 1.
                        "timeout" => {
                            params.timeout = Some(positive_integer(value, &key, key_span)?)
                        }
                        // OpenAPI ReadConsistency: factor N or majority|quorum|all.
                        "consistency" => {
                            params.consistency = Some(read_consistency(value, &key, key_span)?)
                        }
                        // Request-level `/points/query` body field.
                        "with_prefetch_scores" => {
                            params.with_prefetch_scores = Some(boolean(value, &key, key_span)?)
                        }
                        // Qdrant 1.20.3 query-batch error mode; the planner
                        // accepts it only on a `BATCH { … }` query header.
                        "on_error" => params.on_error = Some(batch_error_mode(value, key_span)?),
                        _ => {
                            return Err(QqlError::validation(
                                "QQL-VALIDATION-SEARCH-PARAM",
                                alloc::format!("unknown search parameter '{}'", key),
                                Some(key_span),
                            ));
                        }
                    }
                }
            }
            keys.push(key);
            if self.peek()?.kind != TokenKind::Comma {
                break;
            }
            self.advance()?;
            self.reject_trailing_comma(TokenKind::Rparen)?;
        }
        self.expect(TokenKind::Rparen)?;
        if params.max_selectivity.is_some() && params.acorn != Some(true) {
            return Err(QqlError::validation(
                "QQL-VALIDATION-ACORN-SELECTIVITY",
                "max_selectivity requires PARAMS (acorn = true, …)",
                max_selectivity_span,
            ));
        }
        if params.max_sparse_dims.is_some() && params.exact == Some(true) {
            return Err(QqlError::validation(
                "QQL-VALIDATION-SEARCH-PARAM",
                "max_sparse_dims cannot be used together with exact = true",
                max_sparse_dims_span,
            ));
        }
        Ok(params)
    }

    /// `idf = 'global'` / `idf = global` / `idf = WHERE <filter>`.
    fn parse_idf_params(&mut self) -> Result<IdfParams, QqlError> {
        let token = self.peek()?;
        let span = token.span;
        if token.kind == TokenKind::String {
            let value = self.parse_string()?;
            if value.eq_ignore_ascii_case("global") {
                return Ok(IdfParams { corpus: None });
            }
            return Err(QqlError::validation(
                "QQL-VALIDATION-IDF",
                "idf must be 'global' or WHERE <filter>",
                Some(span),
            ));
        }
        if token.kind == TokenKind::Where {
            self.advance()?;
            return Ok(IdfParams {
                corpus: Some(self.parse_filter_expr()?),
            });
        }
        if token.is_keyword_or_identifier() && token.text.eq_ignore_ascii_case("global") {
            self.advance()?;
            return Ok(IdfParams { corpus: None });
        }
        Err(QqlError::validation(
            "QQL-VALIDATION-IDF",
            "idf must be 'global' or WHERE <filter>",
            Some(span),
        ))
    }

    pub fn parse_payload_selector(&mut self) -> Result<PayloadSelector, QqlError> {
        if let Some(value) = self.parse_selector_bool()? {
            return Ok(if value {
                PayloadSelector::All
            } else {
                PayloadSelector::None
            });
        }
        let mode = self.parse_identifier()?;
        let fields = self.parse_name_list()?;
        if mode.eq_ignore_ascii_case("include") {
            Ok(PayloadSelector::Include(fields))
        } else if mode.eq_ignore_ascii_case("exclude") {
            Ok(PayloadSelector::Exclude(fields))
        } else {
            Err(QqlError::parse(
                "QQL-PARSE-PAYLOAD-SELECTOR",
                "WITH PAYLOAD requires true, false, INCLUDE (...), or EXCLUDE (...)",
                self.peek()?.span,
            ))
        }
    }

    /// Parse a vector selector after `WITH VECTOR`.
    ///
    /// Accepts:
    /// - `true` / `false`
    /// - `(name, …)` named list
    /// - bare form (next token is not a selector) → [`VectorSelector::All`]
    ///
    /// Shared by QUERY and SCROLL so both accept `WITH VECTOR` without an
    /// explicit selector.
    pub fn parse_vector_selector(&mut self) -> Result<VectorSelector, QqlError> {
        if let Some(value) = self.parse_selector_bool()? {
            return Ok(if value {
                VectorSelector::All
            } else {
                VectorSelector::None
            });
        }
        if self.peek()?.kind == TokenKind::Lparen {
            return self.parse_name_list().map(VectorSelector::Names);
        }
        Ok(VectorSelector::All)
    }

    fn parse_selector_bool(&mut self) -> Result<Option<bool>, QqlError> {
        let tok = self.peek()?;
        if tok.kind == TokenKind::True {
            self.advance()?;
            return Ok(Some(true));
        }
        if tok.kind == TokenKind::False {
            self.advance()?;
            return Ok(Some(false));
        }
        Ok(None)
    }

    fn parse_name_list(&mut self) -> Result<Vec<String>, QqlError> {
        self.expect(TokenKind::Lparen)?;
        let mut names = Vec::new();
        if self.peek()?.kind == TokenKind::Rparen {
            return Err(QqlError::parse(
                "QQL-PARSE-SELECTOR",
                "selector list cannot be empty",
                self.peek()?.span,
            ));
        }
        loop {
            names.push(self.parse_identifier()?);
            if self.peek()?.kind != TokenKind::Comma {
                break;
            }
            self.advance()?;
        }
        self.expect(TokenKind::Rparen)?;
        Ok(names)
    }
}

fn positive_integer(value: Value, key: &str, span: Span) -> Result<u64, QqlError> {
    match value {
        Value::Int(value) if value > 0 => Ok(value as u64),
        _ => Err(QqlError::validation(
            "QQL-VALIDATION-SEARCH-PARAM",
            alloc::format!("{} must be a positive integer", key),
            Some(span),
        )),
    }
}

fn boolean(value: Value, key: &str, span: Span) -> Result<bool, QqlError> {
    match value {
        Value::Bool(value) => Ok(value),
        _ => Err(QqlError::validation(
            "QQL-VALIDATION-SEARCH-PARAM",
            alloc::format!("{} must be true or false", key),
            Some(span),
        )),
    }
}

fn quantization(value: Value, span: Span) -> Result<QuantizationSearchParams, QqlError> {
    let Value::Dict(values) = value else {
        return Err(QqlError::validation(
            "QQL-VALIDATION-SEARCH-PARAM",
            "quantization must be an object",
            Some(span),
        ));
    };
    let mut params = QuantizationSearchParams::default();
    for (key, value) in values {
        match key.to_ascii_lowercase().as_str() {
            "ignore" => params.ignore = Some(boolean(value, &key, span)?),
            "rescore" => params.rescore = Some(boolean(value, &key, span)?),
            "oversampling" => {
                let value = match value {
                    Value::Int(value) => value as f64,
                    Value::Float(value) => value,
                    _ => {
                        return Err(QqlError::validation(
                            "QQL-VALIDATION-SEARCH-PARAM",
                            "oversampling must be numeric",
                            Some(span),
                        ));
                    }
                };
                if !value.is_finite() || value <= 0.0 {
                    return Err(QqlError::validation(
                        "QQL-VALIDATION-SEARCH-PARAM",
                        "oversampling must be finite and greater than zero",
                        Some(span),
                    ));
                }
                params.oversampling = Some(value);
            }
            _ => {
                return Err(QqlError::validation(
                    "QQL-VALIDATION-SEARCH-PARAM",
                    alloc::format!("unknown quantization search parameter '{}'", key),
                    Some(span),
                ));
            }
        }
    }
    Ok(params)
}

fn float_list(value: Value, key: &str, span: Span) -> Result<Vec<f64>, QqlError> {
    let Value::List(items) = value else {
        return Err(QqlError::validation(
            "QQL-VALIDATION-SEARCH-PARAM",
            alloc::format!("{} must be a list of numbers", key),
            Some(span),
        ));
    };
    let mut res = Vec::new();
    for item in items {
        match item {
            Value::Int(v) => res.push(v as f64),
            Value::Float(v) => res.push(v),
            _ => {
                return Err(QqlError::validation(
                    "QQL-VALIDATION-SEARCH-PARAM",
                    alloc::format!("{} elements must be numbers", key),
                    Some(span),
                ));
            }
        }
    }
    Ok(res)
}

/// Fusion weights: a non-empty list of finite, non-negative numbers
/// (Qdrant `Rrf.weights` / `Dbsf.weights`).
fn fusion_weights(value: Value, key: &str, span: Span) -> Result<Vec<f64>, QqlError> {
    let weights = float_list(value, key, span)?;
    if weights.is_empty() {
        return Err(QqlError::validation(
            "QQL-VALIDATION-SEARCH-PARAM",
            alloc::format!("{key} must contain at least one weight"),
            Some(span),
        ));
    }
    if weights.iter().any(|w| !w.is_finite() || *w < 0.0) {
        return Err(QqlError::validation(
            "QQL-VALIDATION-SEARCH-PARAM",
            alloc::format!("{key} must contain finite, non-negative numbers"),
            Some(span),
        ));
    }
    Ok(weights)
}

/// BM25 `k`: finite and `>= 0` (Qdrant `Bm25Params.k`).
fn bm25_k(value: Value, key: &str, span: Span) -> Result<f64, QqlError> {
    let value = finite_number(value, key, span)?;
    if value < 0.0 {
        return Err(QqlError::validation(
            "QQL-VALIDATION-SEARCH-PARAM",
            alloc::format!("{key} must be a finite number >= 0"),
            Some(span),
        ));
    }
    Ok(value)
}

/// BM25 `b`: finite and within `[0, 1]` (Qdrant `Bm25Params.b`).
fn bm25_b(value: Value, key: &str, span: Span) -> Result<f64, QqlError> {
    let value = finite_number(value, key, span)?;
    if !(0.0..=1.0).contains(&value) {
        return Err(QqlError::validation(
            "QQL-VALIDATION-SEARCH-PARAM",
            alloc::format!("{key} must be a finite number in [0, 1]"),
            Some(span),
        ));
    }
    Ok(value)
}

fn finite_number(value: Value, key: &str, span: Span) -> Result<f64, QqlError> {
    let value = match value {
        Value::Int(v) => v as f64,
        Value::Float(v) => v,
        _ => {
            return Err(QqlError::validation(
                "QQL-VALIDATION-SEARCH-PARAM",
                alloc::format!("{key} must be a number"),
                Some(span),
            ));
        }
    };
    if !value.is_finite() {
        return Err(QqlError::validation(
            "QQL-VALIDATION-SEARCH-PARAM",
            alloc::format!("{key} must be a finite number"),
            Some(span),
        ));
    }
    Ok(value)
}

/// Number in (0, 1] for ACORN max_selectivity.
fn unit_interval(value: Value, key: &str, span: Span) -> Result<f64, QqlError> {
    let value = match value {
        Value::Int(v) => v as f64,
        Value::Float(v) => v,
        _ => {
            return Err(QqlError::validation(
                "QQL-VALIDATION-SEARCH-PARAM",
                alloc::format!("{key} must be a number"),
                Some(span),
            ));
        }
    };
    if !value.is_finite() || value <= 0.0 || value > 1.0 {
        return Err(QqlError::validation(
            "QQL-VALIDATION-SEARCH-PARAM",
            alloc::format!("{key} must be a finite number in (0, 1]"),
            Some(span),
        ));
    }
    Ok(value)
}

/// Query-batch `on_error`: `'fail_batch'` | `'fail_query'`.
fn batch_error_mode(value: Value, span: Span) -> Result<crate::ast::BatchErrorMode, QqlError> {
    let mode = match value {
        Value::Str(s) => crate::ast::BatchErrorMode::parse(&s.to_ascii_lowercase()),
        _ => None,
    };
    mode.ok_or_else(|| {
        QqlError::validation(
            "QQL-VALIDATION-BATCH-ON-ERROR",
            "on_error must be 'fail_batch' or 'fail_query'",
            Some(span),
        )
    })
}

/// OpenAPI `ReadConsistency`: integer factor or majority|quorum|all.
fn read_consistency(value: Value, key: &str, span: Span) -> Result<ReadConsistency, QqlError> {
    match value {
        Value::Int(v) if v >= 0 => Ok(ReadConsistency::Factor(v as u64)),
        Value::Str(s) => match s.to_ascii_lowercase().as_str() {
            "majority" => Ok(ReadConsistency::Majority),
            "quorum" => Ok(ReadConsistency::Quorum),
            "all" => Ok(ReadConsistency::All),
            _ => Err(QqlError::validation(
                "QQL-VALIDATION-CONSISTENCY",
                "consistency must be a non-negative integer factor, or majority|quorum|all",
                Some(span),
            )),
        },
        _ => Err(QqlError::validation(
            "QQL-VALIDATION-CONSISTENCY",
            alloc::format!("{key} must be a non-negative integer factor, or majority|quorum|all"),
            Some(span),
        )),
    }
}
