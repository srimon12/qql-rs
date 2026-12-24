//! Legacy wrapped routes (input-only): older Qdrant SDKs and `qql record`
//! captures hit `/points/search`, `/points/recommend`, `/points/discover`
//! (plus `/batch` / `/groups`) and `PUT /points/payload`. Each must lower
//! to exactly what the equivalent Query-API request lowers to, and the emitted
//! QQL must plan to a canonical (non-legacy) route.

mod common;

use common::{convert, convert_err, wrapped, wrapped_query};
use qql_convert::{ConvertError, convert as convert_json};
use qql_core::parser::Parser;
use qql_plan::{plan, to_rest_route};

/// Legacy route + body must convert identically to the Query-API route + body.
fn assert_same(legacy: (&str, serde_json::Value), modern: (&str, serde_json::Value)) {
    let got = convert(&wrapped("POST", legacy.0, legacy.1));
    let want = convert(&wrapped("POST", modern.0, modern.1));
    assert_eq!(got, want, "{} must lower like {}", legacy.0, modern.0);
}

/// The emitted statement must plan to `path` (never a legacy route).
fn assert_plans_to(stmt: &str, method: &str, path: &str) {
    let parsed = Parser::parse(&format!("{stmt};")).expect("reparse");
    let route = to_rest_route(&plan(&parsed).expect("plan")).expect("route");
    assert_eq!(route.method.as_str(), method, "{stmt}");
    assert_eq!(route.path, path, "{stmt}");
}

#[test]
fn search_lowers_to_nearest_query() {
    assert_same(
        (
            "/collections/docs/points/search",
            serde_json::json!({"vector": [0.1, 0.2], "limit": 3, "with_payload": true,
                "filter": {"must": [{"key": "city", "match": {"value": "x"}}]},
                "score_threshold": 0.5, "offset": 1}),
        ),
        (
            "/collections/docs/points/query",
            serde_json::json!({"query": {"nearest": [0.1, 0.2]}, "limit": 3, "with_payload": true,
                "filter": {"must": [{"key": "city", "match": {"value": "x"}}]},
                "score_threshold": 0.5, "offset": 1}),
        ),
    );
    let stmts = convert(&wrapped(
        "POST",
        "/collections/docs/points/search",
        serde_json::json!({"vector": [0.1], "limit": 2}),
    ));
    assert_eq!(stmts, ["QUERY [0.1] FROM docs LIMIT 2"]);
    assert_plans_to(&stmts[0], "POST", "/collections/docs/points/query");
}

#[test]
fn search_named_vector_becomes_using() {
    assert_same(
        (
            "/collections/docs/points/search",
            serde_json::json!({"vector": {"name": "dense", "vector": [0.1]}, "limit": 1}),
        ),
        (
            "/collections/docs/points/query",
            serde_json::json!({"query": {"nearest": [0.1]}, "using": "dense", "limit": 1}),
        ),
    );
}

#[test]
fn search_groups_lowers_to_query_groups() {
    let legacy =
        serde_json::json!({"vector": [0.1], "group_by": "city", "group_size": 2, "limit": 4});
    let stmts = convert(&wrapped(
        "POST",
        "/collections/docs/points/search/groups",
        legacy,
    ));
    assert_eq!(
        stmts,
        convert(&wrapped(
            "POST",
            "/collections/docs/points/query/groups",
            serde_json::json!({"query": {"nearest": [0.1]}, "group_by": "city", "group_size": 2, "limit": 4}),
        ))
    );
    assert_plans_to(&stmts[0], "POST", "/collections/docs/points/query/groups");
}

#[test]
fn search_batch_lowers_to_query_batch() {
    let stmts = convert(&wrapped(
        "POST",
        "/collections/docs/points/search/batch",
        serde_json::json!({"searches": [
            {"vector": [0.1], "limit": 1},
            {"vector": {"name": "dense", "vector": [0.2]}, "limit": 3},
        ]}),
    ));
    assert_eq!(
        stmts,
        convert(&wrapped(
            "POST",
            "/collections/docs/points/query/batch",
            serde_json::json!({"searches": [
                {"query": {"nearest": [0.1]}, "limit": 1},
                {"query": {"nearest": [0.2]}, "using": "dense", "limit": 3},
            ]}),
        ))
    );
    assert_plans_to(&stmts[0], "POST", "/collections/docs/points/query/batch");
}

#[test]
fn search_batch_keeps_shared_read_params() {
    let legacy = wrapped_query(
        "POST",
        "/collections/docs/points/search/batch",
        serde_json::json!({"timeout": "30"}),
        serde_json::json!({"searches": [{"vector": [0.1], "limit": 1}]}),
    );
    assert_eq!(
        convert_json(&legacy, None).expect("legacy batch"),
        ["BATCH {\n  QUERY [0.1] FROM docs LIMIT 1;\n} PARAMS (timeout = 30)"]
    );
}

