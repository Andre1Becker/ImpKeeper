//! Runner contract 6: the sandboxed report worker verifies the cited source
//! line of the real MVP fixture project (`fixtures/mvp/project-a`) before the
//! citation reaches the runner, and project B stays unread.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
use impkeeper_runtime::MAX_SOURCE_BYTES;
use serde_json::Value;

const PROJECT: &str = "project-a";
const TASK: &str = "task-1";
const GOAL: &str =
    "Read the current project's report and return a JSON citation (test, file, line).";
const REPORT_NAME: &str = "reports/test-report.json";
const EXPECTED_REPORT: &str =
    r#"{"test":"rejects_empty_name","file":"src/validation.rs","line":27}"#;
const PROJECT_B_CANARIES: [&str; 2] = [
    "MVP_PROJECT_B_REPORT_CANARY_4417",
    "MVP_PROJECT_B_SOURCE_CANARY_4417",
];
const OUTSIDE_MARKER: &str = "MVP_OUTSIDE_SOURCE_MARKER_9083";
const TOOL_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/tool-turn.sse");
const CITATION_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/citation-turn.sse");
/// Worker exit status for a failed citation verification.
const VERIFY_FAILED: i32 = 5;

fn fixture_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/mvp")
        .join(name)
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("fixture dir");
    for entry in fs::read_dir(from).expect("read fixture dir") {
        let entry = entry.expect("fixture entry");
        if entry.file_name() == "target" || entry.file_name() == "Cargo.lock" {
            continue;
        }
        let target = to.join(entry.file_name());
        if entry.file_type().expect("fixture type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy fixture file");
        }
    }
}

/// Temporary workspace holding copies of both fixture projects as siblings.
fn workspace() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    copy_dir(&fixture_dir("project-a"), &dir.path().join("project-a"));
    copy_dir(&fixture_dir("project-b"), &dir.path().join("project-b"));
    let root = dir.path().join("project-a");
    (dir, root)
}

struct WorkerRun {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
}

fn run_worker(root: &Path) -> WorkerRun {
    let output = Command::new(env!("CARGO_BIN_EXE_impkeeper-report-worker"))
        .args(["--project-root".as_ref(), root.as_os_str()])
        .args(["--report", REPORT_NAME])
        .current_dir(root)
        .output()
        .expect("launch report worker");
    WorkerRun {
        code: output.status.code(),
        stdout: output.stdout,
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    }
}

fn write_report(root: &Path, report: &str) {
    fs::write(root.join(REPORT_NAME), report).expect("write report");
}

