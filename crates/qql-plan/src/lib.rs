//! Transport-neutral planning: AST → [`PlannedOperation`].
//!
//! Architecture:
//! - [`plan::plan`] is the sole statement → IR entry point.
//! - [`plan::to_rest_route`] is an **optional** REST projection (proxies / offline compile).
//! - Embeddings are owned by `qql-embed`, not this crate.

extern crate alloc;

/// Batch grouping, extraction, and validation for multi-statement execution.
pub mod batch;
mod bind;
/// DDL lowering: collection, index, and shard-key statements into plan requests.
pub mod ddl;
mod ddl_rest;
mod ddl_types;
/// Filter lowering into OpenAPI-shaped `Filter` condition structures.
pub mod filter;
mod filter_types;
mod formula_types;
/// Payload index request types (`CREATE INDEX`).
mod index_types;
/// Mutation lowering: upsert, delete, and payload/vector updates into wire bodies.
pub mod mutation;
mod mutation_types;
mod params;
pub mod plan;
mod point_id_validate;
mod prefetch;
/// Query lowering: `QUERY` statements into `/points/query` request bodies.
pub mod query;
mod query_types;
mod rerank;
/// Optional REST route projection and the offline `compile_statement` entry point.
pub mod routing;
pub mod semantic;
/// AST → plan and plan → wire conversions for [`semantic`] primitives.
mod semantic_conv;
/// Wire and plan-IR request types shared by the REST projection and gRPC conversion.
pub mod types;
mod validate;
pub(crate) mod value_serde;

pub use batch::BatchGrouper;
pub use formula_types::{FormulaDefault, PlanDecayKind, PlanFormula};
pub use plan::{
    BatchFamily, BatchKey, BatchOpts, PlannedOperation, RestProjectionError, batch_item_error,
    build_query_batch, build_update_batch, ensure_no_unbound_params, into_query_batch,
    into_update_batch, parse_and_plan, plan, plan_template, statement_batch_key, statement_wait,
    to_rest_route, try_route, verify_batch_cardinality,
};
pub use routing::{CompiledStatement, compile_statement};
pub use semantic::{
    PlanFacetValue, PlanGroupId, PlanPointId, PlanPointVectors, PlanQueryInput, PlanShardKey,
    PlanVectorStruct, PlanVectorValue,
};
pub use types::*;
pub use value_serde::value_error_text;

#[cfg(test)]
mod qdrant_1_20_3_surface_tests {
    use crate::plan::{PlannedOperation, plan};
    use crate::routing::compile_statement;
    use qql_core::parser::Parser;

    fn body(source: &str) -> serde_json::Value {
        let stmt = Parser::parse(source).expect("parse");
        let route = compile_statement(&stmt).expect("compile");
        route.route.expect("route").body.expect("body")
    }

    #[test]
    fn weighted_dbsf_lowers_to_dbsf_query() {
        let b = body(
            "QUERY FUSION DBSF FROM docs PREFETCH (QUERY [0.1] USING a LIMIT 5, QUERY [0.2] USING b LIMIT 5) PARAMS (weights = [0.75, 0.25]) LIMIT 10",
        );
        assert_eq!(
            b["query"],
            serde_json::json!({"dbsf": {"weights": [0.75, 0.25]}})
        );
    }

    #[test]
    fn rrf_weights_alias_and_unified_weights_lower_identically() {
        let a = body(
            "QUERY FUSION RRF FROM docs PREFETCH (QUERY [0.1] USING a LIMIT 5, QUERY [0.2] USING b LIMIT 5) PARAMS (rrf_weights = [2, 1]) LIMIT 10",
        );
        let b = body(
            "QUERY FUSION RRF FROM docs PREFETCH (QUERY [0.1] USING a LIMIT 5, QUERY [0.2] USING b LIMIT 5) PARAMS (weights = [2, 1]) LIMIT 10",
        );
        assert_eq!(a["query"], b["query"]);
        assert_eq!(a["query"]["rrf"]["weights"], serde_json::json!([2.0, 1.0]));
    }

