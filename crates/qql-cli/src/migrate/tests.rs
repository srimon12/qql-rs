use qql::backend::{
    CollectionInfo, CollectionParamsSpec, CollectionSchema, PayloadIndexSpec, VectorSpec,
};
use qql_plan::semantic::PlanPointId;
use serde_json::json;

use super::checkpoint::{self, Checkpoint, Phase};
use super::filter::{parse_where_filter, where_predicate};
use super::options::{
    DEFAULT_BULK_INDEXING_THRESHOLD, EndpointId, MigrateOptions, MissingShardKey, QuantizeKind,
    QuantizeSpec,
};
use super::pipeline::split_by_shard;
use super::schema::{
    apply_overrides, build_plan, quantize_config, restore_optimizers_statement, suppress_indexing,
};
use super::validate_endpoints;
use crate::bulk::DEFAULT_INDEXING_THRESHOLD;
use crate::schema_ddl::create_collection_sql;

fn sample_info() -> CollectionInfo {
    CollectionInfo {
        status: "green".into(),
        points_count: 10,
        indexed_vectors_count: None,
        segments_count: 1,
        schema: CollectionSchema {
            dense_vectors: vec!["dense".into()],
            sparse_vectors: Vec::new(),
            vectors: vec![VectorSpec {
                name: Some("dense".into()),
                size: 4,
                distance: "Cosine".into(),
                hnsw: None,
                quantization: None,
                multivector: None,
                on_disk: None,
                datatype: None,
                memory: None,
            }],
            payload_indexes: vec![PayloadIndexSpec {
                field: "city".into(),
                data_type: "keyword".into(),
                params: serde_json::Map::new(),
                is_tenant: None,
            }],
            params: CollectionParamsSpec {
                shard_number: Some(2),
                sharding_method: None,
                on_disk_payload: None,
                payload_memory: None,
                replication_factor: Some(1),
                ..CollectionParamsSpec::default()
            },
            hnsw: None,
            optimizers: None,
            quantization: None,
            ..CollectionSchema::default()
        },
    }
}

fn base_opts() -> MigrateOptions {
    MigrateOptions {
        source_collection: "docs".into(),
        target_collection: "docs_v2".into(),
        source: EndpointId::remote("http://localhost:6333"),
        target: EndpointId::remote("http://localhost:6333"),
        batch_size: 128,
        workers: 2,
        shard_number: None,
        replication_factor: None,
        sharding_method: None,
        quantize: None,
        shard_key: None,
        shard_key_field: None,
        missing_shard_key: MissingShardKey::Error,
        bulk_indexing_threshold: DEFAULT_BULK_INDEXING_THRESHOLD,
        cutover_alias: None,
        drop_source_after_cutover: false,
        where_clause: None,
        checkpoint_path: ".qql-migrate/docs__docs_v2.json".into(),
        resume: false,
        restart: false,
        dry_run: false,
        fast_bulk: true,
        verify: true,
        wait: true,
        recreate: false,
        batch_delay_ms: 0,
        max_rps: 0,
    }
}

#[test]
fn overrides_reshard_and_custom_sharding() {
    let mut info = sample_info();
    let mut opts = base_opts();
    opts.shard_number = Some(12);
    opts.replication_factor = Some(2);
    opts.shard_key_field = Some("tenant_id".into());
    apply_overrides(&mut info, &opts);
    assert_eq!(info.schema.params.shard_number, Some(12));
    assert_eq!(info.schema.params.replication_factor, Some(2));
    assert_eq!(
        info.schema.params.sharding_method.as_deref(),
        Some("custom")
    );
}

#[test]
fn fast_bulk_plan_suppresses_then_restores_indexing() {
    let info = sample_info();
    let opts = base_opts();
    let plan = build_plan(&info, &opts).expect("plan");
    qql_core::parser::Parser::parse(&format!("{};", plan.create)).expect("create parses");
    assert!(
        plan.create.contains(&format!(
            "indexing_threshold = {DEFAULT_BULK_INDEXING_THRESHOLD}"
        )),
        "bulk-load CREATE should suppress HNSW: {}",
        plan.create
    );
    assert_eq!(plan.indexes.len(), 1);
    qql_core::parser::Parser::parse(&format!("{};", plan.indexes[0])).expect("index parses");
    let restore = plan.restore_optimizers.expect("restore ALTER");
    assert!(restore.contains(&format!(
        "indexing_threshold = {DEFAULT_INDEXING_THRESHOLD}"
    )));
    qql_core::parser::Parser::parse(&format!("{};", restore)).expect("alter parses");
}

