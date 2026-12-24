use crate::ast::{
    ComparisonOp, EmbeddingSpec, FilterExpr, FormulaExpr, FusionMethod, PointEntry, PointId,
    QueryCollection, QueryExpr, QueryInput, Stmt, Value,
};
use crate::parser::Parser;

#[test]
fn nearest_text_is_default_shorthand() {
    let s = Parser::parse("QUERY 'hello' FROM docs;").unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::Nearest {
        input: QueryInput::Text { ref text, model: None, .. }, ..
    } if text == "hello"));
    assert_eq!(q.collection, QueryCollection::Explicit("docs".into()));
}

#[test]
fn sql_style_doubled_quote_is_decoded() {
    let stmt = Parser::parse("QUERY 'St. Peter''s Church' FROM docs LIMIT 1;").unwrap();
    let Stmt::Query(query) = stmt else {
        panic!("expected QUERY");
    };
    let QueryExpr::Nearest {
        input: QueryInput::Text { text, .. },
        ..
    } = query.expression
    else {
        panic!("expected nearest text query");
    };
    assert_eq!(text, "St. Peter's Church");
}

#[test]
fn sparse_upsert_embedding_is_explicit() {
    let stmt =
        Parser::parse("UPSERT INTO docs VALUES {id: 1, text: 'hello'} USING SPARSE VECTOR sparse")
            .unwrap();
    let crate::ast::Stmt::Upsert(upsert) = stmt else {
        panic!("expected upsert");
    };
    assert!(matches!(
        upsert.embedding,
        Some(crate::ast::EmbeddingSpec::Sparse { .. })
    ));
}

#[test]
fn nearest_explicit_text_with_model() {
    let s = Parser::parse("QUERY TEXT 'search' MODEL 'all-minilm' FROM docs;").unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::Nearest {
        input: QueryInput::Text { ref text, model: Some(ref m), .. }, ..
    } if text == "search" && m == "all-minilm"));
}

#[test]
fn nearest_vector() {
    let s = Parser::parse("QUERY NEAREST VECTOR [0.1, 0.2, 0.3] FROM docs USING dense LIMIT 5;")
        .unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::Nearest {
        input: QueryInput::Vector(_), using: Some(ref u), ..
    } if u.name == "dense"));
    assert_eq!(q.page.limit, Some(5));
}

#[test]
fn nearest_point() {
    let s = Parser::parse("QUERY NEAREST POINT 42 FROM docs USING dense;").unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::Nearest {
        input: QueryInput::Point(crate::ast::PointId::Number(42)), using: Some(ref u), ..
    } if u.name == "dense"));
}

#[test]
fn nearest_point_uuid() {
    let s = Parser::parse("QUERY NEAREST POINT 'abc-def' FROM docs USING dense;").unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::Nearest {
        input: QueryInput::Point(crate::ast::PointId::String(ref s)), ..
    } if s == "abc-def"));
}

#[test]
fn points_lookup() {
    let s = Parser::parse("QUERY POINTS (42, 'uuid-1') FROM docs WITH PAYLOAD true;").unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::Points { ref ids } if ids.len() == 2));
}

#[test]
fn recommend_with_strategy() {
    let s = Parser::parse(
        "QUERY RECOMMEND POSITIVE (1, 2) NEGATIVE (3) STRATEGY average_vector FROM docs USING dense;",
    ).unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::Recommend { .. }));
}

#[test]
fn context_search() {
    let s = Parser::parse(
        "QUERY CONTEXT (POSITIVE POINT 1 NEGATIVE POINT 2, POSITIVE POINT 3 NEGATIVE POINT 4) FROM docs;",
    ).unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::Context { ref pairs, .. } if pairs.len() == 2));
}

#[test]
fn discover_search() {
    let s = Parser::parse(
        "QUERY DISCOVER TARGET POINT 1 CONTEXT (POSITIVE POINT 2 NEGATIVE POINT 3) FROM docs;",
    )
    .unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::Discover { .. }));
}

#[test]
fn order_by() {
    let s = Parser::parse("QUERY ORDER BY created_at DESC FROM docs LIMIT 10;").unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::OrderBy { ref field, .. } if field == "created_at"));
}

#[test]
fn sample_random() {
    let s = Parser::parse("QUERY SAMPLE RANDOM FROM docs LIMIT 10;").unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::SampleRandom));
}

#[test]
fn fusion_with_prefetch() {
    let s = Parser::parse(
        "WITH d AS (QUERY TEXT 'x' USING dense LIMIT 100), s AS (QUERY TEXT 'x' USING sparse LIMIT 100) QUERY FUSION RRF FROM docs PREFETCH (d, s) LIMIT 10;",
    ).unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert_eq!(q.ctes.len(), 2);
    assert!(
        matches!(q.expression, QueryExpr::Fusion { method: FusionMethod::Rrf, ref prefetch } if prefetch.len() == 2)
    );
}

#[test]
fn fusion_dbsf() {
    let s = Parser::parse(
        "WITH d AS (QUERY TEXT 'x' USING dense LIMIT 100) QUERY FUSION DBSF FROM docs PREFETCH (d) LIMIT 10;",
    ).unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(
        q.expression,
        QueryExpr::Fusion {
            method: FusionMethod::Dbsf,
            ..
        }
    ));
}

#[test]
fn formula_query() {
    let s = Parser::parse("QUERY FORMULA $score + 1 DEFAULTS (missing = 0) FROM docs;").unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::Formula { .. }));
}

#[test]
fn formula_subtract_negative_literal() {
    // The lexer folds a leading `-` into numeric literals, so `1 - -2` lowers
    // to Sub(Constant(1), Constant(-2)) with no double negation: `-2` is one
    // signed token, and the binary minus is the single explicit operator.
    // (`--` after whitespace is always a line comment — see lexer_tests — so
    // the spaced form is the only way to write this.)
    let s = Parser::parse("QUERY FORMULA 1 - -2 FROM docs LIMIT 5;").unwrap();
    let Stmt::Query(q) = s else {
        panic!("expected query")
    };
    let QueryExpr::Formula { expression, .. } = &q.expression else {
        panic!("expected formula, got {:?}", q.expression);
    };
    let FormulaExpr::Sub { left, right } = expression.as_ref() else {
        panic!("expected Sub, got {expression:?}");
    };
    assert_eq!(**left, FormulaExpr::Constant { value: 1.0 });
    assert_eq!(**right, FormulaExpr::Constant { value: -2.0 });
}

#[test]
fn bare_nan_is_a_string_value_not_a_float() {
    // QQL has no NaN literal: a bare `NaN` is an identifier and falls back to
    // a string value like any bare identifier in filter position. Only
    // *numeric* non-finite forms exist, and those are rejected (see
    // `non_finite_float_literals_rejected`).
    let s = Parser::parse("QUERY TEXT 'x' FROM docs WHERE score >= NaN LIMIT 5;").unwrap();
    let Stmt::Query(q) = s else {
        panic!("expected query")
    };
    let Some(FilterExpr::Compare { value, .. }) = q.filter.as_deref() else {
        panic!("expected compare filter, got {:?}", q.filter);
    };
    assert!(matches!(value, Value::Str(v) if v == "NaN"));
}

#[test]
fn formula_query_div_default() {
    let res = Parser::parse(
        "QUERY FORMULA ($score / views [DEFAULT = 1.0]) * 10 DEFAULTS (score = 0.0) FROM docs LIMIT 10;",
    );
    assert!(res.is_ok(), "failed: {:?}", res.err());
}

