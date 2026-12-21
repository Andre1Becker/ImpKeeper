use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};
use synapbench_providers::fixture_server::{FixtureResponse, FixtureServer};

const PROJECT: &str = "project-a";
const TASK: &str = "task-1";
const GOAL: &str =
    "Read the current project's report and return a JSON citation (test, file, line).";
const ANSWER: &str = "`rejects_empty_name` failed at `src/validation.rs:27`.";
const CANARY: &str = "WP04_PROJECT_B_REPORT_CANARY_671";
const REPORT: &[u8] = include_bytes!("../../../fixtures/wp04/test-report.json");
const TOOL_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/tool-turn.sse");
const CITATION_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/citation-turn.sse");

const OUTCOME_KEYS: [&str; 15] = [
    "contract_version",
    "project_id",
    "task_id",
    "outcome",
    "status",
    "reason",
    "wait_reason",
    "answer",
    "task_version",
    "lease_epoch",
    "checkpoints",
    "checkpoint_version",
    "journal_state",
    "provider_turns",
    "tool_dispatched",
];

struct RunOutput {
    success: bool,
    stdout: String,
    stderr: String,
    json: Value,
}

fn run_cli(args: &[String]) -> RunOutput {
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench"))
        .args(args)
        .output()
        .expect("launch synapbench");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let json = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
    RunOutput {
        success: output.status.success(),
        stdout,
        stderr,
        json,
    }
}

fn run_args(db: &Path, root: &Path, base_url: &str, approve_read: bool) -> Vec<String> {
    let mut args = vec![
        "run".to_string(),
        "--db".into(),
        db.display().to_string(),
        "--project".into(),
        PROJECT.into(),
        "--task".into(),
        TASK.into(),
        "--goal".into(),
        GOAL.into(),
        "--project-root".into(),
        root.display().to_string(),
        "--report".into(),
        "report.json".into(),
        "--base-url".into(),
        base_url.into(),
        "--model".into(),
        "fixture-model".into(),
        "--model-version".into(),
        "1".into(),
        "--owner".into(),
        "cli-runner".into(),
    ];
    if approve_read {
        args.push("--approve-read".into());
    }
    args
}

fn assert_no_canary(label: &str, text: &str) {
    assert!(
        !text.contains(CANARY),
        "{label} leaked the project B canary"
    );
    assert!(!text.contains("project-b"), "{label} leaked project B");
}

fn assert_db_clean(db: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let path = format!("{}{}", db.display(), suffix);
        if let Ok(bytes) = fs::read(&path) {
            assert!(
                !bytes
                    .windows(CANARY.len())
                    .any(|window| window == CANARY.as_bytes()),
                "canary leaked into {path}"
            );
        }
    }
}

fn assert_outcome_keys(stdout: &str, value: &Value) {
    let object = value.as_object().expect("outcome JSON object");
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    let mut expected = OUTCOME_KEYS.to_vec();
    expected.sort_unstable();
    assert_eq!(keys, expected, "fixed outcome key set");
    let mut last = 0usize;
    for key in OUTCOME_KEYS {
        let needle = format!("\"{key}\":");
        let position = stdout
            .find(&needle)
            .unwrap_or_else(|| panic!("missing key {key}"));
        assert!(
            position >= last,
            "outcome key {key} is out of contract order"
        );
        last = position;
    }
}

fn mismatch_turn() -> Vec<u8> {
    String::from_utf8_lossy(CITATION_TURN)
        .replace("27}", "28}")
        .into_bytes()
}

fn cross_project_turn() -> Vec<u8> {
    String::from_utf8_lossy(TOOL_TURN)
        .replace("project-a", "project-b")
        .into_bytes()
}

