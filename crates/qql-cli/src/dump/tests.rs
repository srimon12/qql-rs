use qql::backend::{
    CollectionInfo, CollectionParamsSpec, CollectionSchema, PayloadIndexSpec, VectorSpec,
};
use qql::executor::{BackendResponse, ExecData, Executor};
use qql_core::ast::ShardKey;
use qql_plan::semantic::{PlanPointId, PlanShardKey};
use serde_json::json;

use super::escape::*;
use super::point::*;
use super::*;
use crate::bulk::{
    DEFAULT_BULK_INDEXING_THRESHOLD, DEFAULT_INDEXING_THRESHOLD, indexing_threshold_statement,
    restore_optimizers_statement,
};
use crate::schema_ddl::{create_collection_ast, create_collection_sql, create_index_sqls};

fn info_with_vectors(vectors: Vec<VectorSpec>, sparse: Vec<String>) -> CollectionInfo {
    CollectionInfo {
        status: "green".into(),
        points_count: 0,
        indexed_vectors_count: None,
        segments_count: 1,
        schema: CollectionSchema {
            dense_vectors: vectors.iter().filter_map(|v| v.name.clone()).collect(),
            sparse_vectors: sparse
                .into_iter()
                .map(|name| qql::backend::SparseVectorSpec {
                    name,
                    index: None,
                    modifier: None,
                })
                .collect(),
            vectors,
            payload_indexes: Vec::new(),
            params: CollectionParamsSpec::default(),
            ..CollectionSchema::default()
        },
    }
}