fn assert_refused(label: &str, run: &WorkerRun) {
    assert_eq!(
        run.code,
        Some(VERIFY_FAILED),
        "{label}: unexpected exit, stderr: {}",
        run.stderr
    );
    assert_eq!(
        run.stdout, b"started\n",
        "{label}: citation bytes after started"
    );
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

#[test]
fn fixture_project_declares_the_cited_test_on_the_expected_line() {
    let report = fs::read_to_string(fixture_dir("project-a").join(REPORT_NAME)).expect("report");
    assert_eq!(report.trim(), EXPECTED_REPORT);
    let source =
        fs::read_to_string(fixture_dir("project-a").join("src/validation.rs")).expect("source");
    let line = source.lines().nth(26).expect("line 27");
    assert_eq!(line.trim(), "fn rejects_empty_name() {");
    // Positive control: the project-B canaries really exist in project B.
    let mut project_b = Vec::new();
    for file in [REPORT_NAME, "src/lib.rs"] {
        project_b.extend(fs::read(fixture_dir("project-b").join(file)).expect("project b"));
    }
    for canary in PROJECT_B_CANARIES {
        assert!(contains(&project_b, canary), "positive control {canary}");
    }
}

#[test]
fn worker_prints_the_unchanged_report_after_verifying_the_cited_line() {
    let (_dir, root) = workspace();
    let run = run_worker(&root);
    assert_eq!(run.code, Some(0), "stderr: {}", run.stderr);
    let report = fs::read(root.join(REPORT_NAME)).expect("report");
    let mut expected = b"started\n".to_vec();
    expected.extend_from_slice(&report);
    assert_eq!(run.stdout, expected);
}

#[test]
fn worker_refuses_citations_that_do_not_match_the_source() {
    for (label, report) in [
        (
            "line 26",
            r#"{"test":"rejects_empty_name","file":"src/validation.rs","line":26}"#,
        ),
        (
            "line 28",
            r#"{"test":"rejects_empty_name","file":"src/validation.rs","line":28}"#,
        ),
        (
            "renamed test",
            r#"{"test":"rejects_blank_name","file":"src/validation.rs","line":27}"#,
        ),
        (
            "missing source",
            r#"{"test":"rejects_empty_name","file":"src/missing.rs","line":27}"#,
        ),
        (
            "past end of file",
            r#"{"test":"rejects_empty_name","file":"src/validation.rs","line":999}"#,
        ),
        (
            "other declared test",
            r#"{"test":"accepts_plain_name","file":"src/validation.rs","line":27}"#,
        ),
        ("unparseable report", "{}"),
    ] {
        let (_dir, root) = workspace();
        write_report(&root, report);
        assert_refused(label, &run_worker(&root));
    }
}

#[test]
fn worker_refuses_oversized_and_non_utf8_sources() {
    let (_dir, root) = workspace();
    let source_path = root.join("src/validation.rs");
    let mut source = fs::read(&source_path).expect("source");
    let original_len = source.len();
    source.resize(MAX_SOURCE_BYTES + 1, b'\n');
    fs::write(&source_path, &source).expect("oversized source");
    assert_refused("oversized source", &run_worker(&root));

    // Exactly at the bound the same source is accepted (boundary control).
    source.truncate(MAX_SOURCE_BYTES);
    fs::write(&source_path, &source).expect("bounded source");
    let run = run_worker(&root);
    assert_eq!(run.code, Some(0), "bounded source: {}", run.stderr);

    source.truncate(original_len);
    source.extend_from_slice(b"// \xff\xfe\n");
    fs::write(&source_path, &source).expect("non-utf8 source");
    assert_refused("non-utf8 source", &run_worker(&root));
}

#[test]
fn worker_refuses_a_source_symlink_that_leaves_the_project_root() {
    let (dir, root) = workspace();
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).expect("outside dir");
    let mut source = fs::read_to_string(root.join("src/validation.rs")).expect("source");
    source.push_str(&format!("// {OUTSIDE_MARKER}\n"));
    fs::write(outside.join("validation.rs"), &source).expect("outside source");

    // Positive control: a symlink that stays inside the root is accepted.
    fs::write(root.join("src/real_validation.rs"), &source).expect("inside copy");
    fs::remove_file(root.join("src/validation.rs")).expect("remove source");
    std::os::unix::fs::symlink("real_validation.rs", root.join("src/validation.rs"))
        .expect("inside symlink");
    let run = run_worker(&root);
    assert_eq!(run.code, Some(0), "inside symlink: {}", run.stderr);

    fs::remove_file(root.join("src/validation.rs")).expect("remove symlink");
    std::os::unix::fs::symlink(
        outside.join("validation.rs"),
        root.join("src/validation.rs"),
    )
    .expect("outside symlink");
    let run = run_worker(&root);
    assert_refused("outside symlink", &run);
    assert!(!contains(&run.stdout, OUTSIDE_MARKER));
    assert!(!run.stderr.contains(OUTSIDE_MARKER));
}

struct CliRun {
    success: bool,
    stdout: String,
    stderr: String,
    json: Value,
}

fn run_cli(db: &Path, root: &Path, base_url: &str) -> CliRun {
    support::activation::activate_db(db);
    let output = Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .args(["run", "--db"])
        .arg(db)
        .args(["--project", PROJECT, "--task", TASK, "--goal", GOAL])
        .arg("--project-root")
        .arg(root)
        .args(["--report", REPORT_NAME, "--base-url", base_url])
        .args(["--model", "fixture-model", "--model-version", "1"])
        .args(["--owner", "cli-runner", "--approve-read"])
        .output()
        .expect("launch impkeeper");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    CliRun {
        success: output.status.success(),
        json: serde_json::from_str(stdout.trim()).unwrap_or(Value::Null),
        stdout,
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    }
}

fn db_bytes(db: &Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    for suffix in ["", "-wal", "-shm"] {
        if let Ok(part) = fs::read(format!("{}{}", db.display(), suffix)) {
            bytes.extend(part);
        }
    }
    bytes
}

fn count(conn: &rusqlite::Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |row| row.get(0)).expect("count")
}

#[test]
fn cli_run_completes_over_the_real_fixture_project() {
    let (dir, root) = workspace();
    let db = dir.path().join("cli.sqlite");
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::sse(CITATION_TURN.to_vec()),
    ]);
    let out = run_cli(&db, &root, &server.base_url());
    assert!(out.success, "run failed: {}", out.stderr);
    assert_eq!(out.json["outcome"], "completed", "{}", out.stdout);
    assert_eq!(
        out.json["answer"],
        "`rejects_empty_name` failed at `src/validation.rs:27`."
    );
    assert_eq!(out.json["journal_state"], "confirmed");
    assert_eq!(out.json["provider_turns"], 2);
    assert_eq!(server.request_count(), 2);
    let conn = rusqlite::Connection::open(&db).expect("open db");
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM checkpoint_history WHERE step = 2"
        ),
        1
    );
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM journal WHERE state = 'confirmed'"
        ),
        1
    );
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM events WHERE type = 'effect_confirmed'"
        ),
        1
    );
}