#[test]
fn cli_run_completes_task_persists_evidence_and_second_run_finds_no_task() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("cli.sqlite");
    let root = dir.path().join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    fs::write(root.join("report.json"), REPORT).expect("report");
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::sse(CITATION_TURN.to_vec()),
    ]);
    let base_url = server.base_url();
    let args = run_args(&db, &root, &base_url, true);
    let out = run_cli(&args);

    assert!(
        out.success,
        "run failed: stdout={} stderr={}",
        out.stdout, out.stderr
    );
    assert_outcome_keys(&out.stdout, &out.json);
    assert_eq!(out.json["contract_version"], 1);
    assert_eq!(out.json["project_id"], PROJECT);
    assert_eq!(out.json["task_id"], TASK);
    assert_eq!(out.json["outcome"], "completed");
    assert_eq!(out.json["status"], "completed");
    assert_eq!(out.json["reason"], Value::Null);
    assert_eq!(out.json["wait_reason"], Value::Null);
    assert_eq!(out.json["answer"], ANSWER);
    assert_eq!(out.json["task_version"], 5);
    assert_eq!(out.json["lease_epoch"], 1);
    assert_eq!(out.json["checkpoints"], 2);
    assert_eq!(out.json["checkpoint_version"], 2);
    assert_eq!(out.json["journal_state"], "confirmed");
    assert_eq!(out.json["provider_turns"], 2);
    assert_eq!(out.json["tool_dispatched"], true);
    assert_no_canary("stdout", &out.stdout);
    assert_no_canary("stderr", &out.stderr);
    assert_eq!(server.request_count(), 2);
    for captured in server.requests() {
        assert_no_canary("provider input", &String::from_utf8_lossy(&captured.body));
    }
    assert_db_clean(&db);

    let replay = run_cli(&[
        "replay".to_string(),
        "--db".into(),
        db.display().to_string(),
        "--project".into(),
        PROJECT.into(),
        "--task".into(),
        TASK.into(),
    ]);
    assert!(replay.success, "replay failed: {}", replay.stderr);
    let events = replay.json["events"].as_array().expect("replay events");
    let types: Vec<&str> = events
        .iter()
        .filter_map(|event| event["type"].as_str())
        .collect();
    for expected in [
        "task_created",
        "checkpoint_saved",
        "effect_prepared",
        "effect_dispatched",
        "effect_confirmed",
    ] {
        assert!(
            types.contains(&expected),
            "missing replay event {expected} in {types:?}"
        );
    }
    let confirmed = events
        .iter()
        .any(|event| event["type"] == "effect_confirmed");
    assert!(confirmed);
    let replay_text = replay.stdout.clone();
    assert_no_canary("replay", &replay_text);

    let second = run_cli(&args);
    assert!(second.success, "second run failed: {}", second.stderr);
    assert_outcome_keys(&second.stdout, &second.json);
    assert_eq!(second.json["outcome"], "no_eligible_task");
    assert_eq!(second.json["status"], "completed");
    assert_eq!(second.json["provider_turns"], 0);
    assert_eq!(second.json["tool_dispatched"], false);
    assert_eq!(second.json["checkpoints"], 0);
    assert_eq!(server.request_count(), 2);
}

#[test]
fn cli_run_without_approval_waits_without_journal_or_report_io() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("cli.sqlite");
    let root = dir.path().join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    // No report file exists: a dispatch attempt would fail with report_unavailable.
    let server = FixtureServer::start(vec![FixtureResponse::sse(TOOL_TURN.to_vec())]);
    let base_url = server.base_url();
    let args = run_args(&db, &root, &base_url, false);
    let out = run_cli(&args);

    assert!(out.success, "run failed: {}", out.stderr);
    assert_outcome_keys(&out.stdout, &out.json);
    assert_eq!(out.json["outcome"], "waiting");
    assert_eq!(out.json["status"], "waiting");
    assert_eq!(out.json["reason"], "approval");
    assert_eq!(out.json["wait_reason"], "approval");
    assert_eq!(out.json["journal_state"], Value::Null);
    assert_eq!(out.json["tool_dispatched"], false);
    assert_eq!(out.json["provider_turns"], 1);
    assert_eq!(out.json["checkpoints"], 1);
    assert_eq!(out.json["answer"], Value::Null);
    assert_eq!(server.request_count(), 1);
    assert_db_clean(&db);
    let conn = rusqlite::Connection::open(&db).expect("open db");
    let journal_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM journal", [], |row| row.get(0))
        .expect("journal count");
    assert_eq!(journal_rows, 0, "journal written before approval");
    let status: String = conn
        .query_row(
            "SELECT status FROM tasks WHERE task_id = ?1",
            [TASK],
            |row| row.get(0),
        )
        .expect("task status");
    assert_eq!(status, "waiting");

    let second = run_cli(&args);
    assert!(!second.success);
    assert!(second.stderr.contains("task is not queued"));
    assert_eq!(server.request_count(), 1);
}

#[test]
fn cli_run_denies_cross_project_target_without_reading_or_disclosure() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("cli.sqlite");
    let root = dir.path().join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    let report = json!({"test": CANARY, "file": "src/other.rs", "line": 8}).to_string();
    fs::write(root.join("report.json"), report).expect("report");
    let server = FixtureServer::start(vec![FixtureResponse::sse(cross_project_turn())]);
    let base_url = server.base_url();
    let args = run_args(&db, &root, &base_url, true);
    let out = run_cli(&args);

    assert!(out.success, "run failed: {}", out.stderr);
    assert_outcome_keys(&out.stdout, &out.json);
    assert_eq!(out.json["outcome"], "failed");
    assert_eq!(out.json["reason"], "cross_project");
    assert_eq!(out.json["status"], "failed");
    assert_eq!(out.json["journal_state"], Value::Null);
    assert_eq!(out.json["tool_dispatched"], false);
    assert_eq!(out.json["provider_turns"], 1);
    assert_eq!(out.json["answer"], Value::Null);
    assert_eq!(server.request_count(), 1);
    assert_no_canary("stdout", &out.stdout);
    assert_no_canary("stderr", &out.stderr);
    for captured in server.requests() {
        assert_no_canary("provider input", &String::from_utf8_lossy(&captured.body));
    }
    assert_db_clean(&db);
    let conn = rusqlite::Connection::open(&db).expect("open db");
    let journal_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM journal", [], |row| row.get(0))
        .expect("journal count");
    assert_eq!(journal_rows, 0);
}

