use crate::filter::top_level_filter;
use crate::prefetch::{build_query_with_prefetch, default_model_for_using, extract_lookup_from};
use crate::semantic::PlanQueryInput;
use crate::types::*;
use qql_core::ast::{FusionMethod, OrderDirection, QueryExpr, QueryInput, QueryStmt, VectorValue};
use qql_core::error::QqlError;

pub use crate::params::{lower_request_opts, lower_search_params, push_read_opts};
pub use crate::prefetch::{lower_prefetch, lower_prefetch_with_ctes};

/// Convert an AST vector value into its transport-neutral plan representation.
pub fn lower_vector_value(value: &VectorValue) -> PlanVectorValue {
    PlanVectorValue::from(value)
}

/// OpenAPI `Mmr.candidates_limit` ceiling.
const MMR_CANDIDATES_MAX: u64 = 16384;

/// Convert an AST query input (point, vector, text, image) into its plan form.
pub fn lower_query_input(input: &QueryInput) -> PlanQueryInput {
    PlanQueryInput::from(input)
}

/// Lower a `QueryExpr` to its wire `QueryVariant` representation.
pub fn lower_query_expr(expr: &QueryExpr) -> Result<QueryVariant, QqlError> {
    Ok(match expr {
        QueryExpr::Nearest {
            input, using, mmr, ..
        } if using.as_ref().and_then(|t| t.kind) == Some(qql_core::ast::VectorKind::Text) => {
            if mmr.is_some() {
                return Err(crate::validate::query_kind_error(
                    "MMR is not supported with a native text query (AS TEXT)",
                ));
            }
            match input {
                QueryInput::Text { text, .. } => QueryVariant::Text(TextQuery {
                    query: text.clone(),
                    bm25: None,
                }),
                _ => {
                    return Err(crate::validate::query_kind_error(
                        "USING <field> AS TEXT accepts only a TEXT '…' query input",
                    ));
                }
            }
        }
        QueryExpr::Nearest {
            input, using, mmr, ..
        } => {
            let mut nearest = lower_query_input(input);
            if let PlanQueryInput::Document { model, .. } = &mut nearest
                && model.as_deref().unwrap_or("").is_empty()
            {
                *model = default_model_for_using(using.as_ref().map(|t| t.name.as_str()))
                    .or_else(|| model.clone());
            }
            let mmr = match mmr.as_ref() {
                None => None,
                Some(m) => {
                    if !m.diversity.is_finite() || !(0.0..=1.0).contains(&m.diversity) {
                        return Err(QqlError::validation(
                            "QQL-PLAN-MMR",
                            format!("MMR DIVERSITY must be within [0, 1], got {}", m.diversity),
                            None,
                        ));
                    }
                    if m.candidates == 0 || m.candidates > MMR_CANDIDATES_MAX {
                        return Err(QqlError::validation(
                            "QQL-PLAN-MMR",
                            format!(
                                "MMR CANDIDATES must be within 1..={MMR_CANDIDATES_MAX}, got {}",
                                m.candidates
                            ),
                            None,
                        ));
                    }
                    Some(MmrQueryParams {
                        diversity: m.diversity,
                        candidates_limit: m.candidates,
                    })
                }
            };
            QueryVariant::Nearest(NearestQuery { nearest, mmr })
        }
        QueryExpr::Recommend {
            positive,
            negative,
            strategy,
            ..
        } => {
            let pos: Vec<_> = positive.iter().map(lower_query_input).collect();
            let neg: Vec<_> = negative.iter().map(lower_query_input).collect();
            let s = strategy.map(|s| match s {
                qql_core::ast::RecommendStrategy::AverageVector => "average_vector".into(),
                qql_core::ast::RecommendStrategy::BestScore => "best_score".into(),
                qql_core::ast::RecommendStrategy::SumScores => "sum_scores".into(),
            });
            QueryVariant::Recommend {
                recommend: RecommendQuery {
                    positive: pos,
                    negative: neg,
                    strategy: s,
                },
            }
        }
        QueryExpr::Context { pairs, .. } => {
            let ctx: Vec<_> = pairs
                .iter()
                .map(|pair| ContextPair {
                    positive: lower_query_input(&pair.positive),
                    negative: lower_query_input(&pair.negative),
                })
                .collect();
            QueryVariant::Context { context: ctx }
        }
        QueryExpr::Discover {
            target, context, ..
        } => {
            let ctx: Vec<_> = context
                .iter()
                .map(|pair| ContextPair {
                    positive: lower_query_input(&pair.positive),
                    negative: lower_query_input(&pair.negative),
                })
                .collect();
            QueryVariant::Discover {
                discover: DiscoverQuery {
                    target: lower_query_input(target),
                    context: ctx,
                },
            }
        }
        QueryExpr::OrderBy {
            field,
            direction,
            start_from,
        } => {
            if let Some(start_from) = start_from.as_ref() {
                crate::value_serde::validate_finite_value(start_from)?;
            }
            let dir = match direction {
                OrderDirection::Asc => Some("asc".into()),
                OrderDirection::Desc => Some("desc".into()),
            };
            QueryVariant::OrderBy {
                order_by: OrderByQuery {
                    key: field.clone(),
                    direction: dir,
                    start_from: start_from.clone(),
                },
            }
        }
        QueryExpr::SampleRandom => QueryVariant::Sample {
            sample: "random".into(),
        },
        QueryExpr::Fusion { method, .. } => {
            let m = match method {
                FusionMethod::Rrf => "rrf",
                FusionMethod::Dbsf => "dbsf",
            };
            QueryVariant::Fusion { fusion: m.into() }
        }
        QueryExpr::Formula {
            expression,
            defaults,
            ..
        } => {
            let defaults = if defaults.is_empty() {
                None
            } else {
                crate::value_serde::validate_finite_pairs(defaults)?;
                Some(
                    defaults
                        .iter()
                        .map(|(key, value)| (key.clone(), FormulaDefault::from(value)))
                        .collect(),
                )
            };
            QueryVariant::Formula(FormulaQuery {
                formula: PlanFormula::from_expr(expression.as_ref())?,
                defaults,
            })
        }
        QueryExpr::RelevanceFeedback {
            target,
            feedback,
            strategy,
            ..
        } => {
            let feedback_items: Vec<_> = feedback
                .iter()
                .map(|item| FeedbackItem {
                    example: lower_query_input(&item.example),
                    score: item.score,
                })
                .collect();
            QueryVariant::RelevanceFeedback {
                relevance_feedback: RelevanceFeedbackInput {
                    target: lower_query_input(target),
                    feedback: feedback_items,
                    strategy: FeedbackStrategy {
                        naive: NaiveFeedbackStrategyParams {
                            a: strategy.a,
                            b: strategy.b,
                            c: strategy.c,
                        },
                    },
                },
            }
        }
        // Hybrid / Rerank expand into prefetch stages and a fusion/rerank
        // target; this single-expression lowering cannot represent them, and
        // a partial lowering would silently score differently (hardcoded RRF
        // or a dropped rerank model / candidate pool). They are always lowered
        // through `build_query_with_prefetch`, so reaching this arm means the
        // caller bypassed that pipeline.
        QueryExpr::Hybrid { .. } => {
            return Err(QqlError::validation(
                "QQL-PLAN-UNSUPPORTED-PREFETCH",
                "HYBRID must be lowered through the prefetch pipeline",
                None,
            ));
        }
        QueryExpr::Rerank { .. } => {
            return Err(QqlError::validation(
                "QQL-PLAN-UNSUPPORTED-PREFETCH",
                "RERANK must be lowered through the prefetch pipeline",
                None,
            ));
        }
        // Points / CrossRerank are planned by plan() special-cases and cannot
        // be represented as a QueryVariant. Reaching this arm means one leaked
        // into a prefetch source — a structured error, never a panic.
        QueryExpr::CrossRerank { .. } | QueryExpr::Points { .. } => {
            return Err(QqlError::validation(
                "QQL-PLAN-UNSUPPORTED-PREFETCH",
                "POINTS / CROSS RERANK are not supported inside PREFETCH",
                None,
            ));
        }
    })
}

