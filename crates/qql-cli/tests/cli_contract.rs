//! Process-boundary contract for the CLI cleanup: exit codes (1 runtime,
//! 2 usage), the `--json` error envelope, `explain` / `check` input shapes,
//! `fmt --write` with stdin, and `convert --out` / `--check`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "qql-cli-contract-{tag}-{nanos}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

/// Run `qql` with an isolated HOME, no inherited Qdrant/embedder env, and
/// optional stdin.
fn qql_in(args: &[&str], home: &Path, stdin: Option<&str>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_qql"));
    cmd.args(args)
        .env("HOME", home)
        .env_remove("QDRANT_URL")
        .env_remove("QDRANT_API_KEY")
        .env_remove("EMBED_URL")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn qql");
    {
        let mut pipe = child.stdin.take().expect("stdin");
        if let Some(input) = stdin {
            pipe.write_all(input.as_bytes()).expect("write stdin");
        }
    }
    child.wait_with_output().expect("run qql")
}

fn qql(args: &[&str], home: &Path) -> Output {
    qql_in(args, home, None)
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Stdout must be exactly one JSON document.
fn json_doc(out: &Output) -> serde_json::Value {
    serde_json::from_str(stdout(out).trim()).unwrap_or_else(|e| {
        panic!(
            "stdout is not one JSON document ({e}):\n{}\nstderr: {}",
            stdout(out),
            stderr(out)
        )
    })
}

#[test]
fn usage_errors_exit_2_with_json_envelope() {
    let home = temp_dir("usage");
    // Malformed --param fails before any backend is touched.
    let out = qql(
        &["run", "SHOW COLLECTIONS;", "-p", "novalue", "--json"],
        &home,
    );
    assert_eq!(out.status.code(), Some(2), "stderr: {}", stderr(&out));
    let doc = json_doc(&out);
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["error"]["kind"], "usage");
    assert_eq!(doc["error"]["exit_code"], 2);
    assert!(
        doc["error"]["message"]
            .as_str()
            .unwrap()
            .contains("key=value")
    );

    // Text mode keeps the plain `Error:` line on stderr, same exit code.
    let out = qql(&["run", "SHOW COLLECTIONS;", "-p", "novalue"], &home);
    assert_eq!(out.status.code(), Some(2));
    assert!(stdout(&out).is_empty());
    assert!(stderr(&out).starts_with("Error: "), "{}", stderr(&out));

    // Clap argument errors become the envelope too when --json is present.
    let out = qql(&["explain", "--json"], &home);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json_doc(&out)["error"]["kind"], "usage");
}

#[test]
fn runtime_errors_exit_1_with_json_envelope_and_code() {
    let home = temp_dir("runtime");
    let out = qql(&["explain", "NOT A STATEMENT", "--json"], &home);
    assert_eq!(out.status.code(), Some(1), "stderr: {}", stderr(&out));
    let doc = json_doc(&out);
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["error"]["kind"], "runtime");
    assert!(
        doc["error"]["code"]
            .as_str()
            .is_some_and(|c| c.starts_with("QQL-")),
        "{doc}"
    );
}