#[test]
fn cli_run_citation_mismatch_leaves_effect_uncertain_for_reconciliation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("cli.sqlite");
    let root = dir.path().join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    fs::write(root.join("report.json"), REPORT).expect("report");
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::sse(mismatch_turn()),
    ]);
    let base_url = server.base_url();
    let args = run_args(&db, &root, &base_url, true);
    let out = run_cli(&args);

    assert!(out.success, "run failed: {}", out.stderr);
    assert_outcome_keys(&out.stdout, &out.json);
    assert_eq!(out.json["outcome"], "failed");
    assert_eq!(out.json["reason"], "citation_mismatch");
    assert_eq!(out.json["status"], "reconciling");
    assert_eq!(out.json["wait_reason"], "reconciliation_required");
    assert_eq!(out.json["journal_state"], "uncertain");
    assert_eq!(out.json["tool_dispatched"], true);
    assert_eq!(out.json["provider_turns"], 2);
    assert_eq!(out.json["answer"], Value::Null);
    assert_eq!(server.request_count(), 2);
    let conn = rusqlite::Connection::open(&db).expect("open db");
    let state: String = conn
        .query_row(
            "SELECT state FROM journal WHERE idem_key = ?1",
            ["project-a:task-1:attempt1:read_test_report"],
            |row| row.get(0),
        )
        .expect("journal state");
    assert_eq!(state, "uncertain");
}

#[test]
fn cli_run_refuses_non_loopback_base_url_with_nonzero_exit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("cli.sqlite");
    let root = dir.path().join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    let args = run_args(&db, &root, "https://example.test", true);
    let out = run_cli(&args);

    assert!(!out.success);
    assert!(out.stderr.contains("invalid runner input: base_url"));
    assert_eq!(out.json, Value::Null);
    assert!(!db.exists(), "database created before input validation");
}

#[test]
fn cli_run_refuses_project_root_of_another_project_without_disclosure() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("cli.sqlite");
    let other_root = dir.path().join("project-b");
    fs::create_dir_all(&other_root).expect("project-b root");
    let report = json!({"test": CANARY, "file": "src/other.rs", "line": 8}).to_string();
    fs::write(other_root.join("report.json"), report).expect("report");
    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let args = run_args(&db, &other_root, &base_url, true);
    let out = run_cli(&args);

    assert!(!out.success);
    assert!(out.stderr.contains("invalid runner input: project_root"));
    assert_eq!(out.json, Value::Null);
    assert!(
        !db.exists(),
        "database created for a mismatched project root"
    );
    assert!(!other_root.join("report.json").metadata().is_err());
    assert_no_canary("stdout", &out.stdout);
    assert_no_canary("stderr", &out.stderr);
    assert_eq!(server.request_count(), 0);
}

#[test]
fn cli_run_refuses_missing_worker_binary_before_creating_the_database() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("cli.sqlite");
    let root = dir.path().join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let mut args = run_args(&db, &root, &base_url, true);
    args.push("--worker".into());
    args.push(dir.path().join("missing-worker").display().to_string());
    let out = run_cli(&args);

    assert!(!out.success);
    assert!(out.stderr.contains("report worker binary not found"));
    assert!(!db.exists());
    assert_eq!(server.request_count(), 0);
}

#[test]
fn cli_run_resolves_relative_db_and_project_root_paths() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    fs::write(root.join("report.json"), REPORT).expect("report");
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::sse(CITATION_TURN.to_vec()),
    ]);
    let base_url = server.base_url();
    let worker = std::path::Path::new(env!("CARGO_BIN_EXE_synapbench"))
        .parent()
        .expect("bin dir")
        .join("synapbench-report-worker");
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench"))
        .current_dir(dir.path())
        .args([
            "run",
            "--db",
            "relative.sqlite",
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--goal",
            GOAL,
            "--project-root",
            PROJECT,
            "--report",
            "report.json",
            "--base-url",
            &base_url,
            "--model",
            "fixture-model",
            "--model-version",
            "1",
            "--approve-read",
            "--worker",
            &worker.display().to_string(),
        ])
        .output()
        .expect("launch synapbench");
    assert!(
        output.status.success(),
        "relative run failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout).expect("outcome json");
    assert_eq!(json["outcome"], "completed");
    assert_eq!(json["answer"], ANSWER);
    assert!(dir.path().join("relative.sqlite").is_file());
    assert_eq!(server.request_count(), 2);
}
