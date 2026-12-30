//! Beta C1: checkpoint fork exercised through `impkeeper fork-task` and
//! `impkeeper serve` without replaying journalled effects.

mod support;

use std::fs;
use std::path::Path;
use std::process::Command;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_orchestrator::{CheckpointDraft, Orchestrator};
use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
use impkeeper_storage::{Database, NewEffect};
use serde_json::{Value, json};

const PROJECT: &str = "project-a";
const ORIGIN: &str = "task-1";
const FORK: &str = "fork-1";
const GOAL: &str =
    "Read the current project's report and return a JSON citation (test, file, line).";
const ANSWER: &str = "`rejects_empty_name` failed at `src/validation.rs:27`.";
const TOOL_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/tool-turn.sse");
const CITATION_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/citation-turn.sse");

fn impkeeper() -> Command {
    Command::new(env!("CARGO_BIN_EXE_impkeeper"))
}

fn copy_fixture_project(name: &str, dest: &Path) {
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
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/mvp")
        .join(name);
    copy_dir(&source, dest);
}

fn prepare_project(dir: &tempfile::TempDir) -> (std::path::PathBuf, std::path::PathBuf) {
    let db = dir.path().join("service.sqlite");
    let root = dir.path().join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    copy_fixture_project(PROJECT, &root);
    (db, root)
}

fn run_args(db: &Path, root: &Path, base_url: &str) -> Vec<String> {
    vec![
        "run".into(),
        "--db".into(),
        db.display().to_string(),
        "--project".into(),
        PROJECT.into(),
        "--task".into(),
        ORIGIN.into(),
        "--goal".into(),
        GOAL.into(),
        "--project-root".into(),
        root.display().to_string(),
        "--report".into(),
        "reports/test-report.json".into(),
        "--base-url".into(),
        base_url.into(),
        "--model".into(),
        "fixture-model".into(),
        "--model-version".into(),
        "1".into(),
        "--owner".into(),
        "cli-runner".into(),
        "--approve-read".into(),
    ]
}

fn serve_args(db: &Path, root: &Path, base_url: &str) -> Vec<String> {
    vec![
        "serve".into(),
        "--db".into(),
        db.display().to_string(),
        "--project".into(),
        PROJECT.into(),
        "--project-root".into(),
        root.display().to_string(),
        "--report".into(),
        "reports/test-report.json".into(),
        "--base-url".into(),
        base_url.into(),
        "--model".into(),
        "fixture-model".into(),
        "--model-version".into(),
        "1".into(),
        "--owner".into(),
        "cli-serve".into(),
        "--poll-millis".into(),
        "0".into(),
        "--max-ticks".into(),
        "2".into(),
    ]
}

fn fork_args(db: &Path, checkpoint: &str, worktree: &str) -> Vec<String> {
    vec![
        "fork-task".into(),
        "--db".into(),
        db.display().to_string(),
        "--project".into(),
        PROJECT.into(),
        "--origin".into(),
        ORIGIN.into(),
        "--checkpoint".into(),
        checkpoint.into(),
        "--task".into(),
        FORK.into(),
        "--worktree".into(),
        worktree.into(),
    ]
}

fn json_stdout(out: &std::process::Output) -> Value {
    assert!(
        out.status.success(),
        "command failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("JSON stdout")
}

fn json_lines(stdout: &str) -> Vec<Value> {
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("JSON line"))
        .collect()
}