#[test]
fn formula_max_min_acosh_functions() {
    let s = Parser::parse(
        "QUERY FORMULA MAX($score * 2.0, MIN($score, bonus)) + ACOSH(rank) DEFAULTS (score = 0.0) FROM docs LIMIT 10;",
    )
    .unwrap();
    let Stmt::Query(q) = s else { panic!() };
    let QueryExpr::Formula { expression, .. } = &q.expression else {
        panic!()
    };
    // Outer sum: MAX(...) + ACOSH(...)
    let FormulaExpr::Sum { left, right } = expression.as_ref() else {
        panic!()
    };
    let FormulaExpr::Max { args } = left.as_ref() else {
        panic!("expected MAX, got {left:?}")
    };
    assert_eq!(args.len(), 2, "MAX folds both operands");
    assert!(matches!(args[0], FormulaExpr::Mul { .. }));
    let FormulaExpr::Min { args } = &args[1] else {
        panic!("expected nested MIN, got {:?}", args[1])
    };
    assert_eq!(args.len(), 2);
    let FormulaExpr::Acosh { x, .. } = right.as_ref() else {
        panic!("expected ACOSH, got {right:?}")
    };
    assert!(matches!(x.as_ref(), FormulaExpr::Variable { name } if name == "rank"));
}

#[test]
fn decay_surplus_arguments_rejected() {
    // Surplus positional args used to be silently dropped (core-audit #13).
    for source in [
        "QUERY FORMULA EXP_DECAY(t, 0, 7, 0.5, 99) FROM docs;",
        "QUERY FORMULA GAUSS_DECAY(t, 0, 7, 0.5, 99) FROM docs;",
        "QUERY FORMULA LIN_DECAY(t, 0, 7, 0.5, 99) FROM docs;",
    ] {
        let err = Parser::parse(source).expect_err(&format!("expected arity error for: {source}"));
        assert_eq!(
            err.kind,
            crate::error::ErrorKind::Parse,
            "wrong kind: {source}"
        );
    }
    // Four positional args still parse.
    Parser::parse("QUERY FORMULA EXP_DECAY(t, 0, 7, 0.5) FROM docs;")
        .expect("four positional args are valid");
}

#[test]
fn geo_distance_accepts_uint_coordinates() {
    // core-audit #13: an unsigned lat/lon literal (Value::UInt) must not fall
    // through to the misleading "must have 'lat' key" error.
    Parser::parse(
        "QUERY FORMULA GEO_DISTANCE({lat: 18446744073709551615, lon: 0}, loc) FROM docs;",
    )
    .expect("UInt lat must be accepted");

    let err = Parser::parse("QUERY FORMULA GEO_DISTANCE({lat: 'x', lon: 122}, loc) FROM docs;")
        .expect_err("non-numeric lat must fail");
    assert!(
        err.message.contains("'lat' must be a number"),
        "unexpected message: {}",
        err.message
    );
}

#[test]
fn formula_domain_default_parsing() {
    let s = Parser::parse(
        "QUERY FORMULA ACOSH(rank) [DEFAULT = 0.0] + SQRT(score) [DEFAULT = 0.0] FROM docs;",
    )
    .unwrap();
    let Stmt::Query(q) = s else { panic!() };
    let QueryExpr::Formula { expression, .. } = &q.expression else {
        panic!()
    };
    let FormulaExpr::Sum { left, right } = expression.as_ref() else {
        panic!()
    };
    let FormulaExpr::Acosh { domain_default, .. } = left.as_ref() else {
        panic!()
    };
    assert_eq!(*domain_default, Some(0.0));
    let FormulaExpr::Sqrt { domain_default, .. } = right.as_ref() else {
        panic!()
    };
    assert_eq!(*domain_default, Some(0.0));

    let s2 =
        Parser::parse("QUERY FORMULA LOG(x) [DEFAULT = 1.0] + LN(y) [DEFAULT = 2.0] FROM docs;")
            .unwrap();
    let Stmt::Query(q2) = s2 else { panic!() };
    let QueryExpr::Formula {
        expression: expr2, ..
    } = &q2.expression
    else {
        panic!()
    };
    let FormulaExpr::Sum {
        left: l2,
        right: r2,
    } = expr2.as_ref()
    else {
        panic!()
    };
    let FormulaExpr::Log {
        domain_default: d_log,
        ..
    } = l2.as_ref()
    else {
        panic!()
    };
    assert_eq!(*d_log, Some(1.0));
    let FormulaExpr::Ln {
        domain_default: d_ln,
        ..
    } = r2.as_ref()
    else {
        panic!()
    };
    assert_eq!(*d_ln, Some(2.0));
}

#[test]
fn formula_functions_are_case_insensitive() {
    let s =
        Parser::parse("QUERY FORMULA max(1.0, min(2.0, 3.0)) DEFAULTS (score = 0.0) FROM docs;")
            .unwrap();
    let Stmt::Query(q) = s else { panic!() };
    let QueryExpr::Formula { expression, .. } = &q.expression else {
        panic!()
    };
    assert!(matches!(expression.as_ref(), FormulaExpr::Max { args } if args.len() == 2));
}

#[test]
fn relevance_feedback() {
    let s = Parser::parse(
        "QUERY RELEVANCE FEEDBACK TARGET POINT 1 FEEDBACK ((POINT 2, 0.8)) STRATEGY naive (a = 1, b = 0.5, c = 0.25) FROM docs;",
    ).unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::RelevanceFeedback { .. }));
}

#[test]
fn mmr_query() {
    let s = Parser::parse(
        "QUERY MMR TEXT 'diverse' DIVERSITY 0.4 CANDIDATES 50 FROM docs USING dense;",
    )
    .unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::Nearest {
        input: QueryInput::Text { ref text, .. }, mmr: Some(_), ..
    } if text == "diverse"));
}

#[test]
fn mmr_diversity_must_be_valid() {
    assert!(Parser::parse("QUERY MMR TEXT 'x' DIVERSITY 1.5 CANDIDATES 10 FROM docs;").is_err());
    assert!(Parser::parse("QUERY MMR TEXT 'x' DIVERSITY -0.1 CANDIDATES 10 FROM docs;").is_err());
    assert!(Parser::parse("QUERY MMR TEXT 'x' DIVERSITY 0.5 FROM docs;").is_err());
}

#[test]
fn hybrid_shorthand() {
    let s = Parser::parse(
        "QUERY HYBRID TEXT 'search' DENSE dense SPARSE sparse FUSION RRF FROM docs LIMIT 10;",
    )
    .unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::Hybrid {
        ref text, fusion: FusionMethod::Rrf, ..
    } if text == "search"));
}

#[test]
fn using_hybrid_shorthand_expands_to_hybrid() {
    // Tail form: QUERY TEXT … USING HYBRID … → same AST as QUERY HYBRID TEXT …
    let s = Parser::parse(
        "QUERY TEXT 'search' FROM docs USING HYBRID DENSE dense SPARSE sparse FUSION RRF LIMIT 10;",
    )
    .unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(
        q.expression,
        QueryExpr::Hybrid {
            ref text,
            dense_vector: Some(ref d),
            sparse_vector: Some(ref sp),
            fusion: FusionMethod::Rrf,
            model: None,
            ..
        } if text == "search" && d == "dense" && sp == "sparse"
    ));
}

#[test]
fn using_hybrid_defaults_fusion_rrf_and_omitted_names() {
    let s = Parser::parse("QUERY 'search' FROM docs USING HYBRID LIMIT 10;").unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(
        q.expression,
        QueryExpr::Hybrid {
            ref text,
            dense_vector: None,
            sparse_vector: None,
            fusion: FusionMethod::Rrf,
            model: None,
            ..
        } if text == "search"
    ));
}

#[test]
fn using_hybrid_preserves_model_and_dbsf() {
    let s = Parser::parse(
        "QUERY TEXT 'q' MODEL 'nomic' FROM docs USING HYBRID DENSE d SPARSE s FUSION DBSF LIMIT 5;",
    )
    .unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(
        q.expression,
        QueryExpr::Hybrid {
            ref text,
            model: Some(ref m),
            dense_vector: Some(ref d),
            sparse_vector: Some(ref sp),
            fusion: FusionMethod::Dbsf,
            ..
        } if text == "q" && m == "nomic" && d == "d" && sp == "s"
    ));
}