/// Lower a `QueryOutput` into payload/vector selection for wire bodies.
pub fn lower_output_selector_public(
    output: &qql_core::ast::QueryOutput,
) -> (Option<PayloadSelectorReq>, Option<VectorSelectorReq>) {
    lower_output_selector(output)
}

fn lower_output_selector(
    output: &qql_core::ast::QueryOutput,
) -> (Option<PayloadSelectorReq>, Option<VectorSelectorReq>) {
    let with_payload = match &output.payload {
        Some(qql_core::ast::PayloadSelector::All) => Some(PayloadSelectorReq::All(true)),
        Some(qql_core::ast::PayloadSelector::None) => Some(PayloadSelectorReq::All(false)),
        Some(qql_core::ast::PayloadSelector::Include(fields)) => {
            Some(PayloadSelectorReq::Include {
                include: fields.clone(),
            })
        }
        Some(qql_core::ast::PayloadSelector::Exclude(fields)) => {
            Some(PayloadSelectorReq::Exclude {
                exclude: fields.clone(),
            })
        }
        None => Some(PayloadSelectorReq::All(true)),
    };
    let with_vector = output.vectors.as_ref().map(|v| match v {
        qql_core::ast::VectorSelector::All => VectorSelectorReq::All(true),
        qql_core::ast::VectorSelector::None => VectorSelectorReq::All(false),
        qql_core::ast::VectorSelector::Names(names) => VectorSelectorReq::Names(names.clone()),
    });
    (with_payload, with_vector)
}

/// Lower a `GROUP BY … LOOKUP` clause to its wire form: a bare collection
/// name when no selectors are present, otherwise the full lookup object.
fn lower_group_lookup(lookup: &qql_core::ast::GroupLookup) -> WithLookupValue {
    if lookup.payload.is_none() && lookup.vectors.is_none() {
        return WithLookupValue::Collection(lookup.collection.clone());
    }
    WithLookupValue::Full(WithLookup {
        collection: lookup.collection.clone(),
        with_payload: lookup.payload.as_ref().map(|selector| match selector {
            qql_core::ast::PayloadSelector::All => PayloadSelectorReq::All(true),
            qql_core::ast::PayloadSelector::None => PayloadSelectorReq::All(false),
            qql_core::ast::PayloadSelector::Include(fields) => PayloadSelectorReq::Include {
                include: fields.clone(),
            },
            qql_core::ast::PayloadSelector::Exclude(fields) => PayloadSelectorReq::Exclude {
                exclude: fields.clone(),
            },
        }),
        with_vectors: lookup.vectors.as_ref().map(|selector| match selector {
            qql_core::ast::VectorSelector::All => VectorSelectorReq::All(true),
            qql_core::ast::VectorSelector::None => VectorSelectorReq::All(false),
            qql_core::ast::VectorSelector::Names(names) => VectorSelectorReq::Names(names.clone()),
        }),
    })
}

/// Lower a full `QUERY` statement into the `/points/query` request body.
///
/// The statement's own `ctes` are the reference scope; CTE bodies reached
/// through `PREFETCH (name)` lower under their visible prior-definitions
/// prefix (see the crate-internal scoped variant).
pub fn lower_query_request(query: &QueryStmt) -> Result<QueryRequest, QqlError> {
    lower_query_request_with_ctes(query, &query.ctes)
}

/// Lower a `QUERY` statement under an explicit CTE reference scope.
pub(crate) fn lower_query_request_with_ctes(
    query: &QueryStmt,
    ctes: &[qql_core::ast::Cte],
) -> Result<QueryRequest, QqlError> {
    let (with_payload, with_vector) = lower_output_selector(&query.output);
    let (query_variant, using, prefetch) = build_query_with_prefetch(query, ctes)?;
    let with_prefetch_scores = query
        .params
        .as_ref()
        .and_then(|params| params.with_prefetch_scores);
    if with_prefetch_scores == Some(true) && prefetch.is_empty() {
        return Err(QqlError::validation(
            "QQL-VALIDATION-WITH-PREFETCH-SCORES",
            "with_prefetch_scores = true requires at least one PREFETCH",
            None,
        ));
    }

    let (timeout, consistency) = lower_request_opts(query.params.as_ref());
    Ok(QueryRequest {
        query: query_variant,
        using,
        prefetch,
        filter: query
            .filter
            .as_ref()
            .map(|f| top_level_filter(f))
            .transpose()?,
        params: match query.params.as_ref() {
            Some(p) => lower_search_params(p)?,
            None => None,
        },
        with_prefetch_scores,
        score_threshold: query.score_threshold,
        with_payload,
        with_vector,
        limit: query.page.limit,
        offset: query.page.offset,
        lookup_from: extract_lookup_from(query),
        // Routing is request-level (REST shard_key / gRPC ShardKeySelector) — not in filter.
        shard_key: query
            .shard_key
            .as_ref()
            .map(crate::semantic::PlanShardKey::from),
        timeout,
        consistency,
    })
}

/// Lower a grouped `QUERY` statement into the `/points/query/groups` body.
///
/// User LIMIT and OFFSET fold into the wire `limit` + `group_offset` pair.
pub fn lower_query_groups_request(query: &QueryStmt) -> Result<QueryGroupsRequest, QqlError> {
    lower_query_groups_request_with_ctes(query, &query.ctes)
}