#[test]
fn escape_string_matches_qql_core() {
    assert_eq!(escape_string(r#"a'b"#), r#"a\'b"#);
    assert_eq!(escape_string("a\\b"), "a\\\\b");
    assert_eq!(escape_string("a\nb"), "a\\nb");
    assert_eq!(escape_string("a\tb"), "a\\tb");
    // \0 is not supported by the parser — must not emit it.
    assert_eq!(escape_string("a\0b"), "ab");
    let lit = format!("'{}'", escape_string("line\nnext\tend"));
    // Round-trip through the real decoder via a string literal in UPSERT.
    let stmt = format!("UPSERT INTO docs VALUES {{id: 1, t: {}}};", lit);
    qql_core::parser::Parser::parse(&stmt).expect("escaped string should parse");
}

#[test]
fn format_ident_quotes_special_names() {
    assert_eq!(format_ident("docs"), "docs");
    assert_eq!(format_ident("my-docs"), "'my-docs'");
    assert_eq!(format_ident("weird name"), "'weird name'");
}

#[test]
fn point_to_upsert_keeps_vector_and_payload() {
    let point = json!({
        "id": 42,
        "payload": { "title": "hello", "year": 2024 },
        "vector": [0.1, 0.2, 0.3]
    });
    let rec = point_to_upsert_object(&point).unwrap();
    assert_eq!(rec["id"], 42);
    assert_eq!(rec["title"], "hello");
    assert_eq!(rec["year"], 2024);
    assert_eq!(rec["vector"], json!([0.1, 0.2, 0.3]));
}

#[test]
fn point_without_payload_still_exported() {
    let point = json!({
        "id": "uuid-1",
        "vector": { "dense": [1.0, 2.0] }
    });
    let rec = point_to_upsert_object(&point).unwrap();
    assert_eq!(rec["id"], "uuid-1");
    assert!(rec.get("vector").is_some());
}

#[test]
fn point_without_id_is_skipped() {
    let point = json!({ "payload": { "x": 1 } });
    assert!(point_to_upsert_object(&point).is_none());
}

#[test]
fn payload_keys_colliding_with_id_or_vector_are_preserved_under_payload_key() {
    // Payload `id`/`vector` keys collide with the envelope slots, so they are
    // preserved under the dedicated $payload object for migration / format_point_literal.
    for payload in [
        json!({ "id": "external-id" }),
        json!({ "ID": "external-id" }),
        json!({ "vector": [0.9] }),
        json!({ "Vector": { "dense": [0.9] } }),
    ] {
        let point = json!({
            "id": 42,
            "payload": payload,
            "vector": [0.1, 0.2],
        });
        let rec =
            point_to_upsert_object(&point).expect("colliding payload must not skip the point");
        assert_eq!(rec["id"], 42);
        assert_eq!(rec["vector"], json!([0.1, 0.2]));
        assert!(rec.get(qql_core::ast::PAYLOAD_BIND_KEY).is_some());

        // Literal formatting must produce valid WITH PAYLOAD syntax that parses
        let lit = format_point_literal(&rec);
        assert!(
            lit.contains("WITH PAYLOAD"),
            "expected WITH PAYLOAD in: {lit}"
        );
        let stmt = format!("UPSERT INTO docs VALUES {};", lit);
        qql_core::parser::Parser::parse(&stmt).expect("WITH PAYLOAD upsert should parse");
    }
    // Non-colliding case-insensitive names still export flat without $payload.
    let point = json!({
        "id": 42,
        "payload": { "id_field": 1, "vectors": 2 },
        "vector": [0.1],
    });
    let rec = point_to_upsert_object(&point).expect("no collision");
    assert_eq!(rec["id_field"], 1);
    assert_eq!(rec["vectors"], 2);
    assert_eq!(rec["vector"], json!([0.1]));
    assert!(rec.get(qql_core::ast::PAYLOAD_BIND_KEY).is_none());

    let lit = format_point_literal(&rec);
    assert!(!lit.contains("WITH PAYLOAD"));
    let stmt = format!("UPSERT INTO docs VALUES {};", lit);
    qql_core::parser::Parser::parse(&stmt).expect("flat upsert should parse");
}

#[test]
fn payload_literal_payload_key_is_preserved_under_meta_payload() {
    // 1. Payload with object-valued literal "$payload" key
    let point = json!({
        "id": 1,
        "payload": {
            "$payload": { "x": 1 },
            "title": "sample"
        },
        "vector": [0.1, 0.2]
    });
    let rec = point_to_upsert_object(&point).expect("must not skip");
    assert!(rec.get(qql_core::ast::PAYLOAD_BIND_KEY).is_some());
    let lit = format_point_literal(&rec);
    assert!(lit.contains("WITH PAYLOAD"));
    assert!(lit.contains("'$payload': {x: 1}"));
    assert!(lit.contains("title: 'sample'"));
    let stmt = format!("UPSERT INTO docs VALUES {};", lit);
    let parsed = qql_core::parser::Parser::parse(&stmt).expect("must parse");
    let qql_core::ast::Stmt::Upsert(u) = parsed else {
        panic!()
    };
    let qql_core::ast::PointEntry::Inline(p) = &u.points[0] else {
        panic!()
    };
    assert_eq!(p.payload.len(), 2);
    assert!(p.payload.iter().any(|(k, _)| k == "$payload"));
    assert!(p.payload.iter().any(|(k, _)| k == "title"));

    // 2. Payload with scalar-valued literal "$payload" key
    let point_scalar = json!({
        "id": 2,
        "payload": {
            "$payload": "scalar_data",
            "title": "another"
        }
    });
    let rec_scalar = point_to_upsert_object(&point_scalar).expect("must not skip");
    assert!(rec_scalar.get(qql_core::ast::PAYLOAD_BIND_KEY).is_some());
    let lit_scalar = format_point_literal(&rec_scalar);
    assert!(lit_scalar.contains("WITH PAYLOAD"));
    assert!(lit_scalar.contains("'$payload': 'scalar_data'"));
    assert!(lit_scalar.contains("title: 'another'"));
    let stmt_scalar = format!("UPSERT INTO docs VALUES {};", lit_scalar);
    let parsed_scalar = qql_core::parser::Parser::parse(&stmt_scalar).expect("must parse");
    let qql_core::ast::Stmt::Upsert(u) = parsed_scalar else {
        panic!()
    };
    let qql_core::ast::PointEntry::Inline(p) = &u.points[0] else {
        panic!()
    };
    assert_eq!(p.payload.len(), 2);
    assert!(p.payload.iter().any(|(k, _)| k == "$payload"));
    assert!(p.payload.iter().any(|(k, _)| k == "title"));
}

#[test]
fn format_point_literal_matches_upsert_grammar() {
    let rec = json!({
        "id": 1,
        "title": "café",
        "vector": [0.1, 0.2]
    });
    let lit = format_point_literal(&rec);
    assert!(lit.starts_with("{id: 1, vector: [0.1, 0.2]"));
    assert!(lit.contains("title: 'café'"));
    let stmt = format!("UPSERT INTO docs VALUES {};", lit);
    qql_core::parser::Parser::parse(&stmt).expect("upsert should parse");
}

#[test]
fn format_named_and_sparse_vectors() {
    let rec = json!({
        "id": "p1",
        "vector": {
            "dense": [0.5, 0.5],
            "sparse": { "indices": [1, 7], "values": [0.2, 0.9] }
        }
    });
    let lit = format_point_literal(&rec);
    let stmt = format!("UPSERT INTO docs VALUES {};", lit);
    qql_core::parser::Parser::parse(&stmt).expect("named+sparse upsert should parse");
}

#[test]
fn format_string_id_with_quote_escapes() {
    let rec = json!({ "id": "o'reilly", "vector": [1.0] });
    let lit = format_point_literal(&rec);
    assert!(lit.contains("id: 'o\\'reilly'"));
    let stmt = format!("UPSERT INTO docs VALUES {};", lit);
    qql_core::parser::Parser::parse(&stmt).expect("escaped id should parse");
}

#[test]
fn format_upsert_batch_statement() {
    let records = vec![
        json!({"id": 1, "vector": [0.1], "t": "a"}),
        json!({"id": 2, "vector": [0.2], "t": "b"}),
    ];
    let stmt = format_upsert_statement("docs", &records, None);
    assert!(stmt.starts_with("UPSERT INTO docs VALUES\n"));
    assert!(!stmt.contains("SHARD"));
    let full = format!("{};", stmt.trim_end());
    qql_core::parser::Parser::parse(&full).expect("batch upsert should parse");
}

#[test]
fn format_upsert_batch_with_shard_key_parses() {
    use qql_core::ast::ShardKey;
    let records = vec![json!({"id": 1, "vector": [0.1], "district": "Mitte"})];
    let keyword =
        format_upsert_statement("docs", &records, Some(&ShardKey::Keyword("Mitte".into())));
    assert!(keyword.contains("SHARD 'Mitte'"));
    qql_core::parser::Parser::parse(&format!("{};", keyword.trim_end()))
        .expect("keyword SHARD upsert should parse");
    let number = format_upsert_statement("docs", &records, Some(&ShardKey::Number(101)));
    assert!(number.contains("SHARD 101"));
    qql_core::parser::Parser::parse(&format!("{};", number.trim_end()))
        .expect("numeric SHARD upsert should parse");
}

#[test]
fn parse_shard_key_list_sorts_and_dedupes_typed_keys() {
    use qql::PlanShardKey;
    use qql_core::ast::ShardKey;
    let typed = vec![
        PlanShardKey::Number(101),
        PlanShardKey::Keyword("Mitte".into()),
        // Duplicate keyword: the typed payload dedupes.
        PlanShardKey::Keyword("Mitte".into()),
    ];
    assert_eq!(
        parse_shard_key_list(&typed),
        vec![ShardKey::Keyword("Mitte".into()), ShardKey::Number(101),]
    );
    // Empty means an auto-sharded collection (single stream).
    assert!(parse_shard_key_list(&[]).is_empty());
}

#[test]
fn extract_scroll_page_returns_typed_hits() {
    let hits = vec![
        qql::executor::SearchHit {
            id: PlanPointId::Number(1),
            score: 0.0,
            payload: Some(std::collections::HashMap::new()),
            collection: None,
            vector: None,
            prefetch: None,
        },
        qql::executor::SearchHit {
            id: PlanPointId::String("a".into()),
            score: 0.0,
            payload: None,
            collection: None,
            vector: None,
            prefetch: None,
        },
    ];
    let response = BackendResponse {
        data: ExecData::Hits(hits),
        telemetry: None,
        batch_error: None,
    };
    let points = extract_scroll_page(&response).expect("every hit serializes");
    assert_eq!(points.len(), 2);
    assert_eq!(points[0]["id"], 1);
    assert_eq!(points[1]["id"], "a");
}

#[test]
fn extract_empty_page() {
    let response = BackendResponse {
        data: ExecData::Hits(Vec::new()),
        telemetry: None,
        batch_error: None,
    };
    assert!(extract_scroll_page(&response).expect("empty").is_empty());
}

#[test]
fn drop_resumed_point_drops_only_the_cursor() {
    let points = vec![json!({"id": 7}), json!({"id": 8})];
    // Inclusive-offset backends repeat the resume cursor first.
    assert_eq!(
        drop_resumed_point(points.clone(), Some(&PlanPointId::Number(7))),
        vec![json!({"id": 8})]
    );
    // Exclusive-offset pages never start at the cursor: untouched.
    assert_eq!(
        drop_resumed_point(points.clone(), Some(&PlanPointId::Number(6))),
        points
    );
    assert_eq!(drop_resumed_point(points.clone(), None), points);
    assert!(drop_resumed_point(Vec::new(), Some(&PlanPointId::Number(7))).is_empty());
}

#[tokio::test]
async fn scroll_pages_batch_size_one_streams_every_point() {
    use super::scroll_fake::FakeScrollOps;

    let points = vec![
        json!({"id": 1, "payload": {"n": "a"}}),
        json!({"id": 2, "payload": {"n": "b"}}),
        json!({"id": 3, "payload": {"n": "c"}}),
    ];
    let ops = FakeScrollOps::new(points);
    let mut pages = ScrollPages::new(&ops, "docs", 1);
    let mut seen = Vec::new();
    while let Some(page) = pages.next().await.expect("scroll") {
        for point in page {
            seen.push(point["id"].as_u64().expect("numeric id"));
        }
    }
    assert_eq!(seen, [1, 2, 3], "batch_size=1 must not truncate the stream");
    // First fetch is exactly batch_size; after a last-seen cursor one extra
    // point covers the inclusive-offset repeat.
    assert_eq!(*ops.limits.lock().expect("limits"), vec![1, 2, 2, 2]);
}

#[tokio::test]
async fn scroll_pages_batch_size_one_with_exactly_two_points() {
    use super::scroll_fake::FakeScrollOps;

    let points = vec![
        json!({"id": 10, "payload": {"n": "a"}}),
        json!({"id": 11, "payload": {"n": "b"}}),
    ];
    let ops = FakeScrollOps::new(points);
    let mut pages = ScrollPages::new(&ops, "docs", 1);
    let mut seen = Vec::new();
    while let Some(page) = pages.next().await.expect("scroll") {
        for point in page {
            seen.push(point["id"].as_u64().expect("numeric id"));
        }
    }
    assert_eq!(seen, [10, 11]);
}

#[test]
fn dumped_script_splits_cleanly() {
    let create = "CREATE COLLECTION docs (dense VECTOR(4, COSINE));";
    let index = "CREATE INDEX ON COLLECTION docs FOR title TYPE text;";
    let upsert = "UPSERT INTO docs VALUES\n  {id: 1, vector: [0.1, 0.2, 0.3, 0.4], title: 'x'};";
    // Every statement starter a user may append to validate the dump.
    let count = "COUNT FROM docs;";
    let facet = "FACET title FROM docs LIMIT 5;";
    let clear = "CLEAR PAYLOAD FROM docs WHERE title = 'x';";
    let quota = "SET QUOTA (enabled = true);";
    let batch = "BATCH { QUERY [0.1, 0.2, 0.3, 0.4] FROM docs LIMIT 1; };";
    let script = format!(
        "{create}\n\n{index}\n\n{upsert}\n\n{count}\n\n{facet}\n\n{clear}\n\n{quota}\n\n{batch}\n"
    );
    let stmts = crate::script::split_statements(&script).expect("split");
    assert_eq!(stmts.len(), 8);
    for stmt in &stmts {
        qql_core::parser::Parser::parse(stmt).expect("each split statement must re-parse");
    }
}

#[test]
fn bulk_and_restore_threshold_statements() {
    let bulk = indexing_threshold_statement("docs", DEFAULT_BULK_INDEXING_THRESHOLD);
    assert_eq!(
        bulk,
        format!(
            "ALTER COLLECTION docs WITH OPTIMIZERS (indexing_threshold = {DEFAULT_BULK_INDEXING_THRESHOLD})"
        )
    );

    let restore = restore_optimizers_statement("docs", Some(12_345));
    assert!(
        restore.contains("indexing_threshold = 12345"),
        "restore must keep the source threshold: {restore}"
    );

    let defaulted = restore_optimizers_statement("docs", None);
    assert!(
        defaulted.contains(&format!(
            "indexing_threshold = {DEFAULT_INDEXING_THRESHOLD}"
        )),
        "missing source threshold falls back to Qdrant's default: {defaulted}"
    );

    for stmt in [&bulk, &restore, &defaulted] {
        qql_core::parser::Parser::parse(&format!("{stmt};"))
            .unwrap_or_else(|e| panic!("'{stmt}' must re-parse: {e}"));
    }
}

#[test]
fn prelude_orders_create_indexes_shard_keys_then_bulk_alter() {
    let mut info = info_with_vectors(
        vec![VectorSpec {
            name: None,
            size: 4,
            distance: "Cosine".into(),
            hnsw: None,
            quantization: None,
            multivector: None,
            on_disk: None,
            datatype: None,
            memory: None,
        }],
        vec![],
    );
    info.schema.payload_indexes = vec![PayloadIndexSpec {
        field: "title".into(),
        data_type: "text".into(),
        params: serde_json::Map::new(),
        is_tenant: None,
    }];
    let shard_keys = vec![ShardKey::Keyword("acme".into())];

    let prelude = generate_prelude(
        "docs",
        &info,
        &shard_keys,
        Some(DEFAULT_BULK_INDEXING_THRESHOLD),
        &[],
    )
    .expect("prelude");

    let create = prelude.find("CREATE COLLECTION docs").expect("CREATE");
    let index = prelude.find("CREATE INDEX").expect("CREATE INDEX");
    let shard = prelude.find("CREATE SHARD KEY").expect("CREATE SHARD KEY");
    let bulk = prelude.find("ALTER COLLECTION docs").expect("bulk ALTER");
    assert!(create < index, "CREATE must precede indexes");
    assert!(index < shard, "indexes must precede shard keys");
    assert!(shard < bulk, "shard keys must precede the bulk ALTER");
    assert!(prelude[bulk..].contains(&format!(
        "indexing_threshold = {DEFAULT_BULK_INDEXING_THRESHOLD}"
    )));

    let statements = crate::script::split_statements(&prelude).expect("prelude splits");
    assert_eq!(statements.len(), 4, "prelude: {prelude}");
    for stmt in &statements {
        qql_core::parser::Parser::parse(stmt)
            .unwrap_or_else(|e| panic!("prelude statement must parse: {e}; {stmt}"));
    }
}

fn unique_dump_path(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    std::env::temp_dir().join(format!("qql-dump-{tag}-{}-{nanos}.qql", std::process::id()))
}

#[tokio::test]
async fn dump_rejects_zero_bulk_threshold_before_backend() {
    let executor = Executor::new(Box::new(scroll_fake::FakeScrollOps::new(Vec::new())), None);
    let output = unique_dump_path("zero-bulk-threshold");
    let opts = DumpOptions {
        batch_size: 10,
        bulk_threshold_kb: 0,
        ..DumpOptions::new("docs", output.to_str().unwrap())
    };
    let err = dump_collection(&executor, &opts, None)
        .await
        .expect_err("zero bulk threshold must be rejected");
    assert!(
        err.to_string().contains("bulk-threshold-kb must be >= 1"),
        "unexpected error: {err}"
    );
    assert!(!output.exists(), "validation must fail before writing");
    assert!(!output.with_extension("qql.tmp").exists());
}

#[tokio::test]
async fn empty_dump_still_restores_indexing_threshold() {
    let executor = Executor::new(Box::new(scroll_fake::FakeScrollOps::new(Vec::new())), None);
    let output = unique_dump_path("empty-restore");
    let opts = DumpOptions {
        batch_size: 10,
        ..DumpOptions::new("docs", output.to_str().unwrap())
    };
    let stats = dump_collection(&executor, &opts, None)
        .await
        .expect("empty collection dumps");
    assert_eq!(stats.written, 0);

    let text = std::fs::read_to_string(&output).expect("dump file");
    let _ = std::fs::remove_file(&output);
    let statements = crate::script::split_statements(&text).expect("dump splits");
    assert_eq!(statements.len(), 3, "no upserts expected: {text}");
    assert!(
        statements[1].contains(&format!(
            "indexing_threshold = {DEFAULT_BULK_INDEXING_THRESHOLD}"
        )),
        "bulk ALTER missing: {text}"
    );
    assert!(
        statements[2].contains(&format!(
            "indexing_threshold = {DEFAULT_INDEXING_THRESHOLD}"
        )),
        "restore ALTER must be written even with zero points: {text}"
    );
}

#[tokio::test]
async fn scroll_pages_fetch_exactly_batch_size_and_return_at_most_batch_size() {
    use super::scroll_fake::FakeScrollOps;

    let points: Vec<_> = (1..=250).map(|id| json!({"id": id})).collect();
    let ops = FakeScrollOps::new(points);
    let mut pages = ScrollPages::new(&ops, "docs", 100);
    let mut sizes = Vec::new();
    let mut seen = Vec::new();
    while let Some(page) = pages.next().await.expect("scroll") {
        sizes.push(page.len());
        seen.extend(page.iter().map(|p| p["id"].as_u64().expect("id")));
    }
    assert_eq!(sizes, [100, 100, 50]);
    assert_eq!(seen, (1..=250).collect::<Vec<_>>(), "no gaps, no repeats");
    assert_eq!(
        ops.limits.lock().expect("limits")[0],
        100,
        "--batch-size 100 fetches 100 points, not 101"
    );
}

#[tokio::test]
async fn scroll_cursor_is_last_seen_and_resume_skips_it() {
    use super::ScrollCursor;
    use super::scroll_fake::FakeScrollOps;

    let points: Vec<_> = (1..=5).map(|id| json!({"id": id})).collect();
    let ops = FakeScrollOps::new(points.clone());
    let mut pages = ScrollPages::new(&ops, "docs", 2);
    pages.next().await.expect("scroll").expect("page");
    assert_eq!(
        pages.cursor(),
        Some(&ScrollCursor::LastSeen(PlanPointId::Number(2)))
    );

    // A checkpointed last-seen cursor resumes after the point, not at it.
    let ops = FakeScrollOps::new(points.clone());
    let mut resumed = ScrollPages::new(&ops, "docs", 2)
        .resume(Some(ScrollCursor::LastSeen(PlanPointId::Number(2))));
    let page = resumed.next().await.expect("scroll").expect("page");
    let ids: Vec<_> = page.iter().map(|p| p["id"].as_u64().expect("id")).collect();
    assert_eq!(ids, [3, 4]);

    // A server-style next offset is inclusive: no repeat to drop.
    let ops = FakeScrollOps::new(points);
    let mut inclusive = ScrollPages::new(&ops, "docs", 2)
        .resume(Some(ScrollCursor::NextOffset(PlanPointId::Number(2))));
    let page = inclusive.next().await.expect("scroll").expect("page");
    let ids: Vec<_> = page.iter().map(|p| p["id"].as_u64().expect("id")).collect();
    assert_eq!(ids, [2, 3]);
    assert_eq!(ops.limits.lock().expect("limits")[0], 2);
}

#[test]
fn checkpoint_cursor_serializes_with_explicit_semantics() {
    let cursor = super::ScrollCursor::LastSeen(PlanPointId::Number(7));
    let json = serde_json::to_value(&cursor).expect("serialize");
    assert_eq!(json, json!({"last_seen": 7}));
    let back: super::ScrollCursor = serde_json::from_value(json).expect("deserialize");
    assert_eq!(back, cursor);
}

// ── AST-based schema DDL (Qdrant 1.20.3 / QQL 1.9) ─────────────

/// A Qdrant 1.20.3 `GET /collections/{name}` result exercising every option
/// the dump must carry.
fn rest_1_20_3_fixture() -> serde_json::Value {
    json!({
        "status": "green",
        "config": {
            "params": {
                "vectors": {
                    "body": {
                        "size": 8,
                        "distance": "Cosine",
                        "hnsw_config": {"m": 32, "indexing_algorithm": "hnsw", "indexing_effort": "high"},
                        "quantization_config": {"turbo": {"bits": "bits8", "always_ram": true}},
                        "datatype": "float16",
                        "on_disk": true
                    },
                    "colbert": {
                        "size": 4,
                        "distance": "Dot",
                        "multivector_config": {"comparator": "max_sim"},
                        "datatype": "turbo8"
                    },
                    "title": {"size": 4, "distance": "Euclid", "datatype": "turbo16"}
                },
                "sparse_vectors": {
                    "bm25": {"modifier": "idf", "index": {"on_disk": true, "full_scan_threshold": 5000, "datatype": "float16"}}
                },
                "shard_number": 2,
                "sharding_method": "auto",
                "replication_factor": 2,
                "write_consistency_factor": 1,
                "read_fan_out_factor": 2,
                "read_fan_out_delay_ms": 50,
                "on_disk_payload": true,
                "payload": {"memory": "cold"},
                "id_tracker": {"memory": "cached"}
            },
            "hnsw_config": {
                "m": 16,
                "ef_construct": 100,
                "full_scan_threshold": 10000,
                "max_indexing_threads": 0,
                "on_disk": false,
                "indexing_algorithm": "auto",
                "indexing_effort": "xhigh"
            },
            "optimizer_config": {
                "deleted_threshold": 0.2,
                "vacuum_min_vector_number": 1000,
                "default_segment_number": 0,
                "indexing_threshold": 20000,
                "flush_interval_sec": 5,
                "max_optimization_threads": null
            },
            "wal_config": {"wal_capacity_mb": 32, "wal_segments_ahead": 0, "wal_retain_closed": 1},
            "quantization_config": {"turbo": {"bits": "bits8"}},
            "strict_mode_config": {
                "enabled": true,
                "max_query_limit": 100,
                "require_tenant_filter": true,
                "unindexed_filtering_retrieve": false
            },
            "metadata": {"owner": "search-team", "tier": 2},
            "rescoring_strategy": "by_shard"
        },
        "payload_schema": {
            "body_text": {
                "data_type": "text",
                "params": {
                    "type": "text",
                    "tokenizer": "word",
                    "lowercase": true,
                    "stemmer": {"type": "snowball", "language": "english"},
                    "stopwords": {"languages": ["english"], "custom": ["qdrant"]},
                    "scoring": {"type": "bm25"},
                    "phrase_matching": true,
                    "min_token_len": null
                },
                "points": 10
            },
            "code": {
                "data_type": "text",
                "params": {"type": "text", "tokenizer": "code", "scoring": {"type": "bm25"}}
            },
            "offers_title": {
                "data_type": "text",
                "params": {"type": "text", "tokenizer": "word", "nested": "offers"}
            },
            "tenant": {
                "data_type": "keyword",
                "params": {"type": "keyword", "is_tenant": true, "on_disk": true}
            },
            "price": {"data_type": "float"}
        }
    })
}

fn fixture_info() -> CollectionInfo {
    CollectionInfo {
        status: "green".into(),
        points_count: 0,
        indexed_vectors_count: None,
        segments_count: 1,
        schema: qql::backend::schema_from_rest_result(&rest_1_20_3_fixture()),
    }
}

/// Every emitted statement re-parses and is a fixed point of `qql fmt`.
fn assert_canonical(stmt: &str) {
    let parsed = qql_core::parser::Parser::parse(&format!("{stmt};"))
        .unwrap_or_else(|e| panic!("must parse: {e}\n{stmt}"));
    assert_eq!(qql_core::fmt::format_stmt(&parsed), stmt, "not canonical");
    // ...and the plan layer lowers it (what a replay actually sends).
    crate::commands::explain_source(&format!("{stmt};"), None)
        .unwrap_or_else(|e| panic!("must plan: {e}\n{stmt}"));
}

#[test]
fn rest_1_20_3_collection_round_trips_through_ast() {
    let info = fixture_info();
    let create = create_collection_sql("docs", &info.schema).expect("create");
    assert_canonical(&create);
    // Parsing the emitted text yields exactly the AST schema_ddl built.
    let mut parsed = qql_core::parser::Parser::parse(&format!("{create};")).expect("parse");
    // The parser also fills the ALTER-only `quantization_update` mirror.
    if let qql_core::ast::Stmt::CreateCollection(stmt) = &mut parsed
        && let Some(config) = stmt.config.as_mut()
    {
        config.quantization_update = None;
    }
    let built = create_collection_ast("docs", &info.schema).expect("ast");
    assert_eq!(
        parsed,
        qql_core::ast::Stmt::CreateCollection(Box::new(built))
    );

    for needle in [
        // per-vector + global HNSW build knobs (Qdrant 1.20)
        "indexing_algorithm = 'hnsw'",
        "indexing_effort = 'high'",
        "indexing_algorithm = 'auto'",
        "indexing_effort = 'xhigh'",
        // Turbo bits = 8 (per-vector and collection-level)
        "bits = 8",
        // turbo datatypes
        "datatype = 'turbo8'",
        "datatype = 'turbo16'",
        "datatype = 'float16'",
        // collection params
        "id_tracker_memory = 'cached'",
        "payload_memory = 'cold'",
        "write_consistency_factor = 1",
        "read_fan_out_factor = 2",
        "read_fan_out_delay_ms = 50",
        "replication_factor = 2",
        "rescoring_strategy = 'by_shard'",
        // WAL, strict mode, metadata
        "wal_capacity_mb = 32",
        "wal_retain_closed = 1",
        "require_tenant_filter = true",
        "max_query_limit = 100",
        "owner = 'search-team'",
        // sparse index
        "modifier = 'idf'",
        "full_scan_threshold = 5000",
    ] {
        assert!(create.contains(needle), "missing {needle:?} in:\n{create}");
    }
    let sparse = &info.schema.sparse_vectors[0];
    assert!(
        sparse.index.as_ref().and_then(|i| i.datatype).is_some(),
        "typed sparse index datatype: {sparse:?}"
    );
    // Qdrant's 0 = auto on positive-only keys is dropped, not emitted.
    assert!(!create.contains("max_indexing_threads"), "{create}");
    assert!(!create.contains("default_segment_number"), "{create}");
}

#[test]
fn rest_1_20_3_payload_indexes_round_trip_through_ast() {
    let info = fixture_info();
    let indexes = create_index_sqls("docs", &info.schema.payload_indexes).expect("indexes");
    assert_eq!(indexes.len(), 5);
    for stmt in &indexes {
        assert_canonical(stmt);
    }
    let joined = indexes.join("\n");
    for needle in [
        "stemmer = 'english'",
        "stopwords = ",
        "'qdrant'",
        "scoring = 'bm25'",
        "tokenizer = 'code'",
        "nested = 'offers'",
        "phrase_matching = true",
        "is_tenant = true",
        "TYPE float",
    ] {
        assert!(joined.contains(needle), "missing {needle:?} in:\n{joined}");
    }
    // null REST params are absent, not emitted
    assert!(!joined.contains("min_token_len"), "{joined}");
}

#[test]
fn prelude_from_rest_fixture_is_canonical_and_ordered() {
    let info = fixture_info();
    let prelude = generate_prelude(
        "docs",
        &info,
        &[],
        Some(DEFAULT_BULK_INDEXING_THRESHOLD),
        &["Partial dump: WHERE price > 1".to_string()],
    )
    .expect("prelude");
    assert!(prelude.contains("-- Partial dump: WHERE price > 1\n"));
    let statements = crate::script::split_statements(&prelude).expect("split");
    // CREATE COLLECTION + 5 indexes + bulk ALTER
    assert_eq!(statements.len(), 7, "{prelude}");
    assert!(statements[0].starts_with("CREATE COLLECTION docs"));
    assert!(statements[6].starts_with("ALTER COLLECTION docs"));
}

#[test]
fn unknown_or_missing_distance_fails_loudly() {
    let mut info = fixture_info();
    info.schema.vectors[0].distance = "Hamming".into();
    let err = create_collection_sql("docs", &info.schema).expect_err("unknown distance");
    assert!(err.to_string().contains("Hamming"), "{err}");

    info.schema.vectors[0].distance = String::new();
    let err = create_collection_sql("docs", &info.schema).expect_err("missing distance");
    assert!(err.to_string().contains("no distance metric"), "{err}");

    // The REST reader no longer invents Cosine.
    let schema = qql::backend::schema_from_rest_result(&json!({
        "config": {"params": {"vectors": {"size": 4}}}
    }));
    assert_eq!(schema.vectors[0].distance, "");
    assert!(create_collection_sql("docs", &schema).is_err());
}

#[test]
fn unknown_or_missing_index_type_fails_loudly() {
    let schema = qql::backend::schema_from_rest_result(&json!({
        "payload_schema": {"a": {"params": {}}, "b": {"data_type": "vector_blob"}}
    }));
    // Verbatim, never silently rebuilt as keyword.
    assert_eq!(schema.payload_indexes[0].data_type, "");
    assert_eq!(schema.payload_indexes[1].data_type, "vector_blob");
    let err = create_index_sqls("docs", &schema.payload_indexes[..1]).expect_err("missing");
    assert!(err.to_string().contains("no data type"), "{err}");
    let err = create_index_sqls("docs", &schema.payload_indexes[1..]).expect_err("unknown");
    assert!(err.to_string().contains("vector_blob"), "{err}");
}

#[test]
fn unknown_index_option_fails_instead_of_dropping() {
    let mut spec = PayloadIndexSpec {
        field: "title".into(),
        data_type: "text".into(),
        params: serde_json::Map::new(),
        is_tenant: None,
    };
    spec.params.insert("tokenizer".into(), json!("klingon"));
    assert!(create_index_sqls("docs", &[spec]).is_err());
}

#[test]
fn empty_schema_emits_bare_create() {
    let create = create_collection_sql("empty", &CollectionSchema::default()).expect("create");
    assert_eq!(create, "CREATE COLLECTION empty");
}

#[test]
fn unnamed_vector_is_named_dense() {
    let info = info_with_vectors(
        vec![VectorSpec {
            name: None,
            size: 4,
            distance: "Cosine".into(),
            ..VectorSpec::default()
        }],
        vec![],
    );
    let create = create_collection_sql("docs", &info.schema).expect("create");
    assert_canonical(&create);
    assert!(create.contains("dense VECTOR(4, COSINE)"), "{create}");
}

#[test]
fn tenant_promotion_happens_on_the_typed_schema() {
    let mut schema = fixture_info().schema;
    crate::schema_ddl::promote_tenant_index(&mut schema, "price");
    crate::schema_ddl::promote_tenant_index(&mut schema, "org");
    let indexes = create_index_sqls("docs", &schema.payload_indexes).expect("indexes");
    let org = indexes.iter().find(|s| s.contains("FOR org")).expect("org");
    assert!(
        org.contains("TYPE keyword") && org.contains("is_tenant = true"),
        "{org}"
    );
    let price = indexes
        .iter()
        .find(|s| s.contains("FOR price"))
        .expect("price");
    assert!(price.contains("is_tenant = true"), "{price}");
    for stmt in &indexes {
        assert_canonical(stmt);
    }
}

#[tokio::test]
async fn dump_streams_to_any_writer_with_where_note() {
    let executor = Executor::new(
        Box::new(scroll_fake::FakeScrollOps::new(vec![
            json!({"id": 1, "vector": [0.1, 0.2]}),
        ])),
        None,
    );
    let opts = DumpOptions {
        where_clause: Some("WHERE city = 'Berlin'"),
        ..DumpOptions::new("docs", STDOUT_PATH)
    };
    assert!(opts.to_stdout());
    let filter = crate::migrate::filter::optional_where_filter("docs", opts.where_clause)
        .expect("where parses");
    let mut out = Vec::new();
    let stats = write_dump(&executor, &opts, filter, &mut out, None)
        .await
        .expect("dump");
    assert_eq!(stats.written, 1);
    let text = String::from_utf8(out).expect("utf8");
    assert!(
        text.contains("-- Partial dump: WHERE city = 'Berlin'"),
        "{text}"
    );
    assert!(text.contains("UPSERT INTO docs"), "{text}");
}

#[tokio::test]
async fn dump_rejects_bad_where_before_backend() {
    let executor = Executor::new(Box::new(scroll_fake::FakeScrollOps::new(Vec::new())), None);
    let output = unique_dump_path("bad-where");
    let opts = DumpOptions {
        where_clause: Some("WHERE"),
        ..DumpOptions::new("docs", output.to_str().unwrap())
    };
    let err = dump_collection(&executor, &opts, None)
        .await
        .expect_err("empty WHERE");
    assert!(err.to_string().contains("WHERE clause is empty"), "{err}");
    assert!(!output.exists());
}

#[tokio::test]
async fn dump_shard_key_requires_custom_sharding() {
    let executor = Executor::new(Box::new(scroll_fake::FakeScrollOps::new(Vec::new())), None);
    let output = unique_dump_path("shard-key");
    let opts = DumpOptions {
        shard_key: Some("acme"),
        ..DumpOptions::new("docs", output.to_str().unwrap())
    };
    let err = dump_collection(&executor, &opts, None)
        .await
        .expect_err("auto-sharded collection");
    assert!(err.to_string().contains("custom-sharded"), "{err}");
    assert!(!output.exists());
}

#[tokio::test]
async fn dump_schema_only_emits_ddl_and_shard_keys_without_scrolling() {
    let mut info = info_with_vectors(
        vec![VectorSpec {
            name: None,
            size: 4,
            distance: "Cosine".into(),
            ..VectorSpec::default()
        }],
        vec![],
    );
    info.schema.payload_indexes = vec![PayloadIndexSpec {
        field: "title".into(),
        data_type: "text".into(),
        params: serde_json::Map::new(),
        is_tenant: None,
    }];
    let ops = scroll_fake::FakeScrollOps::new(vec![json!({
        "id": 1,
        "vector": [0.1, 0.2, 0.3, 0.4]
    })])
    .with_schema(info, vec![PlanShardKey::Keyword("acme".into())])
    .forbid_scroll();
    let executor = Executor::new(Box::new(ops), None);
    let output = unique_dump_path("schema-only");
    let opts = DumpOptions {
        schema_only: true,
        ..DumpOptions::new("docs", output.to_str().unwrap())
    };
    let stats = dump_collection(&executor, &opts, None)
        .await
        .expect("schema-only dump succeeds without scrolling");
    assert_eq!(
        stats,
        DumpStats {
            written: 0,
            skipped: 0,
            batches: 0,
        }
    );

    let text = std::fs::read_to_string(&output).expect("dump file");
    let _ = std::fs::remove_file(&output);
    assert!(text.contains("-- Schema only (no points)\n"), "{text}");
    assert!(
        text.contains("-- Written: 0\n-- Skipped: 0\n-- Batches: 0\n"),
        "{text}"
    );
    assert!(!text.contains("UPSERT"), "must not emit UPSERT: {text}");
    assert!(
        !text.contains("ALTER COLLECTION"),
        "must not emit bulk or restore ALTER: {text}"
    );
    let statements = crate::script::split_statements(&text).expect("dump splits");
    assert_eq!(
        statements.len(),
        3,
        "expected CREATE COLLECTION + CREATE INDEX + CREATE SHARD KEY: {text}"
    );
    assert!(statements[0].starts_with("CREATE COLLECTION docs"));
    assert!(statements[1].starts_with("CREATE INDEX ON COLLECTION docs FOR title"));
    assert_eq!(
        statements[2].trim_end_matches(';'),
        "CREATE SHARD KEY 'acme' ON COLLECTION docs"
    );
    for stmt in &statements {
        qql_core::parser::Parser::parse(stmt)
            .unwrap_or_else(|e| panic!("statement must parse: {e}; {stmt}"));
    }
}