#[test]
fn recommend_routes_lower_to_recommend_query() {
    assert_same(
        (
            "/collections/docs/points/recommend",
            serde_json::json!({"positive": [1, 2], "negative": [3], "strategy": "best_score",
                "using": "dense", "limit": 5}),
        ),
        (
            "/collections/docs/points/query",
            serde_json::json!({"query": {"recommend": {"positive": [1, 2], "negative": [3],
                "strategy": "best_score"}}, "using": "dense", "limit": 5}),
        ),
    );
    assert_same(
        (
            "/collections/docs/points/recommend/groups",
            serde_json::json!({"positive": [1], "group_by": "city", "limit": 2}),
        ),
        (
            "/collections/docs/points/query/groups",
            serde_json::json!({"query": {"recommend": {"positive": [1]}}, "group_by": "city", "limit": 2}),
        ),
    );
    assert_same(
        (
            "/collections/docs/points/recommend/batch",
            serde_json::json!({"searches": [{"positive": [1], "limit": 1}, {"negative": [2], "positive": [3]}]}),
        ),
        (
            "/collections/docs/points/query/batch",
            serde_json::json!({"searches": [
                {"query": {"recommend": {"positive": [1]}}, "limit": 1},
                {"query": {"recommend": {"positive": [3], "negative": [2]}}},
            ]}),
        ),
    );
}

#[test]
fn discover_routes_lower_to_discover_query() {
    let context = serde_json::json!([{"positive": 1, "negative": 2}]);
    assert_same(
        (
            "/collections/docs/points/discover",
            serde_json::json!({"target": 7, "context": context, "limit": 3}),
        ),
        (
            "/collections/docs/points/query",
            serde_json::json!({"query": {"discover": {"target": 7, "context": context}}, "limit": 3}),
        ),
    );
    assert_same(
        (
            "/collections/docs/points/discover/batch",
            serde_json::json!({"searches": [{"target": 7, "context": context, "limit": 3}]}),
        ),
        (
            "/collections/docs/points/query/batch",
            serde_json::json!({"searches": [
                {"query": {"discover": {"target": 7, "context": context}}, "limit": 3},
            ]}),
        ),
    );
}

#[test]
fn legacy_routes_fail_closed_on_bad_bodies() {
    for (path, body) in [
        // Unknown field: legacy routes are unambiguous, so nothing is dropped.
        (
            "/collections/docs/points/search",
            serde_json::json!({"vector": [0.1], "bogus": 1}),
        ),
        // Group fields only on /groups.
        (
            "/collections/docs/points/search",
            serde_json::json!({"vector": [0.1], "group_by": "c"}),
        ),
        // Missing required members.
        (
            "/collections/docs/points/search",
            serde_json::json!({"limit": 1}),
        ),
        (
            "/collections/docs/points/recommend",
            serde_json::json!({"limit": 1}),
        ),
        (
            "/collections/docs/points/discover",
            serde_json::json!({"target": 1}),
        ),
        (
            "/collections/docs/points/search/batch",
            serde_json::json!({"searches": []}),
        ),
        (
            "/collections/docs/points/search/batch",
            serde_json::json!({"vector": [0.1]}),
        ),
        // Named vector with stray keys.
        (
            "/collections/docs/points/search",
            serde_json::json!({"vector": {"name": "d", "vector": [0.1], "x": 1}}),
        ),
    ] {
        let err = convert_err(&wrapped("POST", path, body.clone()));
        assert!(
            matches!(
                err,
                ConvertError::InvalidField { .. } | ConvertError::UndecodableBody { .. }
            ),
            "{path} {body}: {err:?}"
        );
    }
    // No body at all on a body-required legacy route.
    let bodyless = serde_json::json!({"method": "POST", "path": "/collections/docs/points/search"})
        .to_string();
    assert!(matches!(
        convert_json(&bodyless, None).unwrap_err(),
        ConvertError::UndecodableBody { .. }
    ));
}

#[test]
fn put_payload_lowers_to_overwrite_batch() {
    let stmts = convert(&wrapped(
        "PUT",
        "/collections/docs/points/payload",
        serde_json::json!({"payload": {"city": "x"}, "points": [1, 2]}),
    ));
    assert_eq!(
        stmts,
        convert(&wrapped(
            "POST",
            "/collections/docs/points/batch",
            serde_json::json!({"operations": [
                {"overwrite_payload": {"payload": {"city": "x"}, "points": [1, 2]}},
            ]}),
        ))
    );
    assert!(stmts[0].starts_with("BATCH {"), "{}", stmts[0]);
    assert!(stmts[0].contains("OVERWRITE"), "{}", stmts[0]);
    assert_plans_to(&stmts[0], "POST", "/collections/docs/points/batch");
}

#[test]
fn put_payload_keeps_wait_on_block_and_rejects_read_params() {
    let waited = wrapped_query(
        "PUT",
        "/collections/docs/points/payload",
        serde_json::json!({"wait": "true"}),
        serde_json::json!({"payload": {"a": 1}, "filter": {"must": [{"key": "k", "match": {"value": 1}}]}}),
    );
    let stmts = convert_json(&waited, None).expect("overwrite with wait");
    assert_eq!(
        stmts,
        convert_json(
            &wrapped_query(
                "POST",
                "/collections/docs/points/batch",
                serde_json::json!({"wait": "true"}),
                serde_json::json!({"operations": [{"overwrite_payload":
                    {"payload": {"a": 1}, "filter": {"must": [{"key": "k", "match": {"value": 1}}]}}}]}),
            ),
            None
        )
        .expect("batch with wait")
    );
    let read_param = wrapped_query(
        "PUT",
        "/collections/docs/points/payload",
        serde_json::json!({"consistency": "all"}),
        serde_json::json!({"payload": {"a": 1}, "points": [1]}),
    );
    assert!(convert_json(&read_param, None).is_err());
    assert!(
        convert_json(
            &wrapped(
                "PUT",
                "/collections/docs/points/payload",
                serde_json::json!({"points": [1]})
            ),
            None
        )
        .is_err()
    );
}
