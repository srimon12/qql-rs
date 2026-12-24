use qql::backend::{
    CollectionInfo, CollectionParamsSpec, CollectionSchema, PayloadIndexSpec, VectorSpec,
};
use qql::executor::{BackendResponse, ExecData, Executor};
use qql_core::ast::ShardKey;
use qql_plan::semantic::PlanPointId;
use serde_json::json;

use super::escape::*;
use super::point::*;
use super::quant::*;
use super::*;
use crate::bulk::{
    DEFAULT_BULK_INDEXING_THRESHOLD, DEFAULT_INDEXING_THRESHOLD, indexing_threshold_statement,
    restore_optimizers_statement,
};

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
            hnsw: None,
            optimizers: None,
            quantization: None,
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
fn create_unnamed_vector_collection() {
    let info = info_with_vectors(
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
    let stmt = generate_create_statement("docs", &info);
    assert_eq!(stmt, "CREATE COLLECTION docs (dense VECTOR(4, COSINE))");
    qql_core::parser::Parser::parse(&format!("{};", stmt))
        .expect("unnamed vector CREATE should parse");
}

#[test]
fn create_named_hybrid_collection() {
    let mut info = info_with_vectors(
        vec![
            VectorSpec {
                name: Some("dense".into()),
                size: 384,
                distance: "Cosine".into(),
                hnsw: None,
                quantization: None,
                multivector: None,
                on_disk: None,
                datatype: None,
                memory: None,
            },
            VectorSpec {
                name: Some("image".into()),
                size: 512,
                distance: "Dot".into(),
                hnsw: None,
                quantization: None,
                multivector: None,
                on_disk: None,
                datatype: None,
                memory: None,
            },
        ],
        vec!["sparse".into()],
    );
    info.schema.params = CollectionParamsSpec {
        shard_number: Some(2),
        sharding_method: None,
        on_disk_payload: Some(true),
        payload_memory: None,
        replication_factor: None,
        rescoring_strategy: Some("by_shard".into()),
    };
    let stmt = generate_create_statement("hybrid_docs", &info);
    assert!(stmt.starts_with("CREATE COLLECTION hybrid_docs ("));
    assert!(stmt.contains("dense VECTOR(384, COSINE)"));
    assert!(stmt.contains("image VECTOR(512, DOT)"));
    assert!(stmt.contains("sparse SPARSE"));
    assert!(stmt.contains("WITH PARAMS ("));
    assert!(stmt.contains("shard_number = 2"));
    assert!(stmt.contains("on_disk_payload = true"));
    assert!(stmt.contains("rescoring_strategy = 'by_shard'"));
    qql_core::parser::Parser::parse(&format!("{};", stmt)).expect("create should parse");
}

#[test]
fn create_falls_back_when_no_schema() {
    let info = CollectionInfo::default();
    let stmt = generate_create_statement("empty", &info);
    assert_eq!(stmt, "CREATE COLLECTION empty");
}

#[test]
fn indexes_from_typed_specs() {
    let indexes = vec![
        PayloadIndexSpec {
            field: "title".into(),
            data_type: "text".into(),
            params: {
                let mut m = serde_json::Map::new();
                m.insert("tokenizer".into(), json!("word"));
                m.insert("lowercase".into(), json!(true));
                m
            },
            is_tenant: None,
        },
        PayloadIndexSpec {
            field: "tenant_id".into(),
            data_type: "keyword".into(),
            params: serde_json::Map::new(),
            is_tenant: Some(true),
        },
    ];
    let stmts = generate_index_statements("docs", &indexes);
    assert_eq!(stmts.len(), 2);
    assert!(stmts[0].contains("FOR tenant_id TYPE keyword"));
    assert!(stmts[0].contains("is_tenant = true"));
    assert!(stmts[1].contains("FOR title TYPE text"));
    assert!(stmts[1].contains("tokenizer = 'word'"));
    assert!(stmts[1].contains("lowercase = true"));
    for s in &stmts {
        qql_core::parser::Parser::parse(&format!("{};", s)).expect("index should parse");
    }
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
        },
        qql::executor::SearchHit {
            id: PlanPointId::String("a".into()),
            score: 0.0,
            payload: None,
            collection: None,
            vector: None,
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
fn schema_from_rest_result_feeds_create() {
    let result = json!({
        "config": {
            "params": {
                "vectors": { "size": 8, "distance": "Euclid" },
                "sparse_vectors": { "bm25": {} },
                "shard_number": 1
            },
            "hnsw_config": { "m": 16, "memory": "pinned", "unknown": 1 },
            "optimizer_config": { "indexing_threshold": 20000, "max_optimization_threads": "auto" },
            "quantization_config": {
                "scalar": { "type": "int8", "quantile": 0.99, "always_ram": true }
            },
            "rescoring_strategy": "by_shard"
        },
        "payload_schema": {
            "city": { "data_type": "keyword" }
        }
    });
    let schema = qql::backend::schema_from_rest_result(&result);
    let info = CollectionInfo {
        status: "green".into(),
        points_count: 0,
        indexed_vectors_count: None,
        segments_count: 1,
        schema,
    };
    let create = format!("{};", generate_create_statement("docs", &info));
    assert!(
        create.contains("WITH HNSW (m = 16, memory = 'pinned')"),
        "{create}"
    );
    assert!(
        create.contains(
            "WITH OPTIMIZERS (indexing_threshold = 20000, max_optimization_threads = 'auto')"
        ),
        "{create}"
    );
    assert!(
        create.contains("WITH QUANTIZATION (type = 'scalar', always_ram = true, quantile = 0.99)"),
        "{create}"
    );
    assert!(
        create.contains("rescoring_strategy = 'by_shard'"),
        "{create}"
    );
    qql_core::parser::Parser::parse(&create).expect("create from rest schema");
    let indexes = generate_index_statements("docs", &info.schema.payload_indexes);
    assert_eq!(indexes.len(), 1);
    qql_core::parser::Parser::parse(&format!("{};", indexes[0])).expect("index from rest");
}

#[test]
fn create_omits_zero_positive_only_hnsw_and_optimizer_keys() {
    let mut vector_hnsw = serde_json::Map::new();
    vector_hnsw.insert("m".into(), json!(16));
    vector_hnsw.insert("max_indexing_threads".into(), json!(0));
    let mut info = info_with_vectors(
        vec![VectorSpec {
            name: Some("dense".into()),
            size: 4,
            distance: "Cosine".into(),
            hnsw: Some(vector_hnsw),
            quantization: None,
            multivector: None,
            on_disk: None,
            datatype: None,
            memory: None,
        }],
        vec![],
    );
    info.schema.hnsw = Some(qql_plan::HnswConfig {
        m: Some(16),
        max_indexing_threads: Some(0),
        ..Default::default()
    });
    info.schema.optimizers = Some(qql_plan::OptimizersConfig {
        default_segment_number: Some(0),
        indexing_threshold: Some(20000),
        ..Default::default()
    });
    let stmt = generate_create_statement("docs", &info);
    assert!(
        !stmt.contains("max_indexing_threads"),
        "zero max_indexing_threads should be omitted: {stmt}"
    );
    assert!(
        !stmt.contains("default_segment_number"),
        "zero default_segment_number should be omitted: {stmt}"
    );
    assert!(stmt.contains("indexing_threshold = 20000"));
    qql_core::parser::Parser::parse(&format!("{};", stmt))
        .expect("CREATE with omitted auto-zeros should parse");
}

#[test]
fn create_vector_with_hnsw_and_quantization() {
    let mut hnsw = serde_json::Map::new();
    hnsw.insert("m".into(), json!(16));
    hnsw.insert("ef_construct".into(), json!(100));

    let info = info_with_vectors(
        vec![VectorSpec {
            name: Some("dense".into()),
            size: 384,
            distance: "Cosine".into(),
            hnsw: Some(hnsw),
            quantization: Some(json!({
                "scalar": {
                    "type": "scalar",
                    "quantile": 0.99,
                    "always_ram": true
                }
            })),
            multivector: None,
            on_disk: Some(true),
            datatype: None,
            memory: None,
        }],
        vec![],
    );
    let stmt = generate_create_statement("docs", &info);
    assert!(stmt.contains("WITH HNSW ("));
    assert!(stmt.contains("m = 16"));
    assert!(stmt.contains("ef_construct = 100"));
    assert!(stmt.contains("WITH QUANTIZATION ("));
    assert!(stmt.contains("type = 'scalar'"));
    // Vector storage on_disk must use VECTOR, not be folded into HNSW.
    assert!(stmt.contains("WITH VECTOR (on_disk = true)"));
    let hnsw_idx = stmt.find("WITH HNSW (").unwrap();
    let hnsw_end = stmt[hnsw_idx..].find(')').unwrap() + hnsw_idx;
    assert!(
        !stmt[hnsw_idx..=hnsw_end].contains("on_disk"),
        "vector on_disk leaked into HNSW block: {}",
        &stmt[hnsw_idx..=hnsw_end]
    );
    qql_core::parser::Parser::parse(&format!("{};", stmt))
        .expect("HNSW+quantization CREATE should parse");
}

#[test]
fn product_and_binary_quantization_roundtrip_parse() {
    let product_stmt = "CREATE COLLECTION docs (v VECTOR(128, COSINE) WITH QUANTIZATION (type = 'product', compression = 'x16', always_ram = true));";
    let parsed = qql_core::parser::Parser::parse(product_stmt)
        .expect("product quantization CREATE should parse");
    if let qql_core::ast::Stmt::CreateCollection(stmt) = parsed {
        let q = stmt.vectors[0].quantization.as_ref().unwrap();
        assert_eq!(q.qtype, qql_core::ast::QuantizationType::Product);
        assert_eq!(q.compression.as_deref(), Some("x16"));
        assert!(q.always_ram);
    } else {
        panic!("expected CreateCollection");
    }

    let binary_stmt = "CREATE COLLECTION docs (v VECTOR(128, COSINE) WITH QUANTIZATION (type = 'binary', encoding = 'two_bits', always_ram = true));";
    let parsed = qql_core::parser::Parser::parse(binary_stmt)
        .expect("binary quantization CREATE should parse");
    if let qql_core::ast::Stmt::CreateCollection(stmt) = parsed {
        let q = stmt.vectors[0].quantization.as_ref().unwrap();
        assert_eq!(q.qtype, qql_core::ast::QuantizationType::Binary);
        assert_eq!(q.encoding.as_deref(), Some("two_bits"));
        assert!(q.always_ram);
    } else {
        panic!("expected CreateCollection");
    }
}

#[test]
fn create_vector_with_turbo_quantization() {
    let info = info_with_vectors(
        vec![VectorSpec {
            name: Some("dense".into()),
            size: 768,
            distance: "Cosine".into(),
            hnsw: None,
            // Nested REST/OpenAPI shape
            quantization: Some(json!({
                "turbo": {
                    "always_ram": true,
                    "bits": "bits1_5"
                }
            })),
            multivector: None,
            on_disk: None,
            datatype: None,
            memory: None,
        }],
        vec![],
    );
    let stmt = generate_create_statement("docs", &info);
    assert!(stmt.contains("WITH QUANTIZATION ("));
    assert!(stmt.contains("type = 'turbo'"));
    assert!(stmt.contains("bits = 1.5"));
    assert!(stmt.contains("always_ram = true"));
    qql_core::parser::Parser::parse(&format!("{};", stmt))
        .expect("turbo quantization CREATE should parse");
}

#[test]
fn format_quantization_turbo_flat_and_nested() {
    let nested = json!({"turbo": {"bits": "bits2", "always_ram": false}});
    let s = format_quantization_spec(&nested).unwrap();
    assert!(s.contains("type = 'turbo'"));
    assert!(s.contains("bits = 2"));

    let flat = json!({"type": "turbo", "turbo_bits": "bits4", "always_ram": true});
    let s = format_quantization_spec(&flat).unwrap();
    assert!(s.contains("type = 'turbo'"));
    assert!(s.contains("bits = 4"));
    assert!(!s.contains("turbo_bits"));
}

#[test]
fn format_quantization_product_and_binary() {
    let product = json!({"product": {"compression": "x16", "always_ram": true}});
    let s = format_quantization_spec(&product).unwrap();
    assert!(s.contains("type = 'product'"));
    assert!(s.contains("compression = 'x16'"));

    let binary = json!({"binary": {"always_ram": false, "encoding": "two_bits"}});
    let s = format_quantization_spec(&binary).unwrap();
    assert!(s.contains("type = 'binary'"));
    assert!(s.contains("encoding = 'two_bits'"));

    // Only the OpenAPI enum spellings are accepted now that every transport
    // emits them; legacy protobuf/numeric spellings are not re-interpreted.
    let legacy = json!({"binary": {"encoding": "TwoBits"}});
    let s = format_quantization_spec(&legacy).unwrap();
    assert!(!s.contains("encoding"));
}

/// Typed collection configs keep the previous JSON-map key order, including
/// `memory` (alphabetical inside the nested object) — dump SQL is unchanged.
#[test]
fn typed_quantization_memory_keeps_legacy_key_order() {
    let scalar = qql_plan::QuantizationConfig::Scalar {
        scalar: qql_plan::ScalarQuantization {
            qtype: "int8".into(),
            quantile: Some(0.99),
            always_ram: Some(true),
            memory: Some(qql_plan::types::MemoryPlacement::Pinned),
        },
    };
    assert_eq!(
        format_quantization_config(&scalar),
        "type = 'scalar', always_ram = true, memory = 'pinned', quantile = 0.99"
    );

    let binary = qql_plan::QuantizationConfig::Binary {
        binary: qql_plan::BinaryQuantization {
            always_ram: Some(false),
            encoding: Some("two_bits".into()),
            query_encoding: Some("scalar8bits".into()),
            memory: Some(qql_plan::types::MemoryPlacement::Cold),
        },
    };
    assert_eq!(
        format_quantization_config(&binary),
        "type = 'binary', always_ram = false, encoding = 'two_bits', memory = 'cold', query_encoding = 'scalar8bits'"
    );
}

#[test]
fn binary_encoding_numeric_alias_parses_canonical() {
    let stmt = "CREATE COLLECTION docs (v VECTOR(8, COSINE) WITH QUANTIZATION (type = 'binary', encoding = 2, query_encoding = 'scalar8bits'));";
    let parsed = qql_core::parser::Parser::parse(stmt).expect("numeric encoding should parse");
    if let qql_core::ast::Stmt::CreateCollection(c) = parsed {
        let q = c.vectors[0].quantization.as_ref().unwrap();
        assert_eq!(q.encoding.as_deref(), Some("two_bits"));
        assert_eq!(q.query_encoding.as_deref(), Some("scalar8bits"));
    } else {
        panic!("expected CreateCollection");
    }
}

#[test]
fn multivector_and_collection_level_blocks_roundtrip() {
    let stmt = "CREATE COLLECTION docs (mv VECTOR(128, COSINE) WITH MULTIVECTOR (comparator = 'max_sim')) WITH HNSW (m = 16) WITH OPTIMIZERS (indexing_threshold = 20000);";
    let parsed = qql_core::parser::Parser::parse(stmt)
        .expect("multivector + collection blocks should parse");
    if let qql_core::ast::Stmt::CreateCollection(c) = parsed {
        assert_eq!(
            c.vectors[0].multivector.as_ref().unwrap().comparator,
            qql_core::ast::MultivectorComparator::MaxSim
        );
        let cfg = c.config.as_ref().unwrap();
        assert_eq!(cfg.hnsw.as_ref().unwrap().m, Some(16));
        assert_eq!(
            cfg.optimizers.as_ref().unwrap().indexing_threshold,
            Some(20000)
        );
    } else {
        panic!("expected CreateCollection");
    }
}

#[test]
fn dump_emits_multivector_collection_blocks_and_query_encoding() {
    let mut multivector = serde_json::Map::new();
    multivector.insert("comparator".into(), json!("max_sim"));

    let mut info = info_with_vectors(
        vec![VectorSpec {
            name: Some("mv".into()),
            size: 128,
            distance: "Cosine".into(),
            hnsw: None,
            quantization: Some(json!({
                "binary": {
                    "type": "binary",
                    "encoding": "two_bits",
                    "query_encoding": "scalar8bits",
                    "always_ram": true
                }
            })),
            multivector: Some(multivector),
            on_disk: Some(true),
            datatype: None,
            memory: None,
        }],
        vec![],
    );
    info.schema.hnsw = Some(qql_plan::HnswConfig {
        m: Some(16),
        ..Default::default()
    });
    info.schema.optimizers = Some(qql_plan::OptimizersConfig {
        indexing_threshold: Some(20000),
        max_optimization_threads: Some(qql_plan::MaxOptimizationThreads::Auto),
        ..Default::default()
    });
    info.schema.quantization = Some(qql_plan::QuantizationConfig::Scalar {
        scalar: qql_plan::ScalarQuantization {
            qtype: "int8".into(),
            quantile: Some(0.99),
            always_ram: Some(true),
            memory: None,
        },
    });

    let stmt = generate_create_statement("docs", &info);
    assert!(stmt.contains("WITH MULTIVECTOR (comparator = 'max_sim')"));
    assert!(stmt.contains("WITH VECTOR (on_disk = true)"));
    assert!(stmt.contains("query_encoding = 'scalar8bits'"));
    assert!(stmt.contains("WITH HNSW (m = 16)"));
    assert!(stmt.contains("WITH OPTIMIZERS ("));
    assert!(stmt.contains("indexing_threshold = 20000"));
    assert!(stmt.contains("max_optimization_threads = 'auto'"));
    assert!(stmt.contains("WITH QUANTIZATION ("));
    assert!(stmt.contains("type = 'scalar'"));

    qql_core::parser::Parser::parse(&format!("{};", stmt))
        .expect("full dump CREATE should re-parse");
}

#[test]
fn vector_on_disk_parses_into_vectors_config_not_hnsw() {
    let stmt = "CREATE COLLECTION docs (v VECTOR(8, COSINE) WITH HNSW (m = 8, on_disk = false) WITH VECTOR (on_disk = true));";
    let parsed = qql_core::parser::Parser::parse(stmt).expect("should parse");
    let qql_core::ast::Stmt::CreateCollection(c) = parsed else {
        panic!("expected CreateCollection");
    };
    assert_eq!(c.vectors[0].hnsw.as_ref().unwrap().on_disk, Some(false));
    assert_eq!(c.vectors[0].vectors.as_ref().unwrap().on_disk, Some(true));
}

#[test]
fn sparse_vector_full_config_roundtrip() {
    let stmt = "CREATE COLLECTION docs (bm25 SPARSE WITH SPARSE (modifier = 'idf', full_scan_threshold = 10000, on_disk = true, datatype = 'float32'));";
    let parsed =
        qql_core::parser::Parser::parse(stmt).expect("sparse vector full config should parse");
    let qql_core::ast::Stmt::CreateCollection(c) = parsed else {
        panic!("expected CreateCollection");
    };
    assert_eq!(c.sparse_vectors[0].name, "bm25");
    assert_eq!(c.sparse_vectors[0].modifier.as_deref(), Some("idf"));
    let idx = c.sparse_vectors[0].index.as_ref().unwrap();
    assert_eq!(idx.full_scan_threshold, Some(10000));
    assert_eq!(idx.on_disk, Some(true));
    assert_eq!(idx.datatype, Some(qql_core::ast::VectorDatatype::Float32));
}

#[test]
fn sparse_with_sparse_and_index_blocks_merge() {
    let stmt = "CREATE COLLECTION docs (bm25 SPARSE WITH SPARSE (modifier = 'idf') WITH INDEX (full_scan_threshold = 5000, on_disk = true));";
    let parsed = qql_core::parser::Parser::parse(stmt).expect("merged sparse blocks");
    let qql_core::ast::Stmt::CreateCollection(c) = parsed else {
        panic!("expected CreateCollection");
    };
    assert_eq!(c.sparse_vectors[0].modifier.as_deref(), Some("idf"));
    let idx = c.sparse_vectors[0].index.as_ref().unwrap();
    assert_eq!(idx.full_scan_threshold, Some(5000));
    assert_eq!(idx.on_disk, Some(true));
}

#[test]
fn dump_emits_sparse_full_config_and_sharding_method() {
    let mut index = serde_json::Map::new();
    index.insert("full_scan_threshold".into(), json!(10000));
    index.insert("on_disk".into(), json!(true));
    index.insert("datatype".into(), json!("Float32")); // protobuf-style → normalize
    index.insert("unknown_field".into(), json!(1)); // must not be emitted

    let mut info = CollectionInfo::default();
    info.schema.sparse_vectors = vec![qql::backend::SparseVectorSpec {
        name: "bm25".into(),
        index: Some(index),
        modifier: Some("idf".into()),
    }];
    info.schema.params.sharding_method = Some("custom".into());
    info.schema.params.shard_number = Some(3);

    let stmt = generate_create_statement("docs", &info);
    assert!(stmt.contains("bm25 SPARSE WITH SPARSE ("));
    assert!(stmt.contains("modifier = 'idf'"));
    assert!(stmt.contains("full_scan_threshold = 10000"));
    assert!(stmt.contains("on_disk = true"));
    assert!(stmt.contains("datatype = 'float32'"));
    assert!(!stmt.contains("unknown_field"));
    assert!(stmt.contains("sharding_method = 'custom'"));
    assert!(stmt.contains("shard_number = 3"));
    qql_core::parser::Parser::parse(&format!("{};", stmt))
        .expect("dumped sparse CREATE should re-parse");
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

    let prelude = generate_prelude("docs", &info, &shard_keys, DEFAULT_BULK_INDEXING_THRESHOLD);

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
    let err = dump_collection(&executor, "docs", output.to_str().unwrap(), 10, 0, None)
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
    let stats = dump_collection(
        &executor,
        "docs",
        output.to_str().unwrap(),
        10,
        DEFAULT_BULK_INDEXING_THRESHOLD,
        None,
    )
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