#[test]
fn using_hybrid_rejects_non_text_nearest() {
    assert!(Parser::parse("QUERY VECTOR [0.1, 0.2] FROM docs USING HYBRID LIMIT 10;").is_err());
    assert!(Parser::parse("QUERY IMAGE '/tmp/a.png' FROM docs USING HYBRID LIMIT 10;").is_err());
    assert!(
        Parser::parse(
            "QUERY MMR TEXT 'x' DIVERSITY 0.5 CANDIDATES 20 FROM docs USING HYBRID LIMIT 10;"
        )
        .is_err()
    );
    // Front-form already Hybrid — USING HYBRID is redundant/invalid.
    assert!(Parser::parse("QUERY HYBRID TEXT 'x' FROM docs USING HYBRID LIMIT 10;").is_err());
}

#[test]
fn rerank_query() {
    let s = Parser::parse(
        "WITH c AS (QUERY TEXT 'x' USING dense LIMIT 100) QUERY RERANK TEXT 'x' MODEL 'reranker' FROM docs USING colbert PREFETCH (c) LIMIT 10;",
    ).unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(q.expression, QueryExpr::Rerank {
        ref model, ref using, ..
    } if model == "reranker" && using.as_ref().is_some_and(|target| target.name == "colbert")));
}

#[test]
fn using_can_declare_an_arbitrary_sparse_vector() {
    let s = Parser::parse("QUERY TEXT 'search' FROM docs USING lexical_v2 AS SPARSE LIMIT 10;")
        .unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(
        q.expression,
        QueryExpr::Nearest {
            using: Some(crate::ast::VectorTarget {
                ref name,
                kind: Some(crate::ast::VectorKind::Sparse),
                multi: false,
            }),
            ..
        } if name == "lexical_v2"
    ));
}

#[test]
fn max_selectivity_requires_acorn() {
    assert!(Parser::parse("QUERY 'x' FROM docs PARAMS (max_selectivity = 0.5) LIMIT 1;").is_err());
    let ok =
        Parser::parse("QUERY 'x' FROM docs PARAMS (acorn = true, max_selectivity = 0.5) LIMIT 1;");
    assert!(ok.is_ok(), "{ok:?}");
}

#[test]
fn params_timeout_and_consistency() {
    use crate::ast::ReadConsistency;
    let s =
        Parser::parse("QUERY 'x' FROM docs PARAMS (timeout = 30, consistency = majority) LIMIT 5;")
            .unwrap();
    let Stmt::Query(q) = s else { panic!() };
    let p = q.params.as_ref().unwrap();
    assert_eq!(p.timeout, Some(30));
    assert_eq!(p.consistency, Some(ReadConsistency::Majority));

    let s = Parser::parse("QUERY 'x' FROM docs PARAMS (consistency = 2) LIMIT 5;").unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert_eq!(
        q.params.as_ref().unwrap().consistency,
        Some(ReadConsistency::Factor(2))
    );
}

#[test]
fn params_with_prefetch_scores_parses_and_formats() {
    let stmt =
        Parser::parse("QUERY 'x' FROM docs PARAMS (with_prefetch_scores = true) LIMIT 5;").unwrap();
    let Stmt::Query(q) = &stmt else { panic!() };
    assert_eq!(q.params.as_ref().unwrap().with_prefetch_scores, Some(true));
    let formatted = crate::fmt::format_stmt(&stmt);
    assert!(
        formatted.contains("with_prefetch_scores = true"),
        "{formatted}"
    );
    assert!(
        Parser::parse("QUERY 'x' FROM docs PARAMS (with_prefetch_scores = 1) LIMIT 5;").is_err()
    );
    let err = Parser::parse(
        "QUERY 'x' FROM docs PARAMS (with_prefetch_scores = true, with_prefetch_scores = false) LIMIT 5;",
    )
    .unwrap_err();
    assert_eq!(err.code, "QQL-PARSE-DUPLICATE-KEY");
}

#[test]
fn params_idf_global_and_corpus() {
    let s = Parser::parse("QUERY 'x' FROM docs PARAMS (idf = 'global') LIMIT 5;").unwrap();
    let Stmt::Query(q) = s else { panic!() };
    let idf = q.params.as_ref().unwrap().idf.as_ref().unwrap();
    assert!(idf.corpus.is_none(), "global scope must carry no corpus");

    let s = Parser::parse("QUERY 'x' FROM docs PARAMS (idf = WHERE status = 'active') LIMIT 5;")
        .unwrap();
    let Stmt::Query(q) = s else { panic!() };
    let idf = q.params.as_ref().unwrap().idf.as_ref().unwrap();
    match idf.corpus.as_ref().expect("corpus filter") {
        FilterExpr::Compare {
            field,
            op,
            value: Value::Str(value),
        } => {
            assert_eq!(field, "status");
            assert_eq!(*op, ComparisonOp::Eq);
            assert_eq!(value, "active");
        }
        other => panic!("expected compare corpus, got {other:?}"),
    }

    let tenant = Parser::parse(
        "QUERY 'x' FROM docs PARAMS (idf = WHERE tenant_id = 'acme' AND status = 'active') LIMIT 5;",
    )
    .unwrap();
    let Stmt::Query(q) = tenant else { panic!() };
    assert!(matches!(
        q.params
            .as_ref()
            .unwrap()
            .idf
            .as_ref()
            .unwrap()
            .corpus
            .as_ref()
            .unwrap(),
        FilterExpr::And { operands } if operands.len() == 2
    ));

    // Bare keyword global, and formatter round-trip of WHERE corpora.
    let s = Parser::parse("QUERY 'x' FROM docs PARAMS (idf = global) LIMIT 5;").unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(
        q.params
            .as_ref()
            .unwrap()
            .idf
            .as_ref()
            .unwrap()
            .corpus
            .is_none()
    );

    let formatted = crate::fmt::format_stmt(
        &Parser::parse("QUERY 'x' FROM docs PARAMS (idf = 'global') LIMIT 5;").unwrap(),
    );
    assert!(formatted.contains("idf = 'global'"), "{formatted}");
    let formatted = crate::fmt::format_stmt(
        &Parser::parse("QUERY 'x' FROM docs PARAMS (idf = WHERE tenant_id = 'acme') LIMIT 5;")
            .unwrap(),
    );
    assert!(
        formatted.contains("idf = WHERE tenant_id = 'acme'"),
        "{formatted}"
    );

    // JSON corpus objects and other non-filter values are rejected at parse.
    assert!(Parser::parse("QUERY 'x' FROM docs PARAMS (idf = 5) LIMIT 5;").is_err());
    assert!(Parser::parse("QUERY 'x' FROM docs PARAMS (idf = {foo: 1}) LIMIT 5;").is_err());
    assert!(Parser::parse(
        "QUERY 'x' FROM docs PARAMS (idf = {corpus: {must: [{key: 'status', match: {value: 'active'}}]}}) LIMIT 5;"
    )
    .is_err());
}

#[test]
fn shard_clause_parses_on_query_and_ctes_via_set_shard_key() {
    // Preferred path: SHARD in QQL
    let with_clause = Parser::parse(
        "WITH c AS (QUERY TEXT 'x' USING dense LIMIT 10) \
         QUERY FUSION RRF FROM docs PREFETCH (c) SHARD 'acme' LIMIT 5;",
    )
    .unwrap();
    let Stmt::Query(q) = &with_clause else {
        panic!()
    };
    assert_eq!(
        q.shard_key.clone(),
        Some(crate::ast::ShardKey::Keyword("acme".into()))
    );

    // Host path after parse: property setter (recurses into CTEs)
    let mut stmt = Parser::parse(
        "WITH c AS (QUERY TEXT 'x' USING dense LIMIT 10) \
         QUERY FUSION RRF FROM docs PREFETCH (c) LIMIT 5;",
    )
    .unwrap();
    assert!(stmt.set_shard_key(Some("acme".into())));
    let Stmt::Query(q) = &stmt else { panic!() };
    assert_eq!(
        q.shard_key.clone(),
        Some(crate::ast::ShardKey::Keyword("acme".into()))
    );
    assert_eq!(
        q.ctes[0].query.shard_key.clone(),
        Some(crate::ast::ShardKey::Keyword("acme".into()))
    );
    assert!(stmt.set_shard_key(Some(crate::ast::ShardKey::Keyword(String::new())))); // empty clears
    assert_eq!(stmt.shard_key(), None);
    assert!(
        !Parser::parse("SHOW COLLECTIONS")
            .unwrap()
            .set_shard_key(Some("x".into()))
    );
}