    #[test]
    fn weights_length_must_match_prefetch_count() {
        let stmt = Parser::parse(
            "QUERY FUSION DBSF FROM docs PREFETCH (QUERY [0.1] USING a LIMIT 5, QUERY [0.2] USING b LIMIT 5) PARAMS (weights = [1]) LIMIT 10",
        )
        .unwrap();
        assert_eq!(plan(&stmt).unwrap_err().code, "QQL-PLAN-RRF-WEIGHTS");
    }

    #[test]
    fn substring_match_lowers() {
        let b = body("SCROLL FROM docs WHERE sku MATCH SUBSTRING 'XL-' LIMIT 3");
        assert_eq!(
            b["filter"]["must"][0],
            serde_json::json!({"key": "sku", "match": {"substring": "XL-"}})
        );
    }

    #[test]
    fn pipnn_id_tracker_strict_mode_turbo_lower_to_rest() {
        let b = body(
            "CREATE COLLECTION docs (dense VECTOR(4, COSINE) WITH VECTOR (datatype = 'turbo16')) WITH HNSW (indexing_algorithm = 'auto', indexing_effort = 'xhigh') WITH QUANTIZATION (type = 'turbo', bits = 8) WITH PARAMS (id_tracker_memory = 'cached') WITH STRICT_MODE (require_tenant_filter = true)",
        );
        assert_eq!(b["hnsw_config"]["indexing_algorithm"], "auto");
        assert_eq!(b["hnsw_config"]["indexing_effort"], "xhigh");
        assert_eq!(b["id_tracker"], serde_json::json!({"memory": "cached"}));
        assert_eq!(b["strict_mode_config"]["require_tenant_filter"], true);
        assert_eq!(b["quantization_config"]["turbo"]["bits"], "bits8");
        assert_eq!(b["vectors"]["dense"]["datatype"], "turbo16");
    }

    #[test]
    fn nested_index_option_lowers() {
        let stmt = Parser::parse(
            "CREATE INDEX ON COLLECTION docs FOR price TYPE float WITH (nested = 'offers')",
        )
        .unwrap();
        let PlannedOperation::CreateIndex { request, .. } = plan(&stmt).unwrap() else {
            panic!("expected CreateIndex");
        };
        assert_eq!(request.options.nested.as_deref(), Some("offers"));
    }

    #[test]
    fn batch_on_error_lowers_to_query_batch_body() {
        let b = body(
            "BATCH { QUERY [0.1] FROM docs LIMIT 1; QUERY [0.2] FROM docs LIMIT 2; } PARAMS (on_error = 'fail_query')",
        );
        assert_eq!(b["on_error"], "fail_query");
        assert_eq!(b["searches"].as_array().map(Vec::len), Some(2));
        let plain = body("BATCH { QUERY [0.1] FROM docs LIMIT 1; }");
        assert!(plain.get("on_error").is_none(), "unset on_error is omitted");
        let stmt = Parser::parse(
            "BATCH { QUERY [0.1] FROM docs LIMIT 1; } PARAMS (on_error = 'fail_batch')",
        )
        .unwrap();
        let PlannedOperation::Batch { on_error, .. } = plan(&stmt).unwrap() else {
            panic!("expected Batch");
        };
        assert_eq!(on_error, Some(qql_core::ast::BatchErrorMode::FailBatch));
    }

    #[test]
    fn on_error_fails_closed_outside_query_batch_headers() {
        for source in [
            "QUERY [0.1] FROM docs PARAMS (on_error = 'fail_query') LIMIT 5",
            "BATCH { DELETE FROM docs WHERE id = 2; } PARAMS (on_error = 'fail_query')",
            "BATCH { QUERY [0.1] FROM docs PARAMS (on_error = 'fail_query') LIMIT 1; }",
            "QUERY FUSION RRF FROM docs PREFETCH (QUERY [0.1] USING a PARAMS (on_error = 'fail_query') LIMIT 5, QUERY [0.2] USING b LIMIT 5) LIMIT 10",
        ] {
            let stmt = Parser::parse(source).unwrap();
            let code = plan(&stmt).unwrap_err().code;
            assert!(
                code == "QQL-VALIDATION-BATCH-ON-ERROR" || code == "QQL-PLAN-PREFETCH-PARAMS",
                "{source}: {code}"
            );
        }
    }
}