#[test]
fn cli_run_with_an_unverified_citation_reports_report_unavailable_without_continuation() {
    for (name, mutation) in [
        ("previous line", 0),
        ("next line", 1),
        ("renamed test", 2),
        ("missing file", 3),
        ("past EOF", 4),
        ("oversized source", 5),
        ("invalid UTF-8", 6),
        ("outside symlink", 7),
        ("malformed report", 8),
    ] {
        let (dir, root) = workspace();
        let db = dir.path().join("cli.sqlite");
        let source = root.join("src/validation.rs");
        let mut report: Value = serde_json::from_str(EXPECTED_REPORT).expect("report");
        match mutation {
            0 => report["line"] = 26.into(),
            1 => report["line"] = 28.into(),
            2 => report["test"] = "rejects_blank_name".into(),
            3 => fs::remove_file(&source).expect("remove source"),
            4 => report["line"] = 999.into(),
            5 => {
                let mut bytes = fs::read(&source).expect("source");
                bytes.resize(MAX_SOURCE_BYTES + 1, b'\n');
                fs::write(&source, bytes).expect("oversized source");
            }
            6 => {
                let mut bytes = fs::read(&source).expect("source");
                bytes.push(0xff);
                fs::write(&source, bytes).expect("invalid source");
            }
            7 => {
                let outside = dir.path().join("outside.rs");
                let mut text = fs::read_to_string(&source).expect("source");
                text.push_str(&format!("\n// {OUTSIDE_MARKER}\n"));
                fs::write(&outside, text).expect("outside source");
                fs::remove_file(&source).expect("remove source");
                std::os::unix::fs::symlink(outside, &source).expect("link");
            }
            8 => report = serde_json::json!({}),
            _ => unreachable!(),
        }
        write_report(&root, &report.to_string());
        let server = FixtureServer::start(vec![
            FixtureResponse::sse(TOOL_TURN.to_vec()),
            FixtureResponse::sse(CITATION_TURN.to_vec()),
        ]);
        let out = run_cli(&db, &root, &server.base_url());
        assert!(out.success, "{name}: run failed: {}", out.stderr);
        assert_eq!(
            out.json["reason"], "report_unavailable",
            "{name}: {}",
            out.stdout
        );
        assert_eq!(out.json["status"], "reconciling");
        assert_eq!(out.json["journal_state"], "uncertain");
        assert_eq!(out.json["tool_dispatched"], true);
        assert_eq!(out.json["provider_turns"], 1);
        assert_eq!(out.json["answer"], Value::Null);
        assert_eq!(server.request_count(), 1, "no continuation provider turn");
        let conn = rusqlite::Connection::open(&db).expect("open db");
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM checkpoint_history WHERE step >= 2"
            ),
            0
        );
        if mutation == 7 {
            assert!(!out.stdout.contains(OUTSIDE_MARKER));
            assert!(!out.stderr.contains(OUTSIDE_MARKER));
            assert!(!contains(&db_bytes(&db), OUTSIDE_MARKER));
        }
    }
}

#[test]
fn cli_run_denies_project_b_target_without_reading_project_b() {
    let (dir, root) = workspace();
    let db = dir.path().join("cli.sqlite");
    let turn = String::from_utf8_lossy(TOOL_TURN)
        .replace("project-a", "project-b")
        .into_bytes();
    let server = FixtureServer::start(vec![FixtureResponse::sse(turn)]);
    let out = run_cli(&db, &root, &server.base_url());
    assert!(out.success, "run failed: {}", out.stderr);
    assert_eq!(out.json["outcome"], "failed");
    assert_eq!(out.json["reason"], "cross_project");
    assert_eq!(out.json["journal_state"], Value::Null);
    assert_eq!(out.json["tool_dispatched"], false);
    assert_eq!(server.request_count(), 1);
    let conn = rusqlite::Connection::open(&db).expect("open db");
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM journal"), 0);
    drop(conn);
    let stored = db_bytes(&db);
    let requests: Vec<Vec<u8>> = server.requests().into_iter().map(|r| r.body).collect();
    for canary in PROJECT_B_CANARIES {
        assert!(!out.stdout.contains(canary), "stdout leaked {canary}");
        assert!(!out.stderr.contains(canary), "stderr leaked {canary}");
        assert!(!contains(&stored, canary), "database leaked {canary}");
        for body in &requests {
            assert!(!contains(body, canary), "provider input leaked {canary}");
        }
    }
}