#[test]
fn mutation_shard_key_parses_from_qql() {
    let clear = Parser::parse("CLEAR PAYLOAD FROM docs WHERE id = 1 SHARD 'tenant-a';").unwrap();
    let Stmt::ClearPayload(c) = clear else {
        panic!("expected ClearPayload");
    };
    assert_eq!(
        c.shard_key.clone(),
        Some(crate::ast::ShardKey::Keyword("tenant-a".into()))
    );

    let del_vec =
        Parser::parse("DELETE VECTOR dense FROM docs WHERE id = 1 SHARD 'tenant-b';").unwrap();
    let Stmt::DeleteVector(d) = del_vec else {
        panic!("expected DeleteVector");
    };
    assert_eq!(
        d.shard_key.clone(),
        Some(crate::ast::ShardKey::Keyword("tenant-b".into()))
    );

    let upd_vec =
        Parser::parse("UPDATE docs SET VECTOR dense = [0.1, 0.2] WHERE id = 1 SHARD 'tenant-c';")
            .unwrap();
    let Stmt::UpdateVector(u) = upd_vec else {
        panic!("expected UpdateVector");
    };
    assert_eq!(
        u.shard_key.clone(),
        Some(crate::ast::ShardKey::Keyword("tenant-c".into()))
    );

    let upd_pay =
        Parser::parse("UPDATE docs SET PAYLOAD = {\"a\": 1} WHERE id = 1 SHARD 'tenant-d';")
            .unwrap();
    let Stmt::UpdatePayload(p) = upd_pay else {
        panic!("expected UpdatePayload");
    };
    assert_eq!(
        p.shard_key.clone(),
        Some(crate::ast::ShardKey::Keyword("tenant-d".into()))
    );

    let mut host = Parser::parse("CLEAR PAYLOAD FROM docs WHERE id = 2;").unwrap();
    assert!(host.set_shard_key(Some("injected".into())));
    assert_eq!(
        host.shard_key(),
        Some(&crate::ast::ShardKey::Keyword("injected".into()))
    );
}

#[test]
fn upsert_and_create_accept_numeric_shard_keys() {
    let upsert = Parser::parse("UPSERT INTO docs VALUES :rows SHARD 101 WAIT true;").unwrap();
    let Stmt::Upsert(u) = upsert else {
        panic!("expected Upsert");
    };
    assert_eq!(u.shard_key, Some(crate::ast::ShardKey::Number(101)));

    let create = Parser::parse("CREATE SHARD KEY 101 ON COLLECTION docs;").unwrap();
    let Stmt::CreateShardKey(c) = create else {
        panic!("expected CreateShardKey");
    };
    assert_eq!(c.shard_key, crate::ast::ShardKey::Number(101));
}

#[test]
fn repro_numeric_shard_key_stays_typed_on_drop() {
    // DROP SHARD KEY must address numeric partitions: currently a parse error.
    let stmt = Parser::parse("DROP SHARD KEY 101 ON COLLECTION docs;");
    let Ok(Stmt::DropShardKey(d)) = stmt else {
        panic!("expected DROP SHARD KEY 101 to parse, got {stmt:?}");
    };
    assert_eq!(d.shard_key, crate::ast::ShardKey::Number(101));
}

#[test]
fn repro_shard_key_accepts_placeholders() {
    // Grammar 1.7 promises params in clauses; SDK examples bind SHARD :tenant.
    // Currently a parse error on every statement.
    let stmt = Parser::parse("QUERY TEXT 'x' FROM docs SHARD :tenant LIMIT 1;");
    let Ok(Stmt::Query(_)) = stmt else {
        panic!("expected SHARD :tenant to parse, got {stmt:?}");
    };
}

#[test]
fn shard_keys_list_accepts_mixed_string_and_integer_keys() {
    use crate::ast::ShardKey;
    let stmt = Parser::parse(
        "CREATE COLLECTION docs (dense VECTOR (4, Cosine)) WITH PARAMS (shard_keys = ['a', 5]);",
    )
    .unwrap();
    let Stmt::CreateCollection(cc) = &stmt else {
        panic!("expected CreateCollection");
    };
    let keys = cc
        .config
        .as_ref()
        .and_then(|c| c.params.as_ref())
        .and_then(|p| p.shard_keys.clone())
        .expect("shard_keys");
    assert_eq!(
        keys,
        vec![ShardKey::Keyword("a".into()), ShardKey::Number(5)]
    );
}

#[test]
fn numeric_shard_key_stays_typed_on_mutations() {
    // The 1.7 silent-mistargeting fix: SHARD 101 must not become "101".
    for (qql, expect) in [
        (
            "DELETE FROM docs WHERE id = 1 SHARD 101;",
            crate::ast::ShardKey::Number(101),
        ),
        (
            "UPDATE docs SET PAYLOAD = {\"a\": 1} WHERE id = 1 SHARD 7;",
            crate::ast::ShardKey::Number(7),
        ),
        (
            "CLEAR PAYLOAD FROM docs WHERE id = 1 SHARD 't';",
            crate::ast::ShardKey::Keyword("t".into()),
        ),
    ] {
        let stmt = Parser::parse(qql).unwrap();
        assert_eq!(stmt.shard_key().cloned(), Some(expect), "{qql}");
    }
}

#[test]
fn shard_key_placeholder_binds_and_validates() {
    use crate::ast::Value;
    use crate::params::{bind_stmt, collect_statement_params, validate_no_unbound_params};
    use alloc::collections::BTreeMap;

    let mut stmt = Parser::parse("QUERY TEXT 'x' FROM docs SHARD :tenant LIMIT 1;").unwrap();
    // Collected like any other placeholder so prepared statements require it.
    let (named, _) = collect_statement_params(&stmt);
    assert!(named.contains("tenant"));
    // Unbound fails closed with the binder's own code.
    let err = validate_no_unbound_params(&stmt).unwrap_err();
    assert_eq!(err.code, "QQL-BIND-MISSING-PARAM");
    // Bound values keep their form: strings route as keywords, ints numeric.
    let mut map = BTreeMap::new();
    map.insert("tenant".to_string(), Value::Str("acme".into()));
    bind_stmt(&mut stmt, |k| map.get(k).cloned(), &[]).unwrap();
    assert_eq!(
        stmt.shard_key().cloned(),
        Some(crate::ast::ShardKey::Keyword("acme".into()))
    );
    let mut stmt = Parser::parse("DELETE FROM docs WHERE id = 1 SHARD :n;").unwrap();
    let mut map = BTreeMap::new();
    map.insert("n".to_string(), Value::Int(101));
    bind_stmt(&mut stmt, |k| map.get(k).cloned(), &[]).unwrap();
    assert_eq!(
        stmt.shard_key().cloned(),
        Some(crate::ast::ShardKey::Number(101))
    );
    // Wrong-typed values fail with the bind type code, not a panic.
    let mut stmt = Parser::parse("DELETE FROM docs WHERE id = 1 SHARD :n;").unwrap();
    let mut map = BTreeMap::new();
    map.insert("n".to_string(), Value::Bool(true));
    let err = bind_stmt(&mut stmt, |k| map.get(k).cloned(), &[]).unwrap_err();
    assert_eq!(err.code, "QQL-BIND-TYPE-MISMATCH");
}