#[test]
fn explain_accepts_file_stdin_and_multi_statement_source() {
    let home = temp_dir("explain");
    let dir = temp_dir("explain-src");
    let file = dir.join("two.qql");
    std::fs::write(
        &file,
        "QUERY [0.1] FROM docs LIMIT 1;\nSCROLL FROM docs LIMIT 2;\n",
    )
    .unwrap();
    let out = qql(&["explain", file.to_str().unwrap()], &home);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert!(stdout(&out).contains("Statement 2"), "{}", stdout(&out));

    let out = qql_in(&["explain", "-"], &home, Some("SCROLL FROM docs LIMIT 2;"));
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert!(stdout(&out).contains("SCROLL"), "{}", stdout(&out));
    assert!(
        !stdout(&out).contains("Statement 1"),
        "single statement: one tree"
    );

    // A ';' inside a string literal is not a statement separator.
    let out = qql(
        &[
            "explain",
            "SCROLL FROM docs WHERE title = 'a;b' LIMIT 2",
            "--json",
        ],
        &home,
    );
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(json_doc(&out)["ok"], true);

    // A path-shaped argument that does not exist is a usage error, not QQL.
    let out = qql(&["explain", "missing/query.qql"], &home);
    assert_eq!(out.status.code(), Some(2), "stderr: {}", stderr(&out));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_is_a_subcommand_and_reports_one_json_document() {
    let home = temp_dir("check");
    // Unreachable backend: the stage report is the only JSON on stdout.
    let out = qql(
        &[
            "--url",
            "http://127.0.0.1:9",
            "check",
            "QUERY [0.1] FROM docs LIMIT 1;",
            "--json",
        ],
        &home,
    );
    assert_eq!(out.status.code(), Some(1), "stderr: {}", stderr(&out));
    let doc = json_doc(&out);
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["operation"], "check");
    let stages = doc["stages"].as_array().expect("stages");
    assert_eq!(stages[0]["stage"], "format");
    assert_eq!(stages[0]["status"], "ok");
    assert!(
        stages
            .iter()
            .any(|s| s["stage"] == "doctor" && s["status"] == "fail")
    );
}

#[test]
fn fmt_write_rejects_stdin_and_writes_files_atomically() {
    let home = temp_dir("fmt");
    let out = qql_in(
        &["fmt", "--write"],
        &home,
        Some("query [0.1] from docs limit 1;"),
    );
    assert_eq!(out.status.code(), Some(2), "stderr: {}", stderr(&out));
    assert!(stdout(&out).is_empty(), "nothing printed: {}", stdout(&out));
    assert!(stderr(&out).contains("--write"), "{}", stderr(&out));
    let out = qql_in(
        &["fmt", "-", "--write"],
        &home,
        Some("query [0.1] from docs limit 1;"),
    );
    assert_eq!(out.status.code(), Some(2));

    let dir = temp_dir("fmt-src");
    let file = dir.join("q.qql");
    std::fs::write(&file, "query [0.1] from docs limit 1;\n").unwrap();
    let out = qql(&["fmt", "--write", file.to_str().unwrap()], &home);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "QUERY [0.1] FROM docs LIMIT 1;\n"
    );
    let entries: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name())
        .collect();
    assert_eq!(entries.len(), 1, "no temp files left behind: {entries:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn convert_out_and_check() {
    let home = temp_dir("convert");
    let dir = temp_dir("convert-src");
    let input = dir.join("capture.jsonl");
    std::fs::write(
        &input,
        r#"{"method":"POST","path":"/collections/docs/points/search","body":{"vector":[0.1],"limit":2}}"#,
    )
    .unwrap();
    let qql_file = dir.join("capture.qql");
    let input_s = input.to_str().unwrap();
    let qql_s = qql_file.to_str().unwrap();

    let out = qql(&["convert", input_s, "--out", qql_s], &home);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert!(stdout(&out).is_empty());
    assert_eq!(
        std::fs::read_to_string(&qql_file).unwrap(),
        "QUERY [0.1] FROM docs LIMIT 2;\n"
    );

    // Fresh output: --check passes and writes nothing.
    let out = qql(&["convert", input_s, "--out", qql_s, "--check"], &home);
    assert!(out.status.success(), "stderr: {}", stderr(&out));

    // Stale output: --check fails with exit 1 and leaves the file alone.
    std::fs::write(&qql_file, "-- stale\n").unwrap();
    let out = qql(&["convert", input_s, "--out", qql_s, "--check"], &home);
    assert_eq!(out.status.code(), Some(1), "stderr: {}", stderr(&out));
    assert!(stderr(&out).contains("out of date"), "{}", stderr(&out));
    assert_eq!(std::fs::read_to_string(&qql_file).unwrap(), "-- stale\n");

    // --check alone validates without printing QQL.
    let out = qql(&["convert", input_s, "--check"], &home);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert!(stdout(&out).is_empty(), "{}", stdout(&out));
    let _ = std::fs::remove_dir_all(&dir);
}
