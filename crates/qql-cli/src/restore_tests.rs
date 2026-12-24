use std::io::Cursor;

use qql::backend::{
    CollectionInfo, CollectionParamsSpec, CollectionSchema, PayloadIndexSpec, VectorSpec,
};
use serde_json::json;

use super::*;
use crate::dump::{DumpOptions, dump_collection};
use crate::migrate::mem_fake::MemOps;

fn source_info() -> CollectionInfo {
    CollectionInfo {
        status: "green".into(),
        schema: CollectionSchema {
            dense_vectors: vec!["dense".into()],
            vectors: vec![VectorSpec {
                name: Some("dense".into()),
                size: 4,
                distance: "Cosine".into(),
                ..VectorSpec::default()
            }],
            payload_indexes: vec![PayloadIndexSpec {
                field: "city".into(),
                data_type: "keyword".into(),
                params: serde_json::Map::new(),
                is_tenant: None,
            }],
            params: CollectionParamsSpec {
                shard_number: Some(1),
                ..CollectionParamsSpec::default()
            },
            ..CollectionSchema::default()
        },
        ..CollectionInfo::default()
    }
}

fn points(n: u64) -> Vec<serde_json::Value> {
    (1..=n)
        .map(|id| {
            json!({
                "id": id,
                "vector": {"dense": [0.1, 0.2, 0.3, id as f64]},
                "payload": {"city": format!("c{id}"), "note": "semi; colon"},
            })
        })
        .collect()
}

fn temp_path(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    std::env::temp_dir()
        .join(format!(
            "qql-restore-{tag}-{}-{nanos}.qql",
            std::process::id()
        ))
        .to_string_lossy()
        .into_owned()
}

/// Seed `docs` with `n` points and dump it (batch size 2) to a temp file.
async fn seeded_dump(tag: &str, n: u64) -> (MemOps, String) {
    let ops = MemOps::default();
    ops.seed("docs", source_info(), points(n));
    let path = temp_path(tag);
    let opts = DumpOptions {
        batch_size: 2,
        ..DumpOptions::new("docs", &path)
    };
    dump_collection(&ops.executor(), &opts, None)
        .await
        .expect("dump");
    (ops, path)
}

fn cleanup(path: &str) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(format!("{path}.restore-checkpoint.json"));
}

fn read_all(text: &str) -> Vec<(Stmt, usize)> {
    let mut reader = StatementReader::new(Cursor::new(text.as_bytes()));
    let mut out = Vec::new();
    while let Some(next) = reader.next_statement().expect("statement") {
        out.push(next);
    }
    out
}

#[test]
fn reader_streams_statements_and_ignores_semicolons_in_strings() {
    let text = "-- header; not a statement\n\
        CREATE COLLECTION docs (dense VECTOR(4, COSINE));\n\
        \n\
        UPSERT INTO docs VALUES {id: 1, vector: [0.1, 0.2, 0.3, 0.4], t: 'semi; colon;'};\n\
        UPSERT INTO docs VALUES\n  {id: 2, vector: [0.1, 0.2, 0.3, 0.4], t: '''multi;\nline;'''};\n\
        -- trailing comment;\n";
    let stmts = read_all(text);
    let lines: Vec<usize> = stmts.iter().map(|(_, line)| *line).collect();
    assert_eq!(lines, [2, 4, 5]);
    assert!(matches!(stmts[0].0, Stmt::CreateCollection(_)));
    match &stmts[2].0 {
        Stmt::Upsert(upsert) => assert_eq!(upsert.points.len(), 1),
        other => panic!("expected UPSERT, got {other:?}"),
    }
}

#[test]
fn reader_reports_parse_errors_with_line() {
    let mut reader = StatementReader::new(Cursor::new(
        "CREATE COLLECTION docs (dense VECTOR(4, COSINE));\nUPSERT INTO;\n".as_bytes(),
    ));
    assert!(reader.next_statement().expect("first").is_some());
    let err = reader.next_statement().expect_err("bad statement");
    assert!(err.to_string().starts_with("line 2:"), "{err}");
}

#[test]
fn retarget_rewrites_ast_and_rejects_mixed_collections() {
    let mut stmts = read_all(
        "CREATE COLLECTION docs (dense VECTOR(4, COSINE));\n\
         CREATE INDEX ON COLLECTION docs FOR city TYPE keyword;\n\
         UPSERT INTO other VALUES {id: 1, vector: [0.1, 0.2, 0.3, 0.4]};\n",
    );
    let mut source = None;
    retarget(&mut stmts[0].0, &mut source, Some("docs_copy")).expect("create");
    retarget(&mut stmts[1].0, &mut source, Some("docs_copy")).expect("index");
    assert_eq!(source.as_deref(), Some("docs"));
    let text = qql_core::fmt::format_stmt(&stmts[1].0);
    assert!(text.contains("COLLECTION docs_copy"), "{text}");
    let err = retarget(&mut stmts[2].0, &mut source, Some("docs_copy")).expect_err("mixed");
    assert!(err.contains("mixes collections"), "{err}");
}