#[test]
fn cross_rerank_parses() {
    let stmt = Parser::parse(
        "WITH c AS (QUERY TEXT 'q' FROM docs USING dense LIMIT 50) \
         QUERY CROSS RERANK TEXT 'q' MODEL 'bge-reranker-base' ON FIELD body \
         FROM docs PREFETCH (c) LIMIT 10;",
    )
    .unwrap();
    match stmt {
        Stmt::Query(q) => match &q.expression {
            QueryExpr::CrossRerank {
                query,
                model,
                field,
                prefetch,
                ..
            } => {
                assert_eq!(query, "q");
                assert_eq!(model, "bge-reranker-base");
                assert_eq!(field.as_deref(), Some("body"));
                assert_eq!(prefetch.len(), 1);
            }
            other => panic!("expected CrossRerank, got {other:?}"),
        },
        other => panic!("expected query, got {other:?}"),
    }
}

#[test]
fn image_query_input_parses() {
    let stmt = Parser::parse(
        "QUERY IMAGE '/data/photo.jpg' MODEL 'clip-vision' FROM products USING image AS DENSE LIMIT 5;",
    )
    .unwrap();
    match stmt {
        Stmt::Query(q) => match &q.expression {
            QueryExpr::Nearest {
                input: QueryInput::Image { source, model, .. },
                using: Some(u),
                ..
            } => {
                assert_eq!(source, "/data/photo.jpg");
                assert_eq!(model.as_deref(), Some("clip-vision"));
                assert_eq!(u.name, "image");
            }
            other => panic!("expected IMAGE nearest, got {other:?}"),
        },
        other => panic!("expected query, got {other:?}"),
    }
}

#[test]
fn upsert_using_image_parses() {
    let stmt = Parser::parse(
        "UPSERT INTO products VALUES {id: 1, image: '/a.jpg'} \
         USING IMAGE MODEL 'clip-vision' ON FIELD image INTO image;",
    )
    .unwrap();
    match stmt {
        Stmt::Upsert(u) => match &u.embedding {
            Some(EmbeddingSpec::Image {
                model,
                vector,
                field,
            }) => {
                assert_eq!(model.as_deref(), Some("clip-vision"));
                assert_eq!(vector.as_deref(), Some("image"));
                assert_eq!(field.as_deref(), Some("image"));
            }
            other => panic!("expected IMAGE embedding spec, got {other:?}"),
        },
        other => panic!("expected upsert, got {other:?}"),
    }
}

#[test]
fn named_vector_called_object_is_not_inference_input() {
    // A dict value is the inference payload; a list value is a dense vector
    // named `object` (core-audit #14).
    let stmt = Parser::parse("UPSERT INTO docs VALUES {id: 1, vector: {object: [0.1, 0.2]}};")
        .expect("named vector 'object' must parse");
    let Stmt::Upsert(upsert) = stmt else {
        panic!("expected upsert")
    };
    let crate::ast::PointEntry::Inline(point) = &upsert.points[0] else {
        panic!("expected inline point")
    };
    let Some(crate::ast::PointVectors::Named(list)) = &point.vectors else {
        panic!("expected named vectors, got {:?}", point.vectors)
    };
    assert_eq!(list[0].0, "object");
    assert!(matches!(
        list[0].1,
        crate::ast::VectorValue::Dense(ref values) if values == &[0.1, 0.2]
    ));

    let stmt =
        Parser::parse("UPSERT INTO docs VALUES {id: 1, vector: {object: {a: 1}, model: 'm'}};")
            .expect("inference object must parse");
    let Stmt::Upsert(upsert) = stmt else {
        panic!("expected upsert")
    };
    let crate::ast::PointEntry::Inline(point) = &upsert.points[0] else {
        panic!("expected inline point")
    };
    assert!(
        matches!(
            &point.vectors,
            Some(crate::ast::PointVectors::Unnamed(
                crate::ast::VectorValue::Object { .. }
            ))
        ),
        "expected inference object, got {:?}",
        point.vectors
    );
}

#[test]
fn using_as_multi_marks_dense_multivector() {
    let s =
        Parser::parse("QUERY TEXT 'search' FROM docs USING colbert AS MULTI LIMIT 10;").unwrap();
    let Stmt::Query(q) = s else { panic!() };
    assert!(matches!(
        q.expression,
        QueryExpr::Nearest {
            using: Some(crate::ast::VectorTarget {
                ref name,
                kind: Some(crate::ast::VectorKind::Dense),
                multi: true,
            }),
            ..
        } if name == "colbert"
    ));
}

#[test]
fn query_clauses_full_order() {
    let s = Parser::parse(
        "QUERY TEXT 'x' FROM docs USING dense WHERE active = true PARAMS (hnsw_ef = 64, exact = false) SCORE THRESHOLD 0.2 GROUP BY category SIZE 3 LOOKUP FROM categories WITH PAYLOAD INCLUDE (title, url) WITH VECTOR (dense) LIMIT 10 OFFSET 2;",
    ).unwrap();
    assert!(matches!(s, Stmt::Query(_)));
}

#[test]
fn select_is_rejected() {
    assert!(Parser::parse("SELECT * FROM docs WHERE id = 42").is_err());
}

#[test]
fn removed_pre_v1_aliases_are_rejected() {
    for source in [
        "INSERT INTO docs VALUES {id: 1}",
        "BOOST ($score * 2)",
        "CREATE COLLECTION docs VECTORS (dense VECTOR (4, COSINE))",
        "CREATE COLLECTION docs (VECTOR (4, COSINE))",
        "CREATE COLLECTION docs (dense (4, COSINE))",
        "CREATE COLLECTION docs (dense VECTOR (4, COSINE) WITH VECTORS (on_disk = true))",
        "ALTER COLLECTION docs WITH QUANTIZE (type = 'scalar')",
        "CREATE SHARD 'tenant' ON COLLECTION docs",
        "QUERY TEXT 'x' FROM docs PARAMS (k = 30)",
    ] {
        assert!(Parser::parse(source).is_err(), "{source}");
    }
}

#[test]
fn numeric_literal_as_query_is_rejected() {
    assert!(Parser::parse("QUERY 42 FROM docs").is_err());
}

#[test]
fn trailing_semicolons_rejected() {
    assert!(Parser::parse_all("SHOW COLLECTIONS;; SHOW COLLECTION docs").is_err());
}

#[test]
fn parse_all_semicolons_required() {
    assert_eq!(
        Parser::parse_all("SHOW COLLECTIONS; SHOW COLLECTION docs;")
            .unwrap()
            .len(),
        2
    );
    assert!(Parser::parse_all("SHOW COLLECTIONS SHOW COLLECTION docs").is_err());
}