#[test]
fn forked_task_completes_through_serve_without_replaying_any_effect() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db, root) = prepare_project(&dir);
    support::activation::activate_db(&db);

    // The origin completes a fresh run: two provider turns, one confirmed read.
    let origin_server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::sse(CITATION_TURN.to_vec()),
    ]);
    let origin = json_stdout(
        &impkeeper()
            .args(run_args(&db, &root, &origin_server.base_url()))
            .output()
            .expect("run origin"),
    );
    assert_eq!(origin["outcome"], "completed");
    assert_eq!(origin["checkpoints"], 3);
    assert_eq!(origin["checkpoint_version"], 3);
    assert_eq!(origin["journal_state"], "confirmed");
    assert_eq!(origin["provider_turns"], 2);
    assert_eq!(origin["tool_dispatched"], true);
    assert_eq!(origin_server.request_count(), 2);

    // Fork from the completed step-3 checkpoint into its own worktree reference.
    let fork = json_stdout(
        &impkeeper()
            .args(fork_args(&db, "3", "worktrees/fork-1"))
            .output()
            .expect("fork"),
    );
    assert_eq!(fork["task_id"], FORK);
    assert_eq!(fork["origin_task_id"], ORIGIN);
    assert_eq!(fork["root_task_id"], ORIGIN);
    assert_eq!(fork["checkpoint_version"], 3);
    assert_eq!(fork["worktree_ref"], "worktrees/fork-1");

    // serve discovers the queued fork and finalizes it from the family receipt.
    let serve_server = FixtureServer::start(Vec::new());
    let out = impkeeper()
        .args(serve_args(&db, &root, &serve_server.base_url()))
        .output()
        .expect("serve");
    assert!(
        out.status.success(),
        "serve failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let lines = json_lines(&String::from_utf8_lossy(&out.stdout));
    assert_eq!(lines.len(), 3, "two ticks and one summary line");
    let tick = &lines[0];
    assert_eq!(tick["kind"], "ran");
    assert_eq!(tick["task_id"], FORK);
    let runner = &tick["runner"];
    assert_eq!(runner["outcome"], "completed");
    assert_eq!(runner["status"], "completed");
    assert_eq!(runner["answer"], ANSWER);
    assert_eq!(runner["provider_turns"], 0);
    assert_eq!(runner["tool_dispatched"], false);
    assert_eq!(runner["checkpoints"], 0);
    assert_eq!(runner["checkpoint_version"], 1);
    assert_eq!(runner["lease_epoch"], 1);
    assert_eq!(lines[1]["kind"], "idle");
    let summary = &lines[2];
    assert_eq!(summary["stop_reason"], "tick_limit");
    assert_eq!(summary["completed"], 1);
    assert_eq!(summary["idle"], 1);
    assert_eq!(
        serve_server.request_count(),
        0,
        "the fork made no provider call"
    );

    let conn = rusqlite::Connection::open(&db).expect("open db");
    let status: String = conn
        .query_row(
            "SELECT status FROM tasks WHERE project_id = ?1 AND task_id = ?2",
            [PROJECT, FORK],
            |row| row.get(0),
        )
        .expect("fork status");
    assert_eq!(status, "completed");
    let (origin_id, root_id, checkpoint, worktree): (String, String, i64, String) = conn
        .query_row(
            "SELECT origin_task_id, root_task_id, checkpoint_version, worktree_ref
             FROM task_forks WHERE project_id = ?1 AND task_id = ?2",
            [PROJECT, FORK],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("fork link");
    assert_eq!(origin_id, ORIGIN);
    assert_eq!(root_id, ORIGIN);
    assert_eq!(checkpoint, 3);
    assert_eq!(worktree, "worktrees/fork-1");
    let journal_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM journal", [], |row| row.get(0))
        .expect("journal rows");
    assert_eq!(journal_rows, 1, "only the origin executed a read effect");
    let fork_journal: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM journal WHERE task_id = ?1",
            [FORK],
            |row| row.get(0),
        )
        .expect("fork journal");
    assert_eq!(fork_journal, 0);
    let confirmed: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE type = 'effect_confirmed'",
            [],
            |row| row.get(0),
        )
        .expect("confirmed events");
    assert_eq!(confirmed, 1);
    let fork_checkpoints: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM checkpoint_history WHERE task_id = ?1",
            [FORK],
            |row| row.get(0),
        )
        .expect("fork checkpoints");
    assert_eq!(
        fork_checkpoints, 1,
        "the fork carries only the copied checkpoint"
    );
}

#[test]
fn uncertain_family_effect_blocks_fork_task_until_reconciliation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fork.sqlite");
    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let payload = json!({"project": PROJECT, "report": "reports/test-report.json"});
    {
        let mut db = Database::open_migrated(&db_path, &clock, &mut DeterministicRandom::new(3))
            .expect("open");
        db.create_task_with_goal(PROJECT, ORIGIN, GOAL, &clock, &redactor)
            .expect("origin");
        db.prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: ORIGIN,
                idem_key: "k1",
                effect_id: "k1",
                payload: &payload,
            },
            &clock,
            &redactor,
        )
        .expect("prepare");
        db.try_mark_dispatched("k1", &clock, &redactor)
            .expect("dispatch");
    }

    let out = impkeeper()
        .args(fork_args(&db_path, "1", "worktrees/fork-1"))
        .output()
        .expect("fork refused");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("fork_effect_uncertain"), "{stderr}");
    {
        let conn = rusqlite::Connection::open(&db_path).expect("open db");
        let forks: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE task_id = ?1",
                [FORK],
                |row| row.get(0),
            )
            .expect("task count");
        assert_eq!(forks, 0, "a refused fork leaves no task");
    }

    {
        let mut db = Database::open(&db_path).expect("reopen");
        db.confirm_effect("k1", &json!({"ok": true}), &clock, &redactor)
            .expect("reconcile");
    }
    let fork = json_stdout(
        &impkeeper()
            .args(fork_args(&db_path, "1", "worktrees/fork-1"))
            .output()
            .expect("fork after reconciliation"),
    );
    assert_eq!(fork["task_id"], FORK);
    assert_eq!(fork["origin_task_id"], ORIGIN);
}

#[test]
fn fork_task_refuses_under_emergency_stop() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fork.sqlite");
    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    {
        let mut db = Database::open_migrated(&db_path, &clock, &mut DeterministicRandom::new(3))
            .expect("open");
        db.create_task_with_goal(PROJECT, ORIGIN, GOAL, &clock, &redactor)
            .expect("origin");
        let mut orch = Orchestrator::from_database(db);
        orch.checkpoint(
            PROJECT,
            ORIGIN,
            &CheckpointDraft::minimal(1, GOAL, "next"),
            &clock,
            &redactor,
        )
        .expect("checkpoint");
        orch.database_mut()
            .activate_emergency_stop("owner", &clock)
            .expect("stop");
    }
    let out = impkeeper()
        .args(fork_args(&db_path, "1", "worktrees/fork-1"))
        .output()
        .expect("fork refused");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("emergency_stop_active"), "{stderr}");
    let conn = rusqlite::Connection::open(&db_path).expect("open db");
    let forks: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM tasks WHERE task_id = ?1",
            [FORK],
            |row| row.get(0),
        )
        .expect("task count");
    assert_eq!(forks, 0, "a refused fork leaves no task");
}