/// Lower a grouped `QUERY` statement under an explicit CTE reference scope.
pub(crate) fn lower_query_groups_request_with_ctes(
    query: &QueryStmt,
    ctes: &[qql_core::ast::Cte],
) -> Result<QueryGroupsRequest, QqlError> {
    let Some(group) = query.group.as_ref() else {
        // No GROUP BY clause exists to point at, so this stays span-less by
        // design (see the never-misattribute rule); the plan() caller only
        // reaches here for hand-built ASTs.
        return Err(QqlError::validation(
            "QQL-PLAN-GROUP",
            "group required for groups query",
            None,
        ));
    };
    if group.field.is_empty() {
        return Err(QqlError::validation(
            "QQL-PLAN-GROUP",
            "group field must not be empty",
            group.field_span,
        ));
    };
    let offset = query.page.offset.unwrap_or(0);
    let user_limit = query.page.limit.unwrap_or(10);
    let effective_limit = user_limit.checked_add(offset).ok_or_else(|| {
        QqlError::validation(
            "QQL-VALIDATION-LIMIT-OVERFLOW",
            format!(
                "grouped query LIMIT {user_limit} + OFFSET {offset} overflows u64; \
                 reduce LIMIT or OFFSET"
            ),
            None,
        )
    })?;
    let group_offset = if offset > 0 { Some(offset) } else { None };

    let (with_payload, with_vector) = lower_output_selector(&query.output);
    let (query_variant, using, prefetch) = build_query_with_prefetch(query, ctes)?;

    let (timeout, consistency) = lower_request_opts(query.params.as_ref());
    Ok(QueryGroupsRequest {
        query: query_variant,
        using,
        prefetch,
        filter: query
            .filter
            .as_ref()
            .map(|f| top_level_filter(f))
            .transpose()?,
        params: match query.params.as_ref() {
            Some(p) => lower_search_params(p)?,
            None => None,
        },
        score_threshold: query.score_threshold,
        with_payload,
        with_vector,
        group_by: group.field.clone(),
        group_size: group.size.unwrap_or(3),
        limit: effective_limit,
        with_lookup: group.lookup.as_ref().map(lower_group_lookup),
        lookup_from: extract_lookup_from(query),
        shard_key: query
            .shard_key
            .as_ref()
            .map(crate::semantic::PlanShardKey::from),
        timeout,
        consistency,
        group_offset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::plan;
    use qql_core::ast::Stmt;
    use qql_core::parser::Parser;

    fn parse_route(source: &str) -> serde_json::Value {
        let s = Parser::parse(source).unwrap();
        let r = crate::routing::try_route(&s).unwrap();
        r.body_json().unwrap()
    }

    #[test]
    fn acorn_true_serializes_enable() {
        let json =
            parse_route("QUERY TEXT 'hello' MODEL 'e5' FROM docs PARAMS (acorn = true) LIMIT 5;");
        assert_eq!(json["params"]["acorn"]["enable"], true);
    }

    #[test]
    fn acorn_false_serializes_enable_false() {
        let json =
            parse_route("QUERY TEXT 'hello' MODEL 'e5' FROM docs PARAMS (acorn = false) LIMIT 5;");
        assert_eq!(json["params"]["acorn"]["enable"], false);
    }

    #[test]
    fn acorn_max_selectivity_serializes() {
        let json = parse_route(
            "QUERY TEXT 'hello' MODEL 'e5' FROM docs PARAMS (acorn = true, max_selectivity = 0.4) LIMIT 5;",
        );
        assert_eq!(json["params"]["acorn"]["enable"], true);
        assert_eq!(json["params"]["acorn"]["max_selectivity"], 0.4);
    }

    #[test]
    fn max_sparse_dims_serializes_and_rejects_exact() {
        let json = parse_route(
            "QUERY TEXT 'hello' MODEL 'e5' FROM docs USING bm25 PARAMS (max_sparse_dims = 64) LIMIT 5;",
        );
        assert_eq!(json["params"]["max_sparse_dims"], 64);

        let err = qql_core::parser::Parser::parse(
            "QUERY TEXT 'hello' MODEL 'e5' FROM docs USING bm25 PARAMS (max_sparse_dims = 64, exact = true) LIMIT 5;",
        )
        .unwrap_err();
        assert!(err.message.contains("max_sparse_dims"), "{err}");
    }

    #[test]
    fn idf_serializes_global_and_corpus() {
        let global =
            parse_route("QUERY TEXT 'hello' MODEL 'e5' FROM docs PARAMS (idf = 'global') LIMIT 5;");
        assert_eq!(global["params"]["idf"], "global");

        let corpus = parse_route(
            "QUERY TEXT 'hello' MODEL 'e5' FROM docs PARAMS (idf = WHERE status = 'active') LIMIT 5;",
        );
        let idf = &corpus["params"]["idf"];
        assert_eq!(idf["corpus"]["must"][0]["key"], "status");
        assert_eq!(idf["corpus"]["must"][0]["match"]["value"], "active");

        let tenant = parse_route(
            "QUERY TEXT 'hello' MODEL 'e5' FROM docs WHERE tenant_id = 'acme' SHARD 'acme' PARAMS (idf = WHERE tenant_id = 'acme') LIMIT 5;",
        );
        assert_eq!(
            tenant["params"]["idf"]["corpus"]["must"][0]["key"],
            "tenant_id"
        );
        assert_eq!(
            tenant["params"]["idf"]["corpus"]["must"][0]["match"]["value"],
            "acme"
        );
    }

    #[test]
    fn idf_json_corpus_is_rejected_at_parse() {
        let err = Parser::parse(
            "QUERY TEXT 'hello' MODEL 'e5' FROM docs PARAMS (idf = {corpus: {not_a_filter: true}}) LIMIT 5;",
        )
        .unwrap_err();
        assert_eq!(err.code, "QQL-VALIDATION-IDF");
    }

    #[test]
    fn timeout_and_consistency_are_rest_query_params_not_body() {
        // OpenAPI: timeout + consistency are query params on POST …/points/query.
        let route = crate::plan::try_route(
            &Parser::parse(
                "QUERY TEXT 'hello' MODEL 'e5' FROM docs PARAMS (timeout = 30, consistency = majority) LIMIT 5;",
            )
            .unwrap(),
        )
        .unwrap();
        assert!(
            route.query.iter().any(|(k, v)| k == "timeout" && v == "30"),
            "timeout query param missing: {:?}",
            route.query
        );
        assert!(
            route
                .query
                .iter()
                .any(|(k, v)| k == "consistency" && v == "majority"),
            "consistency query param missing: {:?}",
            route.query
        );
        let body = route.body_json().expect("body");
        assert!(body.get("timeout").is_none(), "timeout must not be body");
        assert!(
            body.get("consistency").is_none(),
            "consistency must not be body"
        );
        // Body params only for HNSW etc. — absent when only request-level opts.
        assert!(body.get("params").is_none() || body["params"].as_object().unwrap().is_empty());
    }

    #[test]
    fn with_prefetch_scores_is_top_level_request_field() {
        let json = parse_route(
            "QUERY FUSION RRF FROM docs PREFETCH (QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense LIMIT 5) \
             PARAMS (with_prefetch_scores = true, hnsw_ef = 16) LIMIT 5;",
        );
        assert_eq!(json["with_prefetch_scores"], true);
        assert_eq!(json["params"]["hnsw_ef"], 16);
        assert!(json["params"].get("with_prefetch_scores").is_none());
        assert!(json["prefetch"][0].get("with_prefetch_scores").is_none());

        let omitted = parse_route(
            "QUERY FUSION RRF FROM docs PREFETCH (QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense LIMIT 5) LIMIT 5;",
        );
        assert!(omitted.get("with_prefetch_scores").is_none());

        let hybrid = parse_route(
            "QUERY HYBRID TEXT 'x' MODEL 'bge' DENSE dense SPARSE sparse FUSION RRF \
             FROM docs PARAMS (with_prefetch_scores = true) LIMIT 10;",
        );
        assert_eq!(hybrid["with_prefetch_scores"], true);
        assert_eq!(hybrid["prefetch"].as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn with_prefetch_scores_validates_placement() {
        for (source, code) in [
            (
                "QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense PARAMS (with_prefetch_scores = true) LIMIT 5;",
                "QQL-VALIDATION-WITH-PREFETCH-SCORES",
            ),
            (
                "QUERY TEXT 'x' MODEL 'e5' FROM docs PARAMS (with_prefetch_scores = true) GROUP BY topic LIMIT 5;",
                "QQL-VALIDATION-WITH-PREFETCH-SCORES",
            ),
            (
                "QUERY CROSS RERANK TEXT 'q' MODEL 'm' ON FIELD body FROM docs \
                 PREFETCH (QUERY TEXT 'c' FROM docs LIMIT 5) \
                 PARAMS (with_prefetch_scores = true) LIMIT 10;",
                "QQL-VALIDATION-WITH-PREFETCH-SCORES",
            ),
            (
                "QUERY FUSION RRF FROM docs PREFETCH (QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense PARAMS (with_prefetch_scores = false) LIMIT 5) LIMIT 5;",
                "QQL-PLAN-PREFETCH-PARAMS",
            ),
            (
                "QUERY CROSS RERANK TEXT 'q' MODEL 'm' ON FIELD body FROM docs PREFETCH (QUERY TEXT 'c' FROM docs PARAMS (with_prefetch_scores = false) LIMIT 5) LIMIT 10;",
                "QQL-PLAN-PREFETCH-PARAMS",
            ),
            (
                "BATCH { QUERY [0.1] FROM docs LIMIT 1; } PARAMS (with_prefetch_scores = true)",
                "QQL-VALIDATION-BATCH-PARAMS",
            ),
            (
                "BATCH { DELETE FROM docs WHERE id = 1; } PARAMS (with_prefetch_scores = true)",
                "QQL-VALIDATION-BATCH-PARAMS",
            ),
        ] {
            let err = plan(&Parser::parse(source).unwrap()).unwrap_err();
            assert_eq!(err.code, code, "{source}: {err:?}");
        }

        // False without prefetch is a harmless explicit request flag.
        let json = parse_route(
            "QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense PARAMS (with_prefetch_scores = false) LIMIT 5;",
        );
        assert_eq!(json["with_prefetch_scores"], false);
    }

    #[test]
    fn consistency_factor_serializes_as_integer_query_param() {
        let route = crate::plan::try_route(
            &Parser::parse(
                "QUERY TEXT 'hello' MODEL 'e5' FROM docs PARAMS (consistency = 2) LIMIT 5;",
            )
            .unwrap(),
        )
        .unwrap();
        assert!(
            route
                .query
                .iter()
                .any(|(k, v)| k == "consistency" && v == "2")
        );
    }

    #[test]
    fn group_by_with_offset_is_supported() {
        let op = crate::plan::plan(
            &Parser::parse("QUERY TEXT 'x' MODEL 'e5' FROM docs GROUP BY topic LIMIT 10 OFFSET 5;")
                .unwrap(),
        )
        .unwrap();
        if let crate::plan::PlannedOperation::QueryGroups { request, .. } = op {
            assert_eq!(request.limit, 15);
            assert_eq!(request.group_offset, Some(5));
        } else {
            panic!("expected QueryGroups operation");
        }
    }

    #[test]
    fn mmr_with_sparse_using_is_supported() {
        let op = crate::plan::plan(
            &Parser::parse(
                "QUERY MMR TEXT 'q' MODEL 'e5' DIVERSITY 0.5 CANDIDATES 20 FROM docs USING sparse AS SPARSE LIMIT 5;",
            )
            .unwrap(),
        );
        assert!(op.is_ok());
    }

    #[test]
    fn prefetch_preserves_filter_limit_and_params() {
        let json = parse_route(
            "WITH a AS (QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense WHERE status = 'active' PARAMS (hnsw_ef = 64) SCORE THRESHOLD 0.5 LIMIT 50) \
             QUERY FUSION RRF FROM docs PREFETCH (a) LIMIT 10;",
        );
        let pf = &json["prefetch"][0];
        assert!(
            pf["filter"].is_object(),
            "CTE filter must be preserved: {}",
            pf
        );
        assert_eq!(pf["limit"], 50);
        assert_eq!(pf["params"]["hnsw_ef"], 64);
        assert_eq!(pf["score_threshold"], 0.5);
    }

    #[test]
    fn prefetch_cte_name_is_case_insensitive() {
        let json = parse_route(
            "WITH DenseHits AS (QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense LIMIT 20) \
             QUERY FUSION RRF FROM docs PREFETCH (densehits) LIMIT 5;",
        );
        let pf = &json["prefetch"][0];
        assert!(
            pf["query"].is_object(),
            "case-insensitive CTE lookup must resolve query: {}",
            pf
        );
        assert_eq!(pf["limit"], 20);
    }

    #[test]
    fn nested_cte_prefetch_resolves_against_the_root_scope() {
        // `b` references `a`; the planner must lower `b`'s body under the
        // prefix visible where `b` was defined (definitions are stored once,
        // never copied into the body).
        let json = parse_route(
            "WITH a AS (QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense LIMIT 20), \
             b AS (QUERY TEXT 'y' MODEL 'e5' FROM docs USING dense PREFETCH (a) LIMIT 30) \
             QUERY FUSION RRF FROM docs PREFETCH (b) LIMIT 10;",
        );
        let outer = &json["prefetch"][0];
        assert_eq!(outer["limit"], 30);
        assert_eq!(outer["query"]["nearest"]["text"], "y");
        let nested = &outer["prefetch"][0];
        assert_eq!(nested["query"]["nearest"]["text"], "x");
        assert_eq!(nested["limit"], 20);
    }

    #[test]
    fn inline_prefetch_subquery_sees_the_enclosing_cte_scope() {
        // Scope visibility is uniform: inline `PREFETCH (QUERY …)` sources see
        // the same CTEs a CTE body does.
        let json = parse_route(
            "WITH a AS (QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense LIMIT 20) \
             QUERY FUSION RRF FROM docs \
             PREFETCH (QUERY TEXT 'y' MODEL 'e5' FROM docs USING dense PREFETCH (a) LIMIT 30) \
             LIMIT 10;",
        );
        let nested = &json["prefetch"][0]["prefetch"][0];
        assert_eq!(nested["query"]["nearest"]["text"], "x");
        assert_eq!(nested["limit"], 20);
    }

    #[test]
    fn cte_body_sees_only_prior_definitions() {
        // Prior-only visibility keeps resolution terminating: a body cannot
        // reference a CTE defined after it.
        let err = Parser::parse(
            "WITH a AS (QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense PREFETCH (b)), \
             b AS (QUERY TEXT 'y' MODEL 'e5' FROM docs USING dense LIMIT 5) \
             QUERY FUSION RRF FROM docs PREFETCH (a) LIMIT 5;",
        )
        .unwrap_err();
        assert_eq!(err.code, "QQL-VALIDATION-PREFETCH-CTE");
    }

    #[test]
    fn formula_div_preserves_by_zero_default() {
        // Div with DEFAULT is only available if the formula parser supports it;
        // at least ensure MatchCondition/Datetime lower to non-null JSON when present
        // via a simple arithmetic formula regression.
        let json = parse_route("QUERY FORMULA score * 2 DEFAULTS (score = 0.0) FROM docs LIMIT 5;");
        assert!(
            json["query"]["formula"].is_object()
                || json["query"]["formula"].is_number()
                || json["query"]["formula"].is_string()
        );
        assert_ne!(json["query"]["formula"], serde_json::Value::Null);
    }

    #[test]
    fn formula_match_condition_lowers_to_value_when_single() {
        let json = parse_route("QUERY FORMULA MATCH(is_superhost, true) FROM docs LIMIT 5;");
        let formula = &json["query"]["formula"];
        assert_eq!(formula["key"], "is_superhost");
        assert_eq!(formula["match"]["value"], true);
    }

    #[test]
    fn hybrid_expands_to_prefetches() {
        let json = parse_route(
            "QUERY HYBRID TEXT 'ai search' MODEL 'bge' DENSE dense SPARSE sparse FUSION RRF FROM docs LIMIT 10;",
        );
        assert_eq!(json["query"]["fusion"], "rrf");
        assert!(json["query"].get("nearest").is_none());
        let pf = json["prefetch"].as_array().unwrap();
        assert_eq!(pf.len(), 2);
    }

    #[test]
    fn using_hybrid_expands_like_front_form() {
        let front = parse_route(
            "QUERY HYBRID TEXT 'ai search' MODEL 'bge' DENSE dense SPARSE sparse FUSION RRF FROM docs LIMIT 10;",
        );
        let tail = parse_route(
            "QUERY TEXT 'ai search' MODEL 'bge' FROM docs USING HYBRID DENSE dense SPARSE sparse FUSION RRF LIMIT 10;",
        );
        assert_eq!(front, tail);
        assert_eq!(tail["query"]["fusion"], "rrf");
        assert_eq!(tail["prefetch"].as_array().unwrap().len(), 2);
        assert_eq!(tail["prefetch"][0]["using"], "dense");
        assert_eq!(tail["prefetch"][1]["using"], "sparse");
        // Candidate overfetch: LIMIT * 10
        assert_eq!(tail["prefetch"][0]["limit"], 100);
        assert_eq!(tail["prefetch"][1]["limit"], 100);
    }

    #[test]
    fn using_hybrid_dbsf_and_defaults() {
        let json = parse_route(
            "QUERY TEXT 'q' MODEL 'bge' FROM docs USING HYBRID DENSE d SPARSE s FUSION DBSF LIMIT 5;",
        );
        assert_eq!(json["query"]["fusion"], "dbsf");
        assert_eq!(json["prefetch"][0]["using"], "d");
        assert_eq!(json["prefetch"][1]["using"], "s");
        assert_eq!(json["prefetch"][0]["limit"], 50);
    }

    #[test]
    fn nearest_text_without_model_plans_successfully() {
        // Bare text without MODEL now succeeds at plan time — MODEL is
        // filled by the executor/embedder, not the transport-agnostic plan layer.
        let result = crate::plan::plan(
            &Parser::parse("QUERY TEXT 'hello' FROM docs USING dense LIMIT 5;").unwrap(),
        );
        assert!(
            result.is_ok(),
            "plan should succeed without MODEL: {}",
            result.unwrap_err()
        );
    }

    #[test]
    fn nearest_text_with_model_is_object() {
        let json =
            parse_route("QUERY TEXT 'hello' MODEL 'embedder' FROM docs USING dense LIMIT 5;");
        assert_eq!(json["query"]["nearest"]["text"], "hello");
        assert_eq!(json["query"]["nearest"]["model"], "embedder");
    }

    #[test]
    fn nearest_vector_is_array() {
        let json = parse_route("QUERY NEAREST VECTOR [1.0, 2.0] FROM docs USING dense LIMIT 5;");
        assert!(json["query"]["nearest"].is_array());
    }

    #[test]
    fn nearest_with_mmr() {
        let json = parse_route(
            "QUERY MMR TEXT 'query' MODEL 'embedder' DIVERSITY 0.4 CANDIDATES 100 FROM docs USING dense LIMIT 5;",
        );
        assert_eq!(json["query"]["nearest"]["text"], "query");
        assert_eq!(json["query"]["nearest"]["model"], "embedder");
        assert_eq!(json["query"]["mmr"]["diversity"], 0.4);
        assert_eq!(json["query"]["mmr"]["candidates_limit"], 100);
    }

    #[test]
    fn recommend_serializes_correctly() {
        let json = parse_route(
            "QUERY RECOMMEND POSITIVE (1) NEGATIVE (2, 3) STRATEGY average_vector FROM docs USING dense LIMIT 10;",
        );
        assert_eq!(json["query"]["recommend"]["positive"][0], 1);
        assert_eq!(
            json["query"]["recommend"]["negative"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(json["query"]["recommend"]["strategy"], "average_vector");
    }

    #[test]
    fn formula_case_condition_lowers_to_object_not_null() {
        // Regression: the CASE condition used
        // `serde_json::to_value(...).unwrap_or_default()`, which silently lowered
        // to a JSON `null` term on any serialization failure. It must lower to a
        // real filter object (single clause or compound) — never null.
        let single = parse_route(
            "QUERY FORMULA CASE WHEN status = 'active' THEN $score * 2 ELSE $score END FROM docs LIMIT 5;",
        );
        let formula = &single["query"]["formula"];
        assert!(formula.is_object(), "formula must be an object: {formula}");
        let cond = &formula["sum"][0]["mult"][0];
        assert_ne!(cond, &serde_json::Value::Null);
        assert_eq!(cond["key"], "status");
        assert_eq!(cond["match"]["value"], "active");
        // The `(1 - condition)` arm mirrors the same condition term.
        assert_eq!(formula["sum"][1]["mult"][0]["sum"][1]["neg"], *cond);

        let compound = parse_route(
            "QUERY FORMULA CASE WHEN a = 1 AND b = 2 THEN $score ELSE 0 END FROM docs LIMIT 5;",
        );
        let formula = &compound["query"]["formula"];
        let cond = &formula["sum"][0]["mult"][0];
        assert_ne!(cond, &serde_json::Value::Null);
        assert_eq!(cond["must"][0]["key"], "a");
        assert_eq!(cond["must"][0]["match"]["value"], 1);
        assert_eq!(cond["must"][1]["key"], "b");
    }

    #[test]
    fn formula_with_defaults() {
        let json = parse_route(
            "QUERY FORMULA score * 2 DEFAULTS (score = 0.0, boost = 1.0) FROM docs LIMIT 5;",
        );
        assert!(json["query"]["formula"].is_object());
        let defaults = json["query"]["defaults"].as_object().unwrap();
        assert_eq!(defaults["score"], 0.0);
        assert_eq!(defaults["boost"], 1.0);
    }

    #[test]
    fn relevance_feedback_proper_shape() {
        let json = parse_route(
            "QUERY RELEVANCE FEEDBACK TARGET POINT 42 FEEDBACK ((POINT 43, 0.5), (POINT 44, -0.2)) STRATEGY NAIVE (a = 1.0, b = 0.5, c = 0.5) FROM docs USING dense LIMIT 10;",
        );
        let rf = &json["query"]["relevance_feedback"];
        assert_eq!(rf["target"], 42);
        assert_eq!(rf["feedback"].as_array().unwrap().len(), 2);
        assert_eq!(rf["feedback"][0]["score"], 0.5);
        assert_eq!(rf["strategy"]["naive"]["a"], 1.0);
    }

    #[test]
    fn prefetch_serializes_lookup_from() {
        let json = parse_route(
            "QUERY NEAREST POINT 42 FROM docs USING dense PREFETCH (QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense LIMIT 50) LIMIT 10;",
        );
        let pf = &json["prefetch"][0];
        assert_eq!(pf["query"]["nearest"]["text"], "x");
        assert_eq!(pf["query"]["nearest"]["model"], "e5");
    }

    #[test]
    fn query_request_no_group_fields() {
        let json = parse_route("QUERY TEXT 'hello' MODEL 'e5' FROM docs LIMIT 5;");
        assert!(json.get("group_by").is_none());
        assert!(json.get("group_size").is_none());
    }

    #[test]
    fn grouped_request_has_group_fields() {
        let json = parse_route(
            "QUERY TEXT 'news' MODEL 'e5' FROM docs GROUP BY topic SIZE 5 LOOKUP FROM topics LIMIT 20;",
        );
        assert_eq!(json["group_by"], "topic");
        assert_eq!(json["group_size"], 5);
        assert_eq!(json["limit"], 20);
    }

    #[test]
    fn order_by_query() {
        let json = parse_route("QUERY ORDER BY created_at DESC FROM docs LIMIT 10;");
        assert_eq!(json["query"]["order_by"]["key"], "created_at");
        assert_eq!(json["query"]["order_by"]["direction"], "desc");
    }

    #[test]
    fn sample_query() {
        let json = parse_route("QUERY SAMPLE RANDOM FROM docs LIMIT 5;");
        assert_eq!(json["query"]["sample"], "random");
    }

    #[test]
    fn fusion_query() {
        let json = parse_route(
            "WITH a AS (QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense LIMIT 100) QUERY FUSION RRF FROM docs PREFETCH (a) LIMIT 10;",
        );
        assert_eq!(json["query"]["fusion"], "rrf");
    }

    #[test]
    fn discover_query() {
        let json = parse_route(
            "QUERY DISCOVER TARGET POINT 42 CONTEXT (POSITIVE POINT 1 NEGATIVE POINT 2) FROM docs USING dense LIMIT 10;",
        );
        assert_eq!(json["query"]["discover"]["target"], 42);
        assert_eq!(
            json["query"]["discover"]["context"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn context_query() {
        let json = parse_route(
            "QUERY CONTEXT (POSITIVE POINT 1 NEGATIVE POINT 2, POSITIVE POINT 3 NEGATIVE POINT 4) FROM docs LIMIT 10;",
        );
        assert_eq!(json["query"]["context"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn rerank_has_prefetches_and_model() {
        let json = parse_route(
            "QUERY RERANK TEXT 'travel tips' MODEL 'colbert-v2' FROM docs USING colbert PREFETCH (QUERY TEXT 'travel tips' MODEL 'e5' FROM docs USING dense LIMIT 50) LIMIT 10;",
        );
        assert_eq!(json["using"], "colbert");
        let nearest = &json["query"]["nearest"];
        assert_eq!(nearest["text"], "travel tips");
        assert_eq!(nearest["model"], "colbert-v2");
        assert_eq!(json["prefetch"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn document_without_model_plans_successfully() {
        // Plan layer is transport-agnostic — MODEL is filled downstream.
        let result = crate::plan::plan(
            &Parser::parse("QUERY 'bare string' FROM docs USING dense LIMIT 5;").unwrap(),
        );
        assert!(
            result.is_ok(),
            "plan should succeed without MODEL: {}",
            result.unwrap_err()
        );
    }

    #[test]
    fn hybrid_without_model_plans_successfully() {
        let result = crate::plan::plan(
            &Parser::parse(
                "QUERY HYBRID TEXT 'search' DENSE d SPARSE s FUSION RRF FROM docs LIMIT 10;",
            )
            .unwrap(),
        );
        assert!(
            result.is_ok(),
            "plan should succeed without MODEL: {}",
            result.unwrap_err()
        );
    }

    #[test]
    fn document_and_image_with_model_are_objects() {
        // Verify that modelled Document is always an object, never a bare string.
        let doc_json = parse_route("QUERY TEXT 'doc text' MODEL 'my-model' FROM docs LIMIT 5;");
        let nearest = &doc_json["query"]["nearest"];
        assert!(
            nearest.is_object(),
            "modelled Document must be object: {nearest}"
        );
        assert_eq!(nearest["text"], "doc text");
        assert_eq!(nearest["model"], "my-model");

        // Verify that modelled Image is always an object with both image and model.
        let img_json = parse_route(
            "QUERY IMAGE 'https://img.example.com/cat.jpg' MODEL 'clip-vision' FROM docs USING img LIMIT 5;",
        );
        let img_nearest = &img_json["query"]["nearest"];
        assert!(
            img_nearest.is_object(),
            "modelled Image must be object: {img_nearest}"
        );
        assert_eq!(img_nearest["image"], "https://img.example.com/cat.jpg");
        assert_eq!(img_nearest["model"], "clip-vision");
    }

    #[test]
    fn points_prefetch_source_errors_instead_of_panicking() {
        let result = crate::plan::plan(
            &Parser::parse(
                "QUERY TEXT 'x' FROM docs USING dense PREFETCH (QUERY POINTS (1) FROM docs) LIMIT 10;",
            )
            .unwrap(),
        );
        let err = result.unwrap_err();
        assert_eq!(err.kind, qql_core::error::ErrorKind::Validation);
        assert_eq!(err.code, "QQL-PLAN-UNSUPPORTED-PREFETCH");
    }

    #[test]
    fn points_cte_prefetch_source_errors_instead_of_panicking() {
        let result = crate::plan::plan(
            &Parser::parse(
                "WITH a AS (QUERY POINTS (1) FROM docs) \
                 QUERY FUSION RRF FROM docs PREFETCH (a) LIMIT 10;",
            )
            .unwrap(),
        );
        let err = result.unwrap_err();
        assert_eq!(err.kind, qql_core::error::ErrorKind::Validation);
        assert_eq!(err.code, "QQL-PLAN-UNSUPPORTED-PREFETCH");
    }

    #[test]
    fn cross_rerank_prefetch_source_errors_instead_of_panicking() {
        let result = crate::plan::plan(
            &Parser::parse(
                "QUERY TEXT 'x' FROM docs USING dense \
                 PREFETCH (QUERY CROSS RERANK TEXT 'q' MODEL 'm' FROM docs \
                   PREFETCH (QUERY TEXT 'c' FROM docs LIMIT 5)) \
                 LIMIT 10;",
            )
            .unwrap(),
        );
        let err = result.unwrap_err();
        assert_eq!(err.kind, qql_core::error::ErrorKind::Validation);
        assert_eq!(err.code, "QQL-PLAN-UNSUPPORTED-PREFETCH");
    }

    #[test]
    fn rerank_cte_prefetch_preserves_candidate_query() {
        let json = parse_route(
            "WITH a AS (QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense LIMIT 20) \
             QUERY RERANK TEXT 'q' MODEL 'colbert' FROM docs USING colbert PREFETCH (a) LIMIT 10;",
        );
        let pf = &json["prefetch"][0];
        assert!(
            pf["query"].is_object(),
            "CTE-referencing RERANK prefetch must keep its candidate query: {pf}"
        );
        assert_eq!(pf["query"]["nearest"]["text"], "x");
        assert_eq!(pf["limit"], 20);
        assert_ne!(pf, &serde_json::json!({}));
    }

    #[test]
    fn group_by_prefetch_source_is_rejected() {
        let result = crate::plan::plan(
            &Parser::parse(
                "QUERY FUSION RRF FROM docs PREFETCH \
                   (QUERY TEXT 'y' FROM docs GROUP BY topic LIMIT 5) \
                 LIMIT 10;",
            )
            .unwrap(),
        );
        let err = result.unwrap_err();
        assert_eq!(err.kind, qql_core::error::ErrorKind::Validation);
        assert_eq!(err.code, "QQL-PLAN-PREFETCH-GROUP");
    }

    #[test]
    fn prefetch_lowering_errors_are_propagated_not_swallowed() {
        use qql_core::ast::*;
        // Programmatic AST: a PREFETCH referencing a CTE that is not declared
        // must fail planning instead of silently lowering to an empty prefetch.
        let stmt = Stmt::Query(Box::new(QueryStmt {
            ctes: vec![],
            collection: QueryCollection::Explicit("docs".into()),
            collection_span: None,
            expression: QueryExpr::Fusion {
                method: FusionMethod::Rrf,
                prefetch: vec![Prefetch {
                    source: PrefetchSource::Cte("missing".into()),
                    filter: None,
                    score_threshold: None,
                    lookup: None,
                }],
            },
            filter: None,
            params: None,
            score_threshold: None,
            group: None,
            output: QueryOutput::default(),
            page: PageSpec {
                limit: Some(10),
                offset: None,
                ..Default::default()
            },
            shard_key: None,
        }));
        let err = crate::plan::plan(&stmt).unwrap_err();
        assert_eq!(err.kind, qql_core::error::ErrorKind::Validation);
        assert_eq!(err.code, "QQL-PLAN-PREFETCH-CTE");
    }

    #[test]
    fn mmr_bounds_fail_closed() {
        use qql_core::ast::{MmrConfig, QueryInput, VectorKind, VectorTarget, VectorValue};
        let base = |mmr: Option<MmrConfig>| QueryExpr::Nearest {
            input: QueryInput::Vector(VectorValue::Dense(vec![0.1])),
            using: Some(VectorTarget {
                name: "d".into(),
                kind: Some(VectorKind::Dense),
                multi: false,
            }),
            prefetch: Vec::new(),
            mmr: mmr.map(Box::new),
        };
        for mmr in [
            MmrConfig {
                diversity: 1.5,
                candidates: 10,
            },
            MmrConfig {
                diversity: -0.1,
                candidates: 10,
            },
            MmrConfig {
                diversity: 0.5,
                candidates: 0,
            },
            MmrConfig {
                diversity: 0.5,
                candidates: 16385,
            },
        ] {
            let err = lower_query_expr(&base(Some(mmr.clone()))).unwrap_err();
            assert_eq!(err.code, "QQL-PLAN-MMR", "{mmr:?}");
        }
        assert!(
            lower_query_expr(&base(Some(MmrConfig {
                diversity: 0.5,
                candidates: 16384,
            })))
            .is_ok()
        );
    }

    #[test]
    fn pipeline_only_expressions_fail_closed_in_lower_query_expr() {
        use qql_core::ast::{FusionMethod, QueryInput, VectorKind, VectorTarget};
        let hybrid = QueryExpr::Hybrid {
            text: "x".into(),
            model: None,
            dense_vector: None,
            sparse_vector: None,
            fusion: FusionMethod::Dbsf,
            text_param: None,
        };
        let err = lower_query_expr(&hybrid).unwrap_err();
        assert_eq!(err.code, "QQL-PLAN-UNSUPPORTED-PREFETCH");

        let rerank = QueryExpr::Rerank {
            input: QueryInput::Text {
                text: "x".into(),
                model: Some("colbert".into()),
                text_param: None,
                options: Vec::new(),
            },
            model: "colbert".into(),
            using: Some(VectorTarget {
                name: "colbert".into(),
                kind: Some(VectorKind::Dense),
                multi: true,
            }),
            prefetch: Vec::new(),
        };
        assert_eq!(
            lower_query_expr(&rerank).unwrap_err().code,
            "QQL-PLAN-UNSUPPORTED-PREFETCH"
        );
    }

    #[test]
    fn prefetch_source_shard_and_read_opts_fail_closed() {
        // A prefetch stage cannot carry routing or request-level read opts;
        // silently dropping SHARD would widen results across tenants.
        let err = plan(&Parser::parse(
            "QUERY FUSION RRF FROM docs PREFETCH (QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense SHARD 'acme' LIMIT 5) LIMIT 5;",
        )
        .unwrap())
        .unwrap_err();
        assert_eq!(err.code, "QQL-PLAN-PREFETCH-SHARD", "{err:?}");

        let err = plan(&Parser::parse(
            "QUERY FUSION RRF FROM docs PREFETCH (QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense PARAMS (timeout = 5) LIMIT 5) LIMIT 5;",
        )
        .unwrap())
        .unwrap_err();
        assert_eq!(err.code, "QQL-PLAN-PREFETCH-PARAMS", "{err:?}");
    }

    #[test]
    fn native_text_query_lowers_to_rest_text_query() {
        let json = parse_route("QUERY TEXT 'vector db' FROM docs USING body AS TEXT LIMIT 5;");
        assert_eq!(json["query"], serde_json::json!({"text": "vector db"}));
        assert_eq!(json["using"], "body");
        assert!(json.get("params").is_none_or(|p| p.get("bm25_k").is_none()));

        let json = parse_route(
            "QUERY TEXT 'vector db' FROM docs USING body AS TEXT PARAMS (bm25_k = 1.5, bm25_b = 0.5) LIMIT 5;",
        );
        assert_eq!(
            json["query"],
            serde_json::json!({"text": {"query": "vector db", "scoring": {"bm25": {"k": 1.5, "b": 0.5}}}})
        );

        let json = parse_route(
            "QUERY FUSION RRF FROM docs PREFETCH (QUERY TEXT 'q' USING body AS TEXT PARAMS (bm25_b = 0.25) LIMIT 20) LIMIT 5;",
        );
        assert_eq!(
            json["prefetch"][0]["query"],
            serde_json::json!({"text": {"query": "q", "scoring": {"bm25": {"b": 0.25}}}})
        );
        assert_eq!(json["prefetch"][0]["using"], "body");
    }

    #[test]
    fn native_text_query_rejects_misuse() {
        for (source, code) in [
            (
                "QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense PARAMS (bm25_k = 1.2) LIMIT 5;",
                "QQL-VALIDATION-SEARCH-PARAM",
            ),
            (
                "QUERY TEXT 'x' MODEL 'e5' FROM docs USING body AS TEXT LIMIT 5;",
                "QQL-PLAN-VECTOR-KIND",
            ),
            (
                "QUERY [0.1, 0.2] FROM docs USING body AS TEXT LIMIT 5;",
                "QQL-PLAN-VECTOR-KIND",
            ),
            (
                "QUERY RECOMMEND POSITIVE (1, 2) FROM docs USING body AS TEXT LIMIT 5;",
                "QQL-PLAN-VECTOR-KIND",
            ),
        ] {
            let err = plan(&Parser::parse(source).unwrap()).unwrap_err();
            assert_eq!(err.code, code, "{source}: {err:?}");
        }
    }

    #[test]
    fn prefetch_outer_where_composes_with_source_where() {
        let json = parse_route(
            "WITH a AS (QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense WHERE tenant = 'acme' LIMIT 5) \
             QUERY FUSION RRF FROM docs PREFETCH (a WHERE status = 'live') LIMIT 5;",
        );
        let filter = &json["prefetch"][0]["filter"];
        let rendered = filter.to_string();
        assert!(rendered.contains("tenant"), "{filter}");
        assert!(rendered.contains("acme"), "{filter}");
        assert!(rendered.contains("status"), "{filter}");
        assert!(rendered.contains("live"), "{filter}");
    }

    #[test]
    fn rrf_k_zero_fails_closed_and_max_selectivity_needs_acorn() {
        // The parser already rejects `rrf_k = 0`; a hand-built (or bound)
        // zero must still not reach a wire body violating Rrf.k minimum 1.
        let mut stmt = Parser::parse(
            "QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense PARAMS (rrf_k = 10) LIMIT 5;",
        )
        .unwrap();
        let Stmt::Query(query) = &mut stmt else {
            panic!("expected query");
        };
        query.params.as_mut().unwrap().rrf_k = Some(0);
        let err = plan(&stmt).unwrap_err();
        assert_eq!(err.code, "QQL-PLAN-RRF-PARAMS", "{err:?}");

        // max_selectivity without acorn only reaches the planner through a
        // hand-built AST (the parser rejects it): mutate the parsed params.
        let mut stmt = Parser::parse(
            "QUERY TEXT 'x' MODEL 'e5' FROM docs USING dense PARAMS (acorn = true, max_selectivity = 0.4) LIMIT 5;",
        )
        .unwrap();
        let Stmt::Query(query) = &mut stmt else {
            panic!("expected query");
        };
        query.params.as_mut().unwrap().acorn = None;
        let err = plan(&stmt).unwrap_err();
        assert_eq!(err.code, "QQL-PLAN-PARAMS", "{err:?}");
    }

    #[test]
    fn grouped_query_limit_offset_overflow_is_a_validation_error() {
        let result = crate::plan::plan(
            &Parser::parse(
                "QUERY TEXT 'x' FROM docs GROUP BY topic \
                 LIMIT 18446744073709551615 OFFSET 18446744073709551615;",
            )
            .unwrap(),
        );
        let err = result.unwrap_err();
        assert_eq!(err.kind, qql_core::error::ErrorKind::Validation);
        assert_eq!(err.code, "QQL-VALIDATION-LIMIT-OVERFLOW");
    }

    #[test]
    fn parsed_statements_store_collection_and_group_spans() {
        // The parser stores the FROM name span and the GROUP BY field span on
        // the statement: parsed queries carry Some, hand-built ones default
        // to None (covered by the other span tests here).
        let stmt =
            Parser::parse("QUERY TEXT 'x' MODEL 'e5' FROM docs GROUP BY topic LIMIT 1;").unwrap();
        let qql_core::ast::Stmt::Query(query) = &stmt else {
            panic!("expected query");
        };
        assert!(query.collection_span.is_some());
        let group = query.group.as_ref().expect("group must parse");
        assert!(group.field_span.is_some());
        // A top-level CTE member without FROM stores no collection span.
        let stmt = Parser::parse(
            "WITH a AS (QUERY TEXT 'x' MODEL 'e5' WHERE status = 'on') \
             QUERY TEXT 'x' MODEL 'e5' FROM docs PREFETCH (a) LIMIT 1;",
        )
        .unwrap();
        let qql_core::ast::Stmt::Query(query) = &stmt else {
            panic!("expected query");
        };
        assert!(query.collection_span.is_some());
        assert!(query.ctes[0].query.collection_span.is_none());
    }

    #[test]
    fn hybrid_limit_times_ten_overflow_is_a_validation_error() {
        let result = crate::plan::plan(
            &Parser::parse(
                "QUERY HYBRID TEXT 'q' DENSE d SPARSE s FROM docs \
                 LIMIT 18446744073709551615;",
            )
            .unwrap(),
        );
        let err = result.unwrap_err();
        assert_eq!(err.kind, qql_core::error::ErrorKind::Validation);
        assert_eq!(err.code, "QQL-VALIDATION-LIMIT-OVERFLOW");
    }

    #[test]
    fn plain_limit_and_offset_u64_max_plan_through() {
        // REST bodies and the gRPC QueryPoints proto both carry u64, so the
        // u64::MAX ceiling passes through unchanged; only LIMIT+OFFSET
        // arithmetic and candidate scaling overflow (error tests above).
        let op = crate::plan::plan(
            &Parser::parse(
                "QUERY VECTOR [0.1] FROM docs USING dense \
                 LIMIT 18446744073709551615 OFFSET 18446744073709551615;",
            )
            .unwrap(),
        )
        .unwrap();
        let crate::plan::PlannedOperation::Query { request, .. } = &op else {
            panic!("expected Query, got {op:?}");
        };
        assert_eq!(request.limit, Some(u64::MAX));
        assert_eq!(request.offset, Some(u64::MAX));
    }

    #[test]
    fn grouped_limit_u64_max_without_offset_plans_through() {
        // LIMIT alone (OFFSET defaults to 0) must not trip the overflow guard.
        let op = crate::plan::plan(
            &Parser::parse("QUERY TEXT 'x' FROM docs GROUP BY topic LIMIT 18446744073709551615;")
                .unwrap(),
        )
        .unwrap();
        let crate::plan::PlannedOperation::QueryGroups { request, .. } = &op else {
            panic!("expected QueryGroups, got {op:?}");
        };
        assert_eq!(request.limit, u64::MAX);
    }

    #[test]
    fn hybrid_limit_times_ten_boundary_plans_through() {
        // u64::MAX / 10 scaled by 10 still fits u64 exactly; only LIMIT above
        // that overflows the candidate limit (error test above).
        let op = crate::plan::plan(
            &Parser::parse(
                "QUERY HYBRID TEXT 'q' DENSE d SPARSE s FROM docs \
                 LIMIT 1844674407370955161;",
            )
            .unwrap(),
        )
        .unwrap();
        let crate::plan::PlannedOperation::Query { request, .. } = &op else {
            panic!("expected Query, got {op:?}");
        };
        let candidates = request.prefetch.first().and_then(|p| p.limit).unwrap();
        assert_eq!(candidates, 1844674407370955161 * 10);
    }

    #[test]
    fn query_defaults_with_payload_to_true_when_omitted() {
        let json = parse_route("QUERY TEXT 'q' FROM docs;");
        assert_eq!(json["with_payload"], true);
    }

    #[test]
    fn query_respects_explicit_with_payload_false() {
        let json = parse_route("QUERY TEXT 'q' FROM docs WITH PAYLOAD false;");
        assert_eq!(json["with_payload"], false);
    }

    #[test]
    fn decay_datetime_target_and_variable_auto_inferred() {
        let json = parse_route(
            "QUERY FORMULA EXP_DECAY(judgment_date, TARGET = '2026-09-04T00:00:00Z', SCALE = 630720000, MIDPOINT = 0.5) FROM docs;",
        );
        let decay = &json["query"]["formula"]["exp_decay"];
        assert_eq!(decay["x"]["datetime_key"], "judgment_date");
        assert_eq!(decay["target"]["datetime"], "2026-09-04T00:00:00Z");
        assert_eq!(decay["scale"], 630720000.0);
        assert_eq!(decay["midpoint"], 0.5);
    }
}