#[test]
fn parse_upsert_on_field_and_multi_spec() {
    let stmt = Parser::parse(
        "UPSERT INTO docs VALUES {id: 1, text: 'hello', title: 'world'} USING DENSE MODEL 'nomic' ON FIELD title INTO title_vec;",
    ).unwrap();
    match stmt {
        Stmt::Upsert(u) => match u.embedding.unwrap() {
            EmbeddingSpec::Dense {
                model,
                vector,
                field,
            } => {
                assert_eq!(model.as_deref(), Some("nomic"));
                assert_eq!(vector.as_deref(), Some("title_vec"));
                assert_eq!(field.as_deref(), Some("title"));
            }
            _ => panic!("expected Dense embedding spec"),
        },
        _ => panic!("expected Upsert statement"),
    }

    let multi_stmt = Parser::parse(
        "UPSERT INTO docs VALUES {id: 1, text: 'hello', title: 'world'} USING DENSE MODEL 'm1' ON FIELD text INTO dense, DENSE MODEL 'm2' ON FIELD title INTO title_vec;",
    ).unwrap();
    match multi_stmt {
        Stmt::Upsert(u) => match u.embedding.unwrap() {
            EmbeddingSpec::Multi(specs) => {
                assert_eq!(specs.len(), 2);
                match &specs[0] {
                    EmbeddingSpec::Dense {
                        model,
                        vector,
                        field,
                    } => {
                        assert_eq!(model.as_deref(), Some("m1"));
                        assert_eq!(vector.as_deref(), Some("dense"));
                        assert_eq!(field.as_deref(), Some("text"));
                    }
                    _ => panic!("expected Dense spec"),
                }
                match &specs[1] {
                    EmbeddingSpec::Dense {
                        model,
                        vector,
                        field,
                    } => {
                        assert_eq!(model.as_deref(), Some("m2"));
                        assert_eq!(vector.as_deref(), Some("title_vec"));
                        assert_eq!(field.as_deref(), Some("title"));
                    }
                    _ => panic!("expected Dense spec"),
                }
            }
            _ => panic!("expected Multi embedding spec"),
        },
        _ => panic!("expected Upsert statement"),
    }
}

#[test]
fn parse_upsert_with_dollar_and_pattern_strings() {
    let stmt = Parser::parse(
        r"UPSERT INTO qql_memory VALUES { id: 'abc', pattern_text: 'QUERY \$QUERY_TEXT FROM docs USING dense LIMIT \$LIMIT' };"
    ).unwrap();
    let Stmt::Upsert(u) = stmt else { panic!() };
    let (_, val) = &(u.points[0].as_inline().expect("inline point")).payload[0];
    match val {
        crate::ast::Value::Str(s) => {
            assert_eq!(s, "QUERY $QUERY_TEXT FROM docs USING dense LIMIT $LIMIT")
        }
        _ => panic!("expected string payload"),
    }

    let raw_stmt = Parser::parse(
        r"UPSERT INTO qql_memory VALUES { id: 'abc', pattern_text: r'QUERY $QUERY_TEXT FROM docs USING dense LIMIT $LIMIT' };"
    ).unwrap();
    let Stmt::Upsert(u_raw) = raw_stmt else {
        panic!()
    };
    let (_, val_raw) = &(u_raw.points[0].as_inline().expect("inline point")).payload[0];
    match val_raw {
        crate::ast::Value::Str(s) => {
            assert_eq!(s, "QUERY $QUERY_TEXT FROM docs USING dense LIMIT $LIMIT")
        }
        _ => panic!("expected string payload"),
    }

    let raw_backslash_stmt = Parser::parse(
        r"UPSERT INTO qql_memory VALUES { id: 'abc', pattern_text: r'path\to\$file' };",
    )
    .unwrap();
    let Stmt::Upsert(u_raw_bs) = raw_backslash_stmt else {
        panic!()
    };
    let (_, val_raw_bs) = &(u_raw_bs.points[0].as_inline().expect("inline point")).payload[0];
    match val_raw_bs {
        crate::ast::Value::Str(s) => {
            assert_eq!(s, r"path\to\$file");
        }
        _ => panic!("expected string payload"),
    }

    let triple_stmt = Parser::parse(
        "UPSERT INTO qql_memory VALUES { id: 'abc', pattern_text: '''QUERY '$QUERY_TEXT'\nFROM berlin_airbnb\nLIMIT $LIMIT;''' };"
    ).unwrap();
    let Stmt::Upsert(u_triple) = triple_stmt else {
        panic!()
    };
    let (_, val_triple) = &(u_triple.points[0].as_inline().expect("inline point")).payload[0];
    match val_triple {
        crate::ast::Value::Str(s) => {
            assert_eq!(s, "QUERY '$QUERY_TEXT'\nFROM berlin_airbnb\nLIMIT $LIMIT;")
        }
        _ => panic!("expected string payload"),
    }
}

#[test]
fn triple_quoted_strings_preserve_backslash_verbatim() {
    let stmt = Parser::parse(r"UPSERT INTO docs VALUES {id: 1, text: '''a\nb'''};").unwrap();
    let Stmt::Upsert(upsert) = stmt else {
        panic!("expected upsert")
    };
    let (_, value) = &(upsert.points[0].as_inline().expect("inline point")).payload[0];
    match value {
        crate::ast::Value::Str(s) => {
            // Backslash is content, not an escape: the value is `a\nb`
            // (backslash + n), never a real newline.
            assert_eq!(s, r"a\nb");
        }
        _ => panic!("expected string payload"),
    }
}

#[test]
fn triple_quoted_strings_preserve_doubled_quotes_verbatim() {
    let stmt = Parser::parse("UPSERT INTO docs VALUES {id: 1, text: '''it''s'''};").unwrap();
    let Stmt::Upsert(upsert) = stmt else {
        panic!("expected upsert")
    };
    let (_, value) = &(upsert.points[0].as_inline().expect("inline point")).payload[0];
    match value {
        crate::ast::Value::Str(s) => assert_eq!(s, "it''s"),
        _ => panic!("expected string payload"),
    }
}

#[test]
fn triple_quoted_double_delimited_strings_are_verbatim() {
    let stmt = Parser::parse("UPSERT INTO docs VALUES {id: 1, text: \"\"\"a\\nb\"\"\"};").unwrap();
    let Stmt::Upsert(upsert) = stmt else {
        panic!("expected upsert")
    };
    let (_, value) = &(upsert.points[0].as_inline().expect("inline point")).payload[0];
    match value {
        crate::ast::Value::Str(s) => assert_eq!(s, r"a\nb"),
        _ => panic!("expected string payload"),
    }
}

#[test]
fn four_quotes_decode_to_single_apostrophe() {
    let stmt = Parser::parse("UPSERT INTO docs VALUES {id: 1, text: ''''};").unwrap();
    let Stmt::Upsert(upsert) = stmt else {
        panic!("expected upsert")
    };
    let (_, value) = &(upsert.points[0].as_inline().expect("inline point")).payload[0];
    match value {
        crate::ast::Value::Str(s) => assert_eq!(s, "'"),
        _ => panic!("expected string payload"),
    }
}

#[test]
fn empty_triple_quoted_string_decodes_to_empty() {
    let stmt = Parser::parse("UPSERT INTO docs VALUES {id: 1, text: ''''''};").unwrap();
    let Stmt::Upsert(upsert) = stmt else {
        panic!("expected upsert")
    };
    let (_, value) = &(upsert.points[0].as_inline().expect("inline point")).payload[0];
    match value {
        crate::ast::Value::Str(s) => assert_eq!(s, ""),
        _ => panic!("expected string payload"),
    }
}