#[test]
fn scalar_quantize_create_parses() {
    let mut info = sample_info();
    let spec = QuantizeSpec::new(QuantizeKind::Scalar);
    info.schema.quantization = Some(quantize_config(&spec));
    let stmt = create_collection_sql("docs", &info.schema).expect("create");
    assert!(stmt.contains("WITH QUANTIZATION ("));
    assert!(stmt.contains("type = 'scalar'"));
    qql_core::parser::Parser::parse(&format!("{};", stmt)).expect("scalar quantize CREATE");
}

#[test]
fn binary_and_turbo_quantize_create_parse() {
    for kind in [
        QuantizeKind::Binary,
        QuantizeKind::Turbo,
        QuantizeKind::Product,
    ] {
        let mut info = sample_info();
        info.schema.quantization = Some(quantize_config(&QuantizeSpec::new(kind)));
        let stmt = create_collection_sql("docs", &info.schema).expect("create");
        assert!(
            stmt.contains(&format!("type = '{}'", kind.as_str())),
            "{stmt}"
        );
        qql_core::parser::Parser::parse(&format!("{};", stmt))
            .unwrap_or_else(|e| panic!("{kind:?} CREATE should parse: {e}; {stmt}"));
    }
}

#[test]
fn suppress_indexing_preserves_original() {
    let mut info = sample_info();
    info.schema.optimizers = Some(qql_plan::OptimizersConfig {
        indexing_threshold: Some(20000),
        ..Default::default()
    });
    let original = suppress_indexing(&mut info, DEFAULT_BULK_INDEXING_THRESHOLD);
    assert_eq!(original, Some(20000));
    assert_eq!(
        info.schema.optimizers.as_ref().unwrap().indexing_threshold,
        Some(DEFAULT_BULK_INDEXING_THRESHOLD)
    );
    let restore = restore_optimizers_statement("docs", original);
    assert!(restore.contains("indexing_threshold = 20000"));
}

#[test]
fn parse_where_accepts_bare_predicate() {
    let filter = parse_where_filter("docs", "city = 'berlin'").expect("parse");
    let encoded = serde_json::to_value(&filter).expect("json");
    let text = encoded.to_string();
    assert!(text.contains("berlin"), "{text}");
}

#[test]
fn parse_where_strips_where_keyword() {
    parse_where_filter("docs", "WHERE city = 'berlin' AND price < 100").expect("parse");
}