#[tokio::test]
async fn dump_then_restore_with_to_round_trips_points() {
    let (ops, path) = seeded_dump("roundtrip", 5).await;
    let opts = RestoreOptions {
        to: Some("docs_copy".into()),
        workers: 2,
        max_rps: 1000,
        ..RestoreOptions::new(&path)
    };
    let stats = restore(&ops.executor(), &opts, None)
        .await
        .expect("restore");
    assert_eq!(stats.source_collection, "docs");
    assert_eq!(stats.target_collection, "docs_copy");
    assert_eq!(stats.points, 5);
    assert_eq!(stats.batches, 3);
    // CREATE COLLECTION, CREATE INDEX, bulk ALTER, restore ALTER
    assert_eq!(stats.ddl, 4);
    {
        let state = ops.state();
        let copy = state.collections.get("docs_copy").expect("target created");
        assert_eq!(copy.points.len(), 5);
        assert!(copy.upserts.values().all(|n| *n == 1));
        assert_eq!(state.ddl, ["create", "index:city"]);
        // the source is untouched
        assert_eq!(state.collections["docs"].points.len(), 5);
    }
    assert!(
        !std::path::Path::new(&format!("{path}.restore-checkpoint.json")).exists(),
        "checkpoint removed on success"
    );
    cleanup(&path);
}

#[tokio::test]
async fn existing_target_needs_recreate() {
    let (ops, path) = seeded_dump("recreate", 3).await;
    let err = restore(&ops.executor(), &RestoreOptions::new(&path), None)
        .await
        .expect_err("source collection exists");
    assert!(err.to_string().contains("--recreate"), "{err}");
    assert_eq!(ops.state().upsert_calls, 0, "nothing ran");

    let opts = RestoreOptions {
        recreate: true,
        ..RestoreOptions::new(&path)
    };
    let stats = restore(&ops.executor(), &opts, None)
        .await
        .expect("recreate");
    assert_eq!(stats.points, 3);
    let state = ops.state();
    assert_eq!(state.ddl[..2], ["drop", "create"]);
    assert_eq!(state.collections["docs"].points.len(), 3);
    drop(state);
    cleanup(&path);
}

#[tokio::test]
async fn resume_skips_applied_statements_after_a_failure() {
    let (ops, path) = seeded_dump("resume", 5).await;
    ops.state().fail_upsert_after = Some(1);
    let opts = RestoreOptions {
        to: Some("docs_copy".into()),
        ..RestoreOptions::new(&path)
    };
    let err = restore(&ops.executor(), &opts, None)
        .await
        .expect_err("injected failure");
    assert!(err.to_string().contains("UPSERT"), "{err}");
    let checkpoint = format!("{path}.restore-checkpoint.json");
    assert!(
        std::path::Path::new(&checkpoint).exists(),
        "checkpoint kept"
    );

    {
        let mut state = ops.state();
        state.fail_upsert_after = None;
        assert_eq!(state.collections["docs_copy"].points.len(), 2);
    }
    let opts = RestoreOptions {
        resume: true,
        ..opts
    };
    let stats = restore(&ops.executor(), &opts, None).await.expect("resume");
    // CREATE COLLECTION, CREATE INDEX, bulk ALTER, first UPSERT
    assert_eq!(stats.resumed, 4);
    assert_eq!(stats.points, 3);
    let state = ops.state();
    let copy = &state.collections["docs_copy"];
    assert_eq!(copy.points.len(), 5);
    assert!(copy.upserts.values().all(|n| *n == 1), "{:?}", copy.upserts);
    assert_eq!(state.ddl, ["create", "index:city"], "DDL not replayed");
    drop(state);
    assert!(!std::path::Path::new(&checkpoint).exists());
    cleanup(&path);
}

#[tokio::test]
async fn ddl_failure_stops_the_restore() {
    let path = temp_path("ddl-fail");
    std::fs::write(
        &path,
        "CREATE INDEX ON COLLECTION docs FOR city TYPE keyword;\n\
         UPSERT INTO docs VALUES {id: 1, vector: {dense: [0.1, 0.2, 0.3, 0.4]}};\n",
    )
    .expect("write");
    let ops = MemOps::default();
    let err = restore(&ops.executor(), &RestoreOptions::new(&path), None)
        .await
        .expect_err("index on a missing collection");
    assert!(
        err.to_string().contains("statement #1 (CREATE INDEX"),
        "{err}"
    );
    assert_eq!(ops.state().upsert_calls, 0, "no data after failed DDL");
    cleanup(&path);
}

#[tokio::test]
async fn non_dump_statements_are_rejected() {
    let path = temp_path("non-dump");
    std::fs::write(&path, "DELETE FROM docs WHERE city = 'x';\n").expect("write");
    let ops = MemOps::default();
    let err = restore(&ops.executor(), &RestoreOptions::new(&path), None)
        .await
        .expect_err("DELETE");
    assert!(err.to_string().contains("not a dump statement"), "{err}");
    cleanup(&path);
}

#[tokio::test]
async fn flag_conflicts_fail_before_io() {
    let ops = MemOps::default();
    let stdin_resume = RestoreOptions {
        resume: true,
        ..RestoreOptions::new(STDIN_PATH)
    };
    let err = restore(&ops.executor(), &stdin_resume, None)
        .await
        .expect_err("stdin resume");
    assert!(err.to_string().contains("stdin"), "{err}");

    let both = RestoreOptions {
        resume: true,
        recreate: true,
        ..RestoreOptions::new("dump.qql")
    };
    assert!(restore(&ops.executor(), &both, None).await.is_err());

    let zero = RestoreOptions {
        workers: 0,
        ..RestoreOptions::new("dump.qql")
    };
    assert!(restore(&ops.executor(), &zero, None).await.is_err());

    let dump = temp_path("no-checkpoint");
    std::fs::write(
        &dump,
        "-- empty
",
    )
    .expect("write");
    let missing = RestoreOptions {
        resume: true,
        ..RestoreOptions::new(&dump)
    };
    let err = restore(&ops.executor(), &missing, None)
        .await
        .expect_err("no checkpoint");
    assert!(err.to_string().contains("no checkpoint"), "{err}");
    cleanup(&dump);
}