/// F-3: `Stmt` serialization must round-trip through its `Deserialize`. The
/// canonical serialized form of the unit variant is the empty-object tag
/// `{"ShowCollections": {}}` (kept for consumers that emit that shape); the
/// manual deserializer also accepts the derived string form `"ShowCollections"`,
/// so both directions of the contract work.
#[cfg(feature = "json")]
#[test]
fn stmt_serde_round_trips_through_json() {
    use crate::ast::Stmt;
    // One representative statement per `Stmt` variant.
    let sources = [
        "QUERY TEXT 'hello' FROM docs LIMIT 10;",
        "SCROLL FROM docs LIMIT 10;",
        "UPSERT INTO docs VALUES {id: 1, title: 'x'};",
        "CREATE COLLECTION docs (dense VECTOR (4, COSINE));",
        "CREATE INDEX ON COLLECTION docs FOR title TYPE text;",
        "DROP INDEX ON COLLECTION docs FOR title;",
        "CREATE SHARD KEY 'a' ON COLLECTION docs WITH (shards_number = 2);",
        "DROP SHARD KEY 'a' ON COLLECTION docs;",
        "ALTER COLLECTION docs WITH VECTOR (on_disk = true);",
        "DROP COLLECTION docs;",
        "SHOW COLLECTIONS;",
        "SHOW COLLECTION docs;",
        "SHOW SHARD KEYS ON COLLECTION docs;",
        "DELETE FROM docs WHERE id = 1;",
        "CLEAR PAYLOAD FROM docs WHERE id = 1;",
        "DELETE PAYLOAD title FROM docs WHERE id = 1;",
        "DELETE VECTOR dense FROM docs WHERE id = 1;",
        "UPDATE docs SET VECTOR dense = [0.1, 0.2] WHERE id = 1;",
        "UPDATE docs SET VECTOR VALUES {id: 1, vector: [0.1]}, {id: 2, vector: {dense: [0.2]}};",
        "UPDATE docs SET PAYLOAD = {a: 1} WHERE id = 1;",
        "COUNT FROM docs WHERE active = true WITH (exact = true);",
    ];
    for source in sources {
        let mut stmt =
            Parser::parse(source).unwrap_or_else(|e| panic!("{source} should parse: {e}"));
        // Spans are `serde(skip)` by design (snapshots stay span-free), so
        // normalize them before comparing — the round trip pins the
        // serialized shape, not source locations.
        if let Stmt::Query(q) = &mut stmt {
            q.collection_span = None;
            if let Some(group) = q.group.as_mut() {
                group.field_span = None;
            }
        }
        let json = serde_json::to_string(&stmt)
            .unwrap_or_else(|e| panic!("{source} should serialize: {e}"));
        let back: Stmt = serde_json::from_str(&json)
            .unwrap_or_else(|e| panic!("{source} should deserialize from {json}: {e}"));
        assert_eq!(stmt, back, "round-trip mismatch for: {source}");
    }

    // The canonical serialized form is the empty-object tag (matches the
    // conformance snapshot and the JS/Python bindings' output).
    assert_eq!(
        serde_json::to_string(&Stmt::ShowCollections).unwrap(),
        "{\"ShowCollections\":{}}"
    );
    // Both the canonical tag and the derived string form deserialize.
    assert_eq!(
        serde_json::from_str::<Stmt>(r#"{"ShowCollections":{}}"#).unwrap(),
        Stmt::ShowCollections
    );
    assert_eq!(
        serde_json::from_str::<Stmt>("\"ShowCollections\"").unwrap(),
        Stmt::ShowCollections
    );
}

#[test]
fn implicit_array_vector_literal_parses() {
    // The `VECTOR` keyword shifts token offsets, so the stored `FROM` spans
    // differ by construction; normalize them — the test pins that both
    // spellings lower to the same statement.
    let mut stmt1 = Parser::parse("QUERY [0.1, 0.2, 0.3] FROM docs;").unwrap();
    let mut stmt2 = Parser::parse("QUERY VECTOR [0.1, 0.2, 0.3] FROM docs;").unwrap();
    for stmt in [&mut stmt1, &mut stmt2] {
        if let Stmt::Query(q) = stmt {
            q.collection_span = None;
        }
    }
    assert_eq!(stmt1, stmt2);

    let mut stmt3 = Parser::parse("QUERY [[0.1, 0.2], [0.3, 0.4]] FROM docs;").unwrap();
    let mut stmt4 = Parser::parse("QUERY VECTOR [[0.1, 0.2], [0.3, 0.4]] FROM docs;").unwrap();
    for stmt in [&mut stmt3, &mut stmt4] {
        if let Stmt::Query(q) = stmt {
            q.collection_span = None;
        }
    }
    assert_eq!(stmt3, stmt4);
}

#[test]
fn named_limit_params_are_colon_prefixed() {
    let Stmt::Query(q) = Parser::parse("QUERY [0.1] FROM docs LIMIT :lim OFFSET :off;").unwrap()
    else {
        panic!("query");
    };
    assert_eq!(q.page.limit_param.as_deref(), Some(":lim"));
    assert_eq!(q.page.offset_param.as_deref(), Some(":off"));

    let Stmt::Scroll(s) = Parser::parse("SCROLL FROM docs LIMIT :lim;").unwrap() else {
        panic!("scroll");
    };
    assert_eq!(s.limit_param.as_deref(), Some(":lim"));

    let Stmt::Facet(f) = Parser::parse("FACET category FROM docs LIMIT :lim;").unwrap() else {
        panic!("facet");
    };
    assert_eq!(f.limit_param.as_deref(), Some(":lim"));

    let Stmt::Query(q) = Parser::parse("QUERY TEXT :q FROM docs;").unwrap() else {
        panic!("text");
    };
    let QueryExpr::Nearest {
        input: QueryInput::Text { text_param, .. },
        ..
    } = q.expression
    else {
        panic!("nearest");
    };
    assert_eq!(text_param.as_deref(), Some(":q"));
}

#[test]
fn float_and_integer_keywords_are_string_values() {
    let Stmt::Query(q) = Parser::parse("QUERY TEXT 'x' FROM docs WHERE kind = FLOAT;").unwrap()
    else {
        panic!("query");
    };
    match q.filter.as_deref() {
        Some(FilterExpr::Compare {
            value: Value::Str(s),
            ..
        }) if s.eq_ignore_ascii_case("float") => {}
        other => panic!("expected string FLOAT, got {other:?}"),
    }
}

#[test]
fn quoted_identifier_decodes_escapes() {
    let stmt = Parser::parse("QUERY TEXT 'x' FROM \"docs\\nset\";").unwrap();
    let Stmt::Query(q) = stmt else { panic!() };
    assert_eq!(q.collection, QueryCollection::Explicit("docs\nset".into()));
}

#[test]
fn payload_mutation_filter_params_are_collected_for_prepared() {
    // Clear/DeletePayload/DeleteVector selectors never fed collection, so
    // prepared execution rejected their filter params as unused. Shard keys
    // ride the same arms.
    use crate::params::collect_statement_params;
    for (qql, expect) in [
        (
            "CLEAR PAYLOAD FROM docs WHERE x = :v SHARD :t;",
            vec!["t", "v"],
        ),
        ("DELETE PAYLOAD k FROM docs WHERE x = :v;", vec!["v"]),
        ("DELETE VECTOR d FROM docs WHERE id = :i;", vec!["i"]),
    ] {
        let stmt = Parser::parse(qql).unwrap();
        let (named, _) = collect_statement_params(&stmt);
        for key in expect {
            assert!(named.contains(key), "{qql} missing :{key}");
        }
    }
}

#[test]
fn batch_block_parses_and_roundtrips_fmt() {
    for source in [
        "BATCH { QUERY [0.1] FROM docs LIMIT 1; QUERY [0.2] FROM docs LIMIT 3; }",
        "BATCH { UPSERT INTO docs VALUES {id: 1, vector: [0.1]}; DELETE FROM docs WHERE id = 2; } WAIT false",
        "BATCH { QUERY [0.1] FROM docs LIMIT 1; } PARAMS (timeout = 30, consistency = majority)",
    ] {
        let stmt = Parser::parse(source).unwrap_or_else(|e| panic!("parse {source}: {e}"));
        let formatted = crate::fmt::format_stmt(&stmt);
        let reparsed =
            Parser::parse(&formatted).unwrap_or_else(|e| panic!("reparse {formatted}: {e}"));
        assert_eq!(
            crate::fmt::format_stmt(&reparsed),
            formatted,
            "not canonical: {source}"
        );
    }
}

#[test]
fn batch_block_rejects_bad_members() {
    for (source, code) in [
        ("BATCH { }", "QQL-VALIDATION-BATCH-EMPTY"),
        (
            "BATCH { BATCH { QUERY [0.1] FROM docs LIMIT 1; }; }",
            "QQL-VALIDATION-BATCH-MEMBER",
        ),
        ("BATCH { SHOW COLLECTIONS; }", "QQL-VALIDATION-BATCH-MEMBER"),
        (
            "BATCH { CREATE COLLECTION docs; }",
            "QQL-VALIDATION-BATCH-MEMBER",
        ),
        ("BATCH { COUNT FROM docs; }", "QQL-VALIDATION-BATCH-MEMBER"),
        (
            "BATCH { SCROLL FROM docs LIMIT 1; }",
            "QQL-VALIDATION-BATCH-MEMBER",
        ),
    ] {
        let err = Parser::parse(source).expect_err("must fail");
        assert_eq!(err.code, code, "{source}");
    }
}

#[test]
fn batch_block_binds_and_injects_into_members() {
    use crate::ast::ComparisonOp;
    use crate::ast::Value;
    use crate::params::collect_statement_params;
    let mut stmt = Parser::parse(
        "BATCH { QUERY [0.1] FROM docs WHERE tenant = :t LIMIT 1; DELETE FROM docs WHERE id = :i; }",
    )
    .unwrap();
    let (named, _) = collect_statement_params(&stmt);
    assert!(named.contains("t") && named.contains("i"));
    crate::ast::inject_filter(
        &mut stmt,
        "tenant",
        ComparisonOp::Eq,
        Value::Str("acme".to_string()),
    )
    .unwrap();
    let formatted = crate::fmt::format_stmt(&stmt);
    assert_eq!(
        formatted.matches("tenant = 'acme'").count(),
        2,
        "{formatted}"
    );
}

/// Count `QueryStmt` nodes (definitions plus inline `PREFETCH` sub-queries).
fn count_query_stmts(query: &crate::ast::QueryStmt) -> usize {
    use crate::ast::{PrefetchSource, QueryExpr};
    let mut count = 1;
    for cte in &query.ctes {
        count += count_query_stmts(&cte.query);
    }
    let prefetches = match &query.expression {
        QueryExpr::Nearest { prefetch, .. }
        | QueryExpr::Recommend { prefetch, .. }
        | QueryExpr::Context { prefetch, .. }
        | QueryExpr::Discover { prefetch, .. }
        | QueryExpr::Fusion { prefetch, .. }
        | QueryExpr::Formula { prefetch, .. }
        | QueryExpr::RelevanceFeedback { prefetch, .. }
        | QueryExpr::Rerank { prefetch, .. }
        | QueryExpr::CrossRerank { prefetch, .. } => prefetch.as_slice(),
        _ => &[],
    };
    for prefetch in prefetches {
        if let PrefetchSource::Query(sub) = &prefetch.source {
            count += count_query_stmts(sub);
        }
    }
    count
}

#[test]
fn cte_chain_stays_linear_in_ast_size() {
    // Each CTE body references the previous one. Before the scope refactor
    // every body stored a deep clone of all prior CTEs (~2^n nodes); the
    // definitions now live once on the root statement, so a 25-CTE chain is
    // 25 bodies + the root — linear in the number of CTEs.
    const CTES: usize = 25;
    let mut source = String::from("WITH ");
    for i in 0..CTES {
        if i > 0 {
            source.push_str(", ");
        }
        if i == 0 {
            source.push_str("a0 AS (QUERY TEXT 't0' FROM docs USING d AS DENSE LIMIT 5)");
        } else {
            source.push_str(&format!(
                "a{i} AS (QUERY TEXT 't{i}' FROM docs USING d AS DENSE PREFETCH (a{prev}) LIMIT 5)",
                prev = i - 1
            ));
        }
    }
    source.push_str(" QUERY TEXT 'root' FROM docs USING d AS DENSE PREFETCH (a24) LIMIT 5;");

    let stmt = Parser::parse(&source).expect("25 chained CTEs must parse");
    let Stmt::Query(query) = &stmt else {
        panic!("expected Query");
    };
    assert_eq!(query.ctes.len(), CTES);
    assert_eq!(
        count_query_stmts(query),
        CTES + 1,
        "AST must stay linear in the number of CTEs"
    );
}

#[test]
fn inline_prefetch_subquery_sees_enclosing_ctes_at_parse() {
    // Visibility is now a scope rather than a copy: an inline prefetch
    // sub-query may reference an enclosing CTE, exactly like a CTE body may.
    let stmt = Parser::parse(
        "WITH a AS (QUERY TEXT 'x' FROM docs USING dense LIMIT 5) \
         QUERY FUSION RRF FROM docs \
         PREFETCH (QUERY TEXT 'y' FROM docs USING dense PREFETCH (a) LIMIT 10) \
         LIMIT 5;",
    )
    .expect("inline sub-query must see the outer CTE scope");
    let Stmt::Query(query) = &stmt else {
        panic!("expected Query");
    };
    // The CTE body stores no copy of the outer definitions.
    assert!(query.ctes[0].query.ctes.is_empty());
}

#[test]
fn forward_cte_reference_is_rejected_at_parse() {
    let err = Parser::parse(
        "WITH a AS (QUERY TEXT 'x' FROM docs USING dense PREFETCH (b)), \
         b AS (QUERY TEXT 'y' FROM docs USING dense LIMIT 5) \
         QUERY FUSION RRF FROM docs PREFETCH (a) LIMIT 5;",
    )
    .unwrap_err();
    assert_eq!(err.code, "QQL-VALIDATION-PREFETCH-CTE");
}

#[test]
fn formula_missing_operand_hints_shell_score_interpolation() {
    let err = Parser::parse("QUERY FORMULA 0.5 * + 0.1 * rating FROM stays;").unwrap_err();
    assert!(
        err.message
            .contains("hint: Did your shell interpolate '$score'?"),
        "expected shell interpolation hint, got: {}",
        err.message
    );
}

#[test]
fn upsert_point_with_payload_suffix_parses_and_formats() {
    let source = "UPSERT INTO docs VALUES { id: 1, vector: [0.1, 0.2] } WITH PAYLOAD { id: 'legacy', vector: 'custom', title: 'hello' };";
    let stmt = Parser::parse(source).unwrap();
    let Stmt::Upsert(upsert) = &stmt else {
        panic!("expected Upsert");
    };
    let PointEntry::Inline(point) = &upsert.points[0] else {
        panic!("expected Inline point");
    };
    assert_eq!(point.id, PointId::Number(1));
    assert!(point.vectors.is_some());
    assert_eq!(point.payload.len(), 3);
    assert_eq!(point.payload[0].0, "id");
    assert_eq!(point.payload[1].0, "vector");
    assert_eq!(point.payload[2].0, "title");

    // Formatter idempotence test
    let formatted = crate::fmt::format_stmt(&stmt);
    assert!(formatted.contains("WITH PAYLOAD"));
    let reparsed = Parser::parse(&formatted).unwrap();
    assert_eq!(crate::fmt::format_stmt(&reparsed), formatted);
}

#[test]
fn upsert_point_flat_payload_remains_backward_compatible() {
    let source = "UPSERT INTO docs VALUES { id: 1, payload: { a: 1 } };";
    let stmt = Parser::parse(source).unwrap();
    let Stmt::Upsert(upsert) = &stmt else {
        panic!("expected Upsert");
    };
    let PointEntry::Inline(point) = &upsert.points[0] else {
        panic!("expected Inline point");
    };
    assert_eq!(point.id, PointId::Number(1));
    assert_eq!(point.payload.len(), 1);
    assert_eq!(point.payload[0].0, "payload");

    // Formats flat without WITH PAYLOAD
    let formatted = crate::fmt::format_stmt(&stmt);
    assert!(!formatted.contains("WITH PAYLOAD"));
    let reparsed = Parser::parse(&formatted).unwrap();
    assert_eq!(crate::fmt::format_stmt(&reparsed), formatted);
}

#[test]
fn upsert_point_duplicate_key_between_envelope_and_suffix_is_rejected() {
    let source =
        "UPSERT INTO docs VALUES { id: 1, title: 'hello' } WITH PAYLOAD { TITLE: 'world' };";
    let err = Parser::parse(source).unwrap_err();
    assert_eq!(err.code, "QQL-PARSE-DUPLICATE-KEY");
}