#[test]
fn checkpoint_roundtrip_and_fingerprint() {
    let dir = std::env::temp_dir().join(format!("qql-migrate-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("cp.json");
    let opts = base_opts();
    let mut cp = Checkpoint::new(&opts, 42);
    cp.phase = Phase::Ingest;
    cp.cursor = Some(crate::dump::ScrollCursor::LastSeen(PlanPointId::Number(99)));
    cp.written = 128;
    checkpoint::save(path.to_str().unwrap(), &cp).unwrap();
    let loaded = checkpoint::load(path.to_str().unwrap())
        .unwrap()
        .expect("loaded");
    assert_eq!(loaded, cp);
    checkpoint::compatible(&loaded, &opts).unwrap();

    let mut other = opts.clone();
    other.shard_number = Some(12);
    let err = checkpoint::compatible(&loaded, &other).unwrap_err();
    assert!(err.to_string().contains("do not match"));

    checkpoint::remove(path.to_str().unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn default_checkpoint_path_includes_cluster_identity() {
    let r = EndpointId::remote;
    let path =
        checkpoint::default_path(&r("http://old:6333"), "docs", &r("http://new:6334"), "docs");
    assert!(
        path.starts_with(".qql-migrate/http___old_6333__docs__http___new_6334__docs__"),
        "{path}"
    );
    assert!(path.ends_with(".json"), "{path}");
    let other = checkpoint::default_path(
        &r("http://staging:6333"),
        "docs",
        &r("http://prod:6334"),
        "docs",
    );
    assert_ne!(path, other);
    let slashed = checkpoint::default_path(
        &r("http://old:6333/"),
        "docs",
        &r("http://new:6334/"),
        "docs",
    );
    assert_eq!(path, slashed, "trailing slashes map to the same file");
}

#[test]
fn default_checkpoint_path_disambiguates_sanitize_collisions() {
    let r = EndpointId::remote;
    let a = checkpoint::default_path(&r("http://old:6333"), "docs", &r("http://new:6334"), "docs");
    let b = checkpoint::default_path(&r("http://old/6333"), "docs", &r("http://new/6334"), "docs");
    assert_ne!(a, b, "inputs that sanitize identically must still differ");
}

#[test]
fn checkpoint_urls_ignore_trailing_slash_and_host_case() {
    let opts = base_opts();
    let mut cp = Checkpoint::new(&opts, 1);
    let mut slashed = opts.clone();
    slashed.source = EndpointId::remote("http://localhost:6333/");
    slashed.target = EndpointId::remote("HTTP://LOCALHOST:6333");
    checkpoint::compatible(&cp, &slashed)
        .expect("same endpoints with slash/case differences resume");
    cp.source = EndpointId::remote("http://other:6333");
    checkpoint::compatible(&cp, &opts).expect_err("different host must not resume");
}

#[test]
fn split_by_fixed_shard_key() {
    let mut opts = base_opts();
    opts.shard_key = Some("acme".into());
    let records = vec![
        json!({"id": 1, "tenant_id": "x"}),
        json!({"id": 2, "tenant_id": "y"}),
    ];
    let (groups, skipped) = split_by_shard(records, &opts).unwrap();
    assert_eq!(skipped, 0);
    assert_eq!(groups.len(), 1);
    assert_eq!(
        groups[0].shard_key.as_ref().and_then(|k| k.as_keyword()),
        Some("acme")
    );
    assert_eq!(groups[0].rows.len(), 2);
}

#[test]
fn split_by_payload_field() {
    let mut opts = base_opts();
    opts.shard_key_field = Some("tenant_id".into());
    let records = vec![
        json!({"id": 1, "tenant_id": "acme"}),
        json!({"id": 2, "tenant_id": "globex"}),
        json!({"id": 3, "tenant_id": "acme"}),
    ];
    let (mut groups, skipped) = split_by_shard(records, &opts).unwrap();
    assert_eq!(skipped, 0);
    groups.sort_by_key(|g| g.shard_key.as_ref().map(|k| k.to_string()));
    assert_eq!(groups.len(), 2);
    assert_eq!(
        groups[0].shard_key.as_ref().and_then(|k| k.as_keyword()),
        Some("acme")
    );
    assert_eq!(groups[0].rows.len(), 2);
    assert_eq!(
        groups[1].shard_key.as_ref().and_then(|k| k.as_keyword()),
        Some("globex")
    );
}

#[test]
fn split_by_payload_field_rejects_missing() {
    let mut opts = base_opts();
    opts.shard_key_field = Some("tenant_id".into());
    let err = split_by_shard(vec![json!({"id": 1})], &opts).unwrap_err();
    assert!(err.to_string().contains("missing"));
}

#[test]
fn split_by_payload_field_with_packed_payload() {
    let mut opts = base_opts();
    opts.shard_key_field = Some("tenant_id".into());
    // Record 1 & 3 have $payload meta due to id/vector collisions
    let records = vec![
        json!({"id": 1, "$payload": {"tenant_id": "acme", "id": "sub_1"}}),
        json!({"id": 2, "tenant_id": "globex"}),
        json!({"id": 3, "$payload": {"tenant_id": "acme", "vector": "custom"}}),
    ];
    let (mut groups, skipped) = split_by_shard(records, &opts).unwrap();
    assert_eq!(skipped, 0);
    groups.sort_by_key(|g| g.shard_key.as_ref().map(|k| k.to_string()));
    assert_eq!(groups.len(), 2);
    assert_eq!(
        groups[0].shard_key.as_ref().and_then(|k| k.as_keyword()),
        Some("acme")
    );
    assert_eq!(groups[0].rows.len(), 2);
    assert_eq!(
        groups[1].shard_key.as_ref().and_then(|k| k.as_keyword()),
        Some("globex")
    );
    assert_eq!(groups[1].rows.len(), 1);
}

#[test]
fn split_by_payload_field_targeting_payload_id() {
    let mut opts = base_opts();
    opts.shard_key_field = Some("id".into());

    // Record with colliding payload 'id' must route by the payload id, not the point id
    let records = vec![json!({"id": 1, "$payload": {"id": "tenant_from_payload"}})];
    let (groups, skipped) = split_by_shard(records, &opts).unwrap();
    assert_eq!(skipped, 0);
    assert_eq!(
        groups[0].shard_key.as_ref().and_then(|k| k.as_keyword()),
        Some("tenant_from_payload")
    );

    // Flat record without payload 'id' must fail as missing, never fall back to point id
    let flat_records = vec![json!({"id": 2, "title": "flat"})];
    let err = split_by_shard(flat_records, &opts).unwrap_err();
    assert!(err.to_string().contains("missing"));
}

#[test]
fn fingerprint_ignores_workers_and_batch() {
    let a = base_opts();
    let mut b = base_opts();
    b.workers = 8;
    b.batch_size = 64;
    b.wait = false;
    b.verify = false;
    b.checkpoint_path = ".qql-migrate/other.json".into();
    b.cutover_alias = Some("docs".into());
    assert_eq!(a.fingerprint(), b.fingerprint());
    b.quantize = Some(QuantizeSpec::new(QuantizeKind::Scalar));
    assert_ne!(a.fingerprint(), b.fingerprint());
}

#[test]
fn fingerprint_gates_schema_affecting_options_only() {
    let a = base_opts();
    for mutate in [
        (|o: &mut MigrateOptions| o.shard_number = Some(12)) as fn(&mut MigrateOptions),
        (|o: &mut MigrateOptions| o.where_clause = Some("city = 'x'".into())),
        (|o: &mut MigrateOptions| o.fast_bulk = false),
        (|o: &mut MigrateOptions| o.bulk_indexing_threshold = 1),
        (|o: &mut MigrateOptions| o.recreate = true),
        (|o: &mut MigrateOptions| o.target = EndpointId::remote("http://other:6333")),
        (|o: &mut MigrateOptions| {
            let mut spec = QuantizeSpec::new(QuantizeKind::Product);
            spec.compression = super::options::ProductCompression::X32;
            o.quantize = Some(spec);
        }),
    ] {
        let mut b = base_opts();
        mutate(&mut b);
        assert_ne!(a.fingerprint(), b.fingerprint());
    }
    let loaded = Checkpoint::new(&a, 1);
    let mut cutover_changed = base_opts();
    cutover_changed.cutover_alias = Some("docs".into());
    checkpoint::compatible(&loaded, &cutover_changed)
        .expect("cutover change must not break resume");
}

#[test]
fn numeric_payload_stays_numeric_shard_key() {
    let mut opts = base_opts();
    opts.shard_key_field = Some("tenant_id".into());
    let records = vec![json!({"id": 1, "tenant_id": 101})];
    let (groups, _) = split_by_shard(records, &opts).unwrap();
    assert!(matches!(
        groups[0].shard_key,
        Some(qql_core::ast::ShardKey::Number(101))
    ));
}

#[test]
fn missing_shard_key_skip_does_not_abort() {
    let mut opts = base_opts();
    opts.shard_key_field = Some("tenant_id".into());
    opts.missing_shard_key = MissingShardKey::Skip;
    let (groups, skipped) = split_by_shard(vec![json!({"id": 1})], &opts).unwrap();
    assert_eq!(skipped, 1);
    assert!(groups.is_empty());
}

#[test]
fn window_totals_sum_every_page() {
    let (written, skipped, batches) =
        super::pipeline::window_totals_for_test(&[128, 128, 64], &[0, 1, 0]);
    assert_eq!(written, 320);
    assert_eq!(skipped, 1);
    assert_eq!(batches, 3);
}

#[tokio::test]
async fn batch_size_one_scroll_streams_all_points_and_counts_collisions() {
    use crate::dump::scroll_fake::FakeScrollOps;

    // Three points at batch_size == 1: the inclusive-offset repeat must not
    // end the stream early. The middle point's payload `id` collides with the
    // point-object slot, so it is preserved under $payload and migrated without data loss.
    let points = vec![
        json!({"id": 1, "payload": {"city": "berlin"}}),
        json!({"id": 2, "payload": {"id": "external-2"}}),
        json!({"id": 3, "payload": {"city": "paris"}}),
    ];
    let ops = FakeScrollOps::new(points);
    let mut pages = crate::dump::ScrollPages::new(&ops, "docs", 1);
    let (written, skipped, batches) = super::pipeline::fill_window_totals_for_test(&mut pages, 2)
        .await
        .expect("window");
    assert_eq!((written, skipped, batches), (2, 0, 2));
    let (written, _, batches) = super::pipeline::fill_window_totals_for_test(&mut pages, 2)
        .await
        .expect("window");
    assert_eq!(
        (written, batches),
        (1, 1),
        "the last point arrives in the next window"
    );
    // First fetch is exactly batch_size; after a last-seen cursor one extra
    // point covers the inclusive-offset repeat.
    assert_eq!(*ops.limits.lock().expect("limits"), vec![1, 2, 2, 2]);
}

#[test]
fn tenant_index_is_promoted_in_plan() {
    let info = sample_info();
    let mut opts = base_opts();
    opts.shard_key_field = Some("tenant_id".into());
    let plan = build_plan(&info, &opts).expect("plan");
    assert!(
        plan.indexes
            .iter()
            .any(|s| s.statement.contains("tenant_id") && s.statement.contains("is_tenant = true")),
        "{:?}",
        plan.indexes
    );
}

#[test]
fn numeric_shard_upsert_parses() {
    qql_core::parser::Parser::parse("UPSERT INTO docs VALUES :rows SHARD 101 WAIT true;")
        .expect("numeric SHARD on UPSERT");
    qql_core::parser::Parser::parse("CREATE SHARD KEY 101 ON COLLECTION docs;")
        .expect("numeric CREATE SHARD KEY");
}

#[test]
fn missing_policy_parse() {
    assert_eq!(
        MissingShardKey::parse("skip").unwrap(),
        MissingShardKey::Skip
    );
    assert!(matches!(
        MissingShardKey::parse("default=101").unwrap(),
        MissingShardKey::Default(qql_core::ast::ShardKey::Number(101))
    ));
}

#[test]
fn standalone_create_shard_key_is_unsupported_not_exists() {
    assert!(super::schema::shard_key_backend_unsupported(
        "Operation is not implemented or not supported: Qdrant is running in standalone mode"
    ));
    assert!(super::schema::shard_key_backend_unsupported(
        "Qdrant is running in standalone mode"
    ));
    assert!(!super::schema::shard_key_backend_unsupported(
        "shard key 'acme' already exists"
    ));
    let mapped = super::schema::map_shard_key_error(
        "gRPC create_shard_key: code: 'Operation is not implemented or not supported'",
    );
    assert!(mapped.contains("distributed mode"), "{mapped}");
}

#[test]
fn custom_sharding_probe_sql_parses() {
    qql_core::parser::Parser::parse("CREATE SHARD KEY '__qql_migrate_probe__' ON COLLECTION docs;")
        .expect("probe CREATE SHARD KEY");
    qql_core::parser::Parser::parse("DROP SHARD KEY '__qql_migrate_probe__' ON COLLECTION docs;")
        .expect("probe DROP SHARD KEY");
}

#[test]
fn json_to_shard_key_keyword_and_number() {
    use super::discover::json_to_shard_key;
    assert_eq!(
        json_to_shard_key(&json!("acme")),
        Some(qql_core::ast::ShardKey::Keyword("acme".into()))
    );
    assert_eq!(
        json_to_shard_key(&json!(101)),
        Some(qql_core::ast::ShardKey::Number(101))
    );
    assert_eq!(
        json_to_shard_key(&json!(0)),
        Some(qql_core::ast::ShardKey::Number(0)),
        "zero is a valid non-negative shard key"
    );
    assert_eq!(json_to_shard_key(&json!("")), None);
    assert_eq!(json_to_shard_key(&json!(-1)), None);
    assert_eq!(json_to_shard_key(&json!(1.5)), None, "floats are ignored");
    assert_eq!(json_to_shard_key(&json!(true)), None, "bools are ignored");
    assert_eq!(json_to_shard_key(&json!(null)), None, "nulls are ignored");
}

#[test]
fn facet_bool_and_negative_values_are_not_shard_keys() {
    use super::discover::facet_value_to_shard_key;
    assert!(facet_value_to_shard_key(&qql::PlanFacetValue::Bool(true)).is_none());
    assert!(facet_value_to_shard_key(&qql::PlanFacetValue::Integer(-1)).is_none());
    assert!(facet_value_to_shard_key(&qql::PlanFacetValue::Keyword(String::new())).is_none());
    assert_eq!(
        facet_value_to_shard_key(&qql::PlanFacetValue::Integer(0)),
        Some(qql_core::ast::ShardKey::Number(0))
    );
}

#[test]
fn merge_shard_key_statements_dedups_and_appends() {
    use super::discover::{create_shard_key_sql, merge_shard_key_statements};
    let acme = qql_core::ast::ShardKey::Keyword("acme".into());
    let globex = qql_core::ast::ShardKey::Keyword("globex".into());
    let existing = vec![create_shard_key_sql("docs", &acme)];
    let merged = merge_shard_key_statements(existing, "docs", &[acme.clone(), globex.clone()]);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0], create_shard_key_sql("docs", &acme));
    assert_eq!(merged[1], create_shard_key_sql("docs", &globex));
}

#[test]
fn shard_cache_key_is_stable_per_key() {
    use super::pipeline::shard_cache_key;
    let acme = qql_core::ast::ShardKey::Keyword("acme".into());
    assert_eq!(shard_cache_key(Some(&acme)), "k:acme");
    assert_eq!(
        shard_cache_key(Some(&qql_core::ast::ShardKey::Number(101))),
        "n:101"
    );
    assert_ne!(
        shard_cache_key(Some(&acme)),
        shard_cache_key(Some(&qql_core::ast::ShardKey::Number(101)))
    );
    assert_eq!(shard_cache_key(None), String::new());
}

#[test]
fn batch_delay_is_tuning_not_identity() {
    let a = base_opts();
    let mut b = base_opts();
    b.batch_delay_ms = 250;
    assert_eq!(a.fingerprint(), b.fingerprint());
    assert_eq!(base_opts().batch_delay_ms, 0);
}

#[test]
fn max_rps_is_tuning_not_identity() {
    let a = base_opts();
    let mut b = base_opts();
    b.max_rps = 500;
    assert_eq!(a.fingerprint(), b.fingerprint());
    assert_eq!(base_opts().max_rps, 0);
}

#[test]
fn combined_ingest_restore_error_keeps_both_causes() {
    let msg = super::combine_ingest_restore_errors(
        &"migration interrupted (Ctrl+C); optimizer threshold will be restored; resume with the same command",
        &"connection refused",
    );
    assert!(msg.contains("migration interrupted"), "{msg}");
    assert!(msg.contains("optimizer restore also failed"), "{msg}");
    assert!(msg.contains("connection refused"), "{msg}");
}

#[test]
fn create_shard_key_sql_parses_keyword_and_number() {
    let k = super::discover::create_shard_key_sql(
        "docs",
        &qql_core::ast::ShardKey::Keyword("acme".into()),
    );
    qql_core::parser::Parser::parse(&format!("{k};")).expect("keyword CREATE SHARD KEY");
    let n = super::discover::create_shard_key_sql("docs", &qql_core::ast::ShardKey::Number(101));
    qql_core::parser::Parser::parse(&format!("{n};")).expect("numeric CREATE SHARD KEY");
}

#[test]
fn facet_discovery_sql_parses() {
    qql_core::parser::Parser::parse("FACET tenant FROM docs LIMIT 10000 EXACT true;")
        .expect("FACET discovery");
    qql_core::parser::Parser::parse(
        "FACET tenant FROM docs WHERE city = 'berlin' LIMIT 10000 EXACT true;",
    )
    .expect("FACET discovery with WHERE");
}

/// Edge → edge migration is rejected before any executor is built; every
/// remote/edge combination stays valid.
#[test]
fn edge_to_edge_migration_fails_closed() {
    assert!(validate_endpoints(false, false).is_ok());
    assert!(
        validate_endpoints(true, false).is_ok(),
        "edge → remote publish"
    );
    assert!(
        validate_endpoints(false, true).is_ok(),
        "remote → edge seed"
    );

    let error = validate_endpoints(true, true).expect_err("edge → edge must fail closed");
    assert!(
        error.contains("edge → edge migration is not supported"),
        "{error}"
    );
    assert!(error.contains("qql edge bootstrap"), "{error}");
    assert!(error.contains("--target-url"), "{error}");
}

// ── PR: migrate safety and correctness ─────────────────────────────

fn temp_checkpoint(tag: &str) -> String {
    let dir = std::env::temp_dir().join(format!(
        "qql-migrate-{tag}-{}-{}",
        std::process::id(),
        crate::migrate::tests::unique()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir.join("cp.json").to_string_lossy().into_owned()
}

pub(super) fn unique() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn mem_points(n: u64) -> Vec<serde_json::Value> {
    (1..=n)
        .map(|id| json!({"id": id, "vector": {"dense": [0.1, 0.2, 0.3, 0.4]}, "payload": {"city": "berlin", "n": id}}))
        .collect()
}

fn e2e_opts(tag: &str) -> MigrateOptions {
    let mut opts = base_opts();
    opts.checkpoint_path = temp_checkpoint(tag);
    opts.batch_size = 2;
    opts.workers = 1;
    opts
}

#[test]
fn no_verify_with_drop_source_after_cutover_is_rejected() {
    let mut opts = base_opts();
    opts.cutover_alias = Some("docs".into());
    opts.drop_source_after_cutover = true;
    opts.verify = false;
    let err = super::validate_options(&opts).expect_err("data-loss combination");
    assert!(err.to_string().contains("--no-verify"), "{err}");
    opts.verify = true;
    super::validate_options(&opts).expect("verified drop is allowed");
}

#[test]
fn edge_source_and_remote_target_are_distinct_backends() {
    let mut opts = base_opts();
    opts.target_collection = opts.source_collection.clone();
    super::validate_options(&opts).expect_err("same remote cluster + same name must fail");

    opts.source = EndpointId::edge("/tmp/qql-edge-data-does-not-exist");
    assert!(!opts.same_backend());
    super::validate_options(&opts).expect("edge → remote with the same name is allowed");

    let edge_to_remote = checkpoint::default_path(&opts.source, "docs", &opts.target, "docs");
    let remote_to_remote = checkpoint::default_path(&opts.target, "docs", &opts.target, "docs");
    assert_ne!(edge_to_remote, remote_to_remote);
    assert!(edge_to_remote.contains("edge_"), "{edge_to_remote}");

    // Reverse direction: remote → edge.
    let mut reverse = base_opts();
    reverse.target_collection = reverse.source_collection.clone();
    reverse.target = EndpointId::edge("/tmp/qql-edge-data-does-not-exist");
    super::validate_options(&reverse).expect("remote → edge with the same name is allowed");
    assert_ne!(opts.fingerprint(), reverse.fingerprint());
}

#[test]
fn expected_target_count_subtracts_skipped_points() {
    assert_eq!(super::verify::expected_target_count(10, 3), 7);
    assert_eq!(super::verify::expected_target_count(2, 5), 0);
}

#[tokio::test]
async fn verify_counts_accounts_for_skipped_points() {
    let ops = super::mem_fake::MemOps::default();
    ops.seed("docs_v2", sample_info(), mem_points(2));
    let target = ops.executor();
    let opts = base_opts();
    // 3 source points, 1 skipped by --on-missing-shard-key skip → 2 expected.
    let count = super::verify::verify_counts(&target, &opts, 3, 1)
        .await
        .expect("skip-aware verify passes");
    assert_eq!(count, 2);
    let err = super::verify::verify_counts(&target, &opts, 3, 0)
        .await
        .expect_err("unskipped mismatch still fails");
    assert!(err.to_string().contains("expected 3"), "{err}");
}

#[tokio::test]
async fn non_empty_target_requires_recreate_or_resume() {
    let ops = super::mem_fake::MemOps::default();
    ops.seed("docs", sample_info(), mem_points(3));
    ops.seed(
        "docs_v2",
        sample_info(),
        vec![json!({"id": 99, "vector": {"dense": [0.0, 0.0, 0.0, 1.0]}})],
    );
    let exec = ops.executor();

    let opts = e2e_opts("nonempty");
    let err = super::migrate_collection(&exec, &exec, opts.clone(), None)
        .await
        .expect_err("silent merge into a non-empty target must be refused");
    assert!(
        err.to_string().contains("already contains 1 points"),
        "{err}"
    );
    assert_eq!(
        ops.state().collections["docs_v2"].points.len(),
        1,
        "target untouched"
    );

    let mut recreate = e2e_opts("nonempty-recreate");
    recreate.recreate = true;
    let stats = super::migrate_collection(&exec, &exec, recreate, None)
        .await
        .expect("--recreate replaces the target");
    assert!(stats.verified);
    assert_eq!(stats.target_count, Some(3));
    assert!(!ops.state().collections["docs_v2"].points.contains_key(&99));
}

#[test]
fn index_apply_rule_matches_plan_tenant_upgrade() {
    use super::options::PlannedIndex;
    use super::schema::index_needs_apply;
    let tenant = PlannedIndex {
        field: "tenant_id".into(),
        statement:
            "CREATE INDEX ON COLLECTION docs FOR tenant_id TYPE keyword WITH (is_tenant = true)"
                .into(),
        tenant: true,
    };
    let plain = PlannedIndex {
        field: "city".into(),
        statement: "CREATE INDEX ON COLLECTION docs FOR city TYPE keyword".into(),
        tenant: false,
    };
    assert!(index_needs_apply(&tenant, None));
    assert!(
        index_needs_apply(&tenant, Some(false)),
        "keyword → tenant upgrade runs"
    );
    assert!(!index_needs_apply(&tenant, Some(true)));
    assert!(index_needs_apply(&plain, None));
    assert!(!index_needs_apply(&plain, Some(false)));
    assert!(!index_needs_apply(&plain, Some(true)));
}

#[test]
fn tenant_promotion_flips_explicit_false() {
    let mut info = sample_info();
    info.schema.payload_indexes[0].field = "tenant_id".into();
    info.schema.payload_indexes[0].is_tenant = Some(false);
    let mut opts = base_opts();
    opts.shard_key_field = Some("tenant_id".into());
    let plan = build_plan(&info, &opts).expect("plan");
    let idx = &plan.indexes[0];
    assert!(idx.tenant);
    assert!(
        idx.statement.contains("is_tenant = true"),
        "{}",
        idx.statement
    );
    assert!(
        !idx.statement.contains("is_tenant = false"),
        "{}",
        idx.statement
    );
    qql_core::parser::Parser::parse(&format!("{idx};")).expect("promoted index parses");
}

#[tokio::test]
async fn dry_run_plan_is_exactly_what_prepare_applies() {
    let ops = super::mem_fake::MemOps::default();
    ops.seed("docs", sample_info(), mem_points(3));
    let exec = ops.executor();

    let mut dry = e2e_opts("dryrun");
    dry.dry_run = true;
    dry.shard_key_field = None;
    let planned = super::migrate_collection(&exec, &exec, dry.clone(), None)
        .await
        .expect("dry run")
        .plan;
    assert!(ops.state().ddl.is_empty(), "dry run must not write");

    let mut real = dry;
    real.dry_run = false;
    let stats = super::migrate_collection(&exec, &exec, real, None)
        .await
        .expect("migrate");
    assert_eq!(stats.plan, planned, "dry-run plan == applied plan");
    let applied: Vec<String> = ops
        .state()
        .ddl
        .iter()
        .filter_map(|d| d.strip_prefix("index:").map(str::to_string))
        .collect();
    let planned_fields: Vec<String> = planned.indexes.iter().map(|i| i.field.clone()).collect();
    assert_eq!(applied, planned_fields);
}

#[test]
fn checkpoint_v2_fingerprint_is_canonical_json() {
    let opts = base_opts();
    let fp: serde_json::Value =
        serde_json::from_str(&opts.fingerprint()).expect("fingerprint is JSON");
    assert_eq!(fp["source"]["remote"], "http://localhost:6333");
    assert_eq!(fp["target_collection"], "docs_v2");
    let mut cased = opts.clone();
    cased.where_clause = Some("WHERE city = 'berlin'".into());
    let mut bare = opts.clone();
    bare.where_clause = Some("city = 'berlin'".into());
    assert_eq!(
        cased.fingerprint(),
        bare.fingerprint(),
        "WHERE keyword is not identity"
    );
    let cp = Checkpoint::new(&opts, 1);
    assert_eq!(cp.version, checkpoint::CHECKPOINT_VERSION);
}

#[test]
fn v1_checkpoint_is_refused_with_restart_hint() {
    let path = temp_checkpoint("v1");
    std::fs::write(&path, r#"{"version":1,"source_collection":"docs"}"#).expect("write");
    let err = checkpoint::load(&path).expect_err("v1 must be refused");
    assert!(err.to_string().contains("--restart"), "{err}");
}

#[test]
fn checkpoint_save_leaves_no_tmp_behind() {
    let path = temp_checkpoint("atomic");
    let cp = Checkpoint::new(&base_opts(), 1);
    checkpoint::save(&path, &cp).expect("save");
    assert!(
        !std::path::Path::new(&path)
            .with_extension("json.tmp")
            .exists()
    );
    assert_eq!(checkpoint::load(&path).expect("load"), Some(cp));
}

#[tokio::test]
async fn resume_does_not_reupsert_or_double_count_last_seen_point() {
    let ops = super::mem_fake::MemOps::default();
    ops.seed("docs", sample_info(), mem_points(5));
    ops.state().fail_upsert_after = Some(1);
    let exec = ops.executor();

    let opts = e2e_opts("resume");
    super::migrate_collection(&exec, &exec, opts.clone(), None)
        .await
        .expect_err("injected crash after the first window");
    let saved = checkpoint::load(&opts.checkpoint_path)
        .expect("load")
        .expect("checkpoint kept");
    assert_eq!(saved.written, 2);
    assert_eq!(
        saved.cursor,
        Some(crate::dump::ScrollCursor::LastSeen(PlanPointId::Number(2)))
    );

    ops.state().fail_upsert_after = None;
    let stats = super::migrate_collection(&exec, &exec, opts.clone(), None)
        .await
        .expect("resume");
    assert!(stats.resumed);
    assert!(stats.verified);
    assert_eq!(stats.written, 5, "written must equal source points exactly");
    let state = ops.state();
    let target = &state.collections["docs_v2"];
    assert_eq!(target.points.len(), 5);
    assert!(
        target.upserts.values().all(|n| *n == 1),
        "no point is upserted twice: {:?}",
        target.upserts
    );
}

#[test]
fn where_predicate_strips_whole_keyword_case_insensitively() {
    assert_eq!(where_predicate("  WHERE city = 'x' "), "city = 'x'");
    assert_eq!(where_predicate("where city = 'x'"), "city = 'x'");
    assert_eq!(where_predicate("Where(city = 'x')"), "(city = 'x')");
    assert_eq!(where_predicate("whereabouts = 'x'"), "whereabouts = 'x'");
    assert_eq!(where_predicate("WHERE"), "");
    parse_where_filter("docs", "Where city = 'berlin'").expect("mixed-case WHERE parses");
    parse_where_filter("docs", "WHERE  ").expect_err("empty WHERE is rejected");
}

#[test]
fn typed_error_classification_prefers_codes_and_status() {
    use super::errors::{Class, classify};
    use qql_core::error::QqlError;
    let not_found: Box<dyn std::error::Error> =
        QqlError::backend("QQL-BACKEND-HTTP", "opaque", None)
            .with_status(404)
            .into();
    assert_eq!(classify(not_found.as_ref()), Class::NotFound);
    let conflict: Box<dyn std::error::Error> =
        QqlError::backend("QQL-BACKEND-HTTP", "opaque", None)
            .with_status(409)
            .into();
    assert_eq!(classify(conflict.as_ref()), Class::AlreadyExists);
    let untyped: Box<dyn std::error::Error> = "Shard key 'a' already exists".into();
    assert_eq!(classify(untyped.as_ref()), Class::AlreadyExists);
    let missing_index: Box<dyn std::error::Error> =
        "Bad request: Index required but not found for \"city\"".into();
    assert_eq!(classify(missing_index.as_ref()), Class::MissingIndex);
    let other: Box<dyn std::error::Error> =
        QqlError::backend("QQL-BACKEND-AUTH", "forbidden", None)
            .with_status(403)
            .into();
    assert_eq!(classify(other.as_ref()), Class::Other);
}
