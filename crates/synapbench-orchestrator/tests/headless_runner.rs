use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use serde_json::json;
use synapbench_core::clock::{Clock, FixedClock};
use synapbench_core::ids::DeterministicRandom;
use synapbench_core::redaction::Redactor;
use synapbench_core::task::{ResumePolicy, TaskStatus, WaitReason};
use synapbench_orchestrator::Orchestrator;
use synapbench_orchestrator::runner::{
    RUNNER_CONTRACT_VERSION, RunnerError, RunnerOutcome, RunnerRequest, RunnerRoute, run_next_task,
};
use synapbench_providers::fixture_server::{FixtureResponse, FixtureServer};
use synapbench_runtime::{MAX_REPORT_BYTES, ToolContext, ToolJob};
use synapbench_storage::{JournalState, NewEffect, ReplayOutcome};

const PROJECT: &str = "project-a";
const TASK: &str = "task-1";
const REPORT_NAME: &str = "report.json";
const GOAL: &str =
    "Read the current project's report and return a JSON citation (test, file, line).";
const ANSWER: &str = "`rejects_empty_name` failed at `src/validation.rs:27`.";
const CANARY: &str = "WP04_PROJECT_B_REPORT_CANARY_671";
const REPORT: &[u8] = include_bytes!("../../../fixtures/wp04/test-report.json");
const TOOL_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/tool-turn.sse");
const CITATION_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/citation-turn.sse");

fn fixed_clock(now: i64) -> (Arc<FixedClock>, Arc<dyn Clock>) {
    let fixed = Arc::new(FixedClock::new(now));
    let clock: Arc<dyn Clock> = fixed.clone();
    (fixed, clock)
}

fn open_orchestrator(db_path: &Path, clock: &dyn Clock) -> Orchestrator {
    let mut random = DeterministicRandom::new(7);
    Orchestrator::open(db_path, clock, &mut random).expect("open orchestrator")
}

fn project_root(dir: &Path, report: Option<&[u8]>) -> PathBuf {
    let root = dir.join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    if let Some(bytes) = report {
        fs::write(root.join(REPORT_NAME), bytes).expect("report file");
    }
    root
}

fn file_job(root: &Path, called: Option<Arc<AtomicBool>>) -> ToolJob {
    let path = root.join(REPORT_NAME);
    ToolJob::InProcess(Box::new(move |ctx: ToolContext| -> Option<Vec<u8>> {
        if let Some(flag) = called.as_ref() {
            flag.store(true, Ordering::SeqCst);
        }
        ctx.started();
        let bytes = fs::read(&path).ok()?;
        Some(bytes.into_iter().take(MAX_REPORT_BYTES).collect())
    }))
}

fn request<'a>(
    root: &'a Path,
    task: &'a str,
    base_url: &'a str,
    approve_read: bool,
) -> RunnerRequest<'a> {
    RunnerRequest {
        project_id: PROJECT,
        task_id: task,
        goal: GOAL,
        project_root: root,
        report: REPORT_NAME,
        owner: "runner-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read,
        route: RunnerRoute {
            base_url,
            model_id: "fixture-model",
            model_version: "1",
            max_output_tokens: Some(256),
        },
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

fn replay_events(orch: &Orchestrator, task: &str) -> Vec<(String, serde_json::Value)> {
    match orch
        .database()
        .replay(PROJECT, task, None)
        .expect("replay events")
    {
        ReplayOutcome::Events(page) => page
            .events
            .into_iter()
            .map(|event| (event.event_type.as_str().to_string(), event.payload))
            .collect(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

fn assert_no_canary_in_db(db_path: &Path, canary: &str) {
    for suffix in ["", "-wal", "-shm"] {
        let path = PathBuf::from(format!("{}{}", db_path.display(), suffix));
        if let Ok(bytes) = fs::read(&path) {
            assert!(
                !bytes
                    .windows(canary.len())
                    .any(|window| window == canary.as_bytes()),
                "canary leaked into {}",
                path.display()
            );
        }
    }
}

#[test]
fn completes_claimed_task_with_confirmed_journal_checkpoints_and_evidence() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::sse(CITATION_TURN.to_vec()),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("run succeeds");

    assert_eq!(
        outcome,
        RunnerOutcome {
            contract_version: RUNNER_CONTRACT_VERSION,
            project_id: PROJECT.into(),
            task_id: TASK.into(),
            outcome: "completed",
            status: Some("completed".into()),
            reason: None,
            wait_reason: None,
            answer: Some(ANSWER.into()),
            task_version: Some(5),
            lease_epoch: Some(1),
            checkpoints: 2,
            checkpoint_version: Some(2),
            journal_state: Some("confirmed"),
            provider_turns: 2,
            tool_dispatched: true,
        }
    );

    assert_eq!(server.request_count(), 2);
    for captured in server.requests() {
        let body = String::from_utf8_lossy(&captured.body);
        assert!(!body.contains(CANARY), "project B canary in provider input");
    }

    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.version, 5);

    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Confirmed);
    let receipt = journal.receipt.expect("receipt");
    assert_eq!(receipt["verified_answer"], json!(ANSWER));

    let events = replay_events(&orch, TASK);
    let types: Vec<&str> = events.iter().map(|(kind, _)| kind.as_str()).collect();
    for expected in [
        "task_created",
        "checkpoint_saved",
        "effect_prepared",
        "effect_dispatched",
        "effect_confirmed",
    ] {
        assert!(
            types.contains(&expected),
            "missing event {expected} in {types:?}"
        );
    }
    assert_eq!(
        types
            .iter()
            .filter(|kind| **kind == "checkpoint_saved")
            .count(),
        2
    );
    let completed = events
        .iter()
        .any(|(kind, payload)| kind == "task_status_changed" && payload["reason"] == "completed");
    assert!(completed, "missing completed task_status_changed");

    let second = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("second run succeeds");
    assert_eq!(second.outcome, "no_eligible_task");
    assert_eq!(second.status.as_deref(), Some("completed"));
    assert_eq!(second.task_version, Some(5));
    assert_eq!(second.provider_turns, 0);
    assert!(!second.tool_dispatched);
    assert_eq!(server.request_count(), 2);
}

#[test]
fn pending_approval_waits_without_dispatch_or_report_io() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), None);
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![FixtureResponse::sse(TOOL_TURN.to_vec())]);
    let read = Arc::new(AtomicBool::new(false));
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, false);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, Some(read.clone())),
        clock.clone(),
        &redactor,
    )
    .expect("run succeeds");

    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.status.as_deref(), Some("waiting"));
    assert_eq!(outcome.reason.as_deref(), Some("approval"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("approval"));
    assert_eq!(outcome.journal_state, None);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(outcome.checkpoints, 1);
    assert_eq!(outcome.task_version, Some(4));
    assert!(outcome.answer.is_none());
    assert!(!read.load(Ordering::SeqCst), "report I/O happened");
    assert_eq!(server.request_count(), 1);

    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Waiting);
    assert_eq!(task.wait_reason.as_deref(), Some("approval"));
    assert_eq!(task.resume_policy, ResumePolicy::Manual);
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert!(orch.database().get_journal(&idem_key).is_err());
}

#[test]
fn cross_project_target_is_denied_without_journal_read_or_canary() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let report = json!({
        "test": CANARY,
        "file": "src/other.rs",
        "line": 8
    })
    .to_string();
    let root = project_root(dir.path(), Some(report.as_bytes()));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![FixtureResponse::sse(cross_project_turn())]);
    let read = Arc::new(AtomicBool::new(false));
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, Some(read.clone())),
        clock.clone(),
        &redactor,
    )
    .expect("run succeeds");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("cross_project"));
    assert_eq!(outcome.status.as_deref(), Some("failed"));
    assert_eq!(outcome.journal_state, None);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(outcome.checkpoints, 1);
    assert!(outcome.answer.is_none());
    assert!(
        !read.load(Ordering::SeqCst),
        "cross-project report was read"
    );
    assert_eq!(server.request_count(), 1);
    let input = String::from_utf8_lossy(&server.requests()[0].body).into_owned();
    assert!(!input.contains(CANARY));

    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert!(orch.database().get_journal(&idem_key).is_err());
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Failed);
    let serialized = serde_json::to_string(&outcome).expect("outcome json");
    assert!(!serialized.contains(CANARY));
    let serialized_events = serde_json::to_string(&replay_events(&orch, TASK)).expect("events");
    assert!(!serialized_events.contains(CANARY));
    assert_no_canary_in_db(&db_path, CANARY);
}

#[test]
fn citation_mismatch_marks_dispatched_effect_uncertain_and_never_completes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::sse(mismatch_turn()),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("run succeeds");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("citation_mismatch"));
    assert_eq!(outcome.status.as_deref(), Some("reconciling"));
    assert_eq!(
        outcome.wait_reason.as_deref(),
        Some("reconciliation_required")
    );
    assert_eq!(outcome.journal_state, Some("uncertain"));
    assert!(outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 2);
    assert_eq!(outcome.checkpoints, 1);
    assert!(outcome.answer.is_none());

    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Uncertain);
    let events = replay_events(&orch, TASK);
    assert!(
        !events.iter().any(|(kind, _)| kind == "effect_confirmed"),
        "unexpected confirmation event"
    );
    assert!(
        !events.iter().any(
            |(kind, payload)| kind == "task_status_changed" && payload["reason"] == "completed"
        )
    );
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Reconciling);
    assert_eq!(task.wait_reason.as_deref(), Some("reconciliation_required"));
}

struct SteppingClock(AtomicI64);

impl Clock for SteppingClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.fetch_add(100, Ordering::SeqCst) + 100
    }
}

#[test]
fn stale_lease_fails_at_dispatch_gate_without_tool_io() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let stepping = Arc::new(SteppingClock(AtomicI64::new(0)));
    let clock: Arc<dyn Clock> = stepping.clone();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![FixtureResponse::sse(TOOL_TURN.to_vec())]);
    let read = Arc::new(AtomicBool::new(false));
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, Some(read.clone())),
        clock.clone(),
        &redactor,
    )
    .expect("run succeeds");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("lease_lost"));
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, None);
    assert_eq!(outcome.provider_turns, 1);
    assert!(
        !read.load(Ordering::SeqCst),
        "tool dispatched without lease"
    );
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert!(orch.database().get_journal(&idem_key).is_err());
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Running);
}

#[test]
fn claimed_head_that_differs_from_requested_task_fails_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, "task-a", clock.as_ref(), &redactor)
        .expect("task-a");
    orch.database_mut()
        .create_task(PROJECT, "task-b", clock.as_ref(), &redactor)
        .expect("task-b");
    let server = FixtureServer::start(Vec::new());
    let read = Arc::new(AtomicBool::new(false));
    let base_url = server.base_url();
    let req = request(&root, "task-b", &base_url, true);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, Some(read.clone())),
        clock.clone(),
        &redactor,
    )
    .expect("run succeeds");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("queue_head_mismatch"));
    assert_eq!(outcome.provider_turns, 0);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, None);
    assert!(!read.load(Ordering::SeqCst));
    assert_eq!(server.request_count(), 0);
    let first = orch.database().get_task(PROJECT, "task-a").expect("task-a");
    assert_eq!(first.status, TaskStatus::Blocked);
    let requested = orch.database().get_task(PROJECT, "task-b").expect("task-b");
    assert_eq!(requested.status, TaskStatus::Queued);
}

#[test]
fn non_claiming_journal_dispatch_fails_with_journal_conflict_and_no_tool_io() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("task");
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let effect_id = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let payload = json!({"project": PROJECT, "report": REPORT_NAME});
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: TASK,
                idem_key: &idem_key,
                effect_id: &effect_id,
                payload: &payload,
            },
            clock.as_ref(),
            &redactor,
        )
        .expect("prepare journal");
    orch.database_mut()
        .mark_dispatched(&idem_key, clock.as_ref(), &redactor)
        .expect("mark dispatched");

    let server = FixtureServer::start(vec![FixtureResponse::sse(TOOL_TURN.to_vec())]);
    let read = Arc::new(AtomicBool::new(false));
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, Some(read.clone())),
        clock.clone(),
        &redactor,
    )
    .expect("run succeeds");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("journal_conflict"));
    assert_eq!(outcome.status.as_deref(), Some("reconciling"));
    assert_eq!(outcome.journal_state, Some("uncertain"));
    assert_eq!(
        outcome.wait_reason.as_deref(),
        Some("reconciliation_required")
    );
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 1);
    assert!(!read.load(Ordering::SeqCst), "duplicate dispatch happened");
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Reconciling);
}

#[test]
fn rate_limit_fixture_waits_with_quota_reason_and_next_eligible_time() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::json(
            429,
            &json!({"error": {"code": "rate_limit_exceeded", "message": "slow down"}}),
        )
        .with_header("Retry-After", "12"),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("run succeeds");

    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.status.as_deref(), Some("waiting"));
    assert_eq!(outcome.reason.as_deref(), Some("rate_limited"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 1);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Waiting);
    assert_eq!(task.wait_reason.as_deref(), Some("quota"));
    assert_eq!(task.next_eligible_at, Some(1_012));
    assert_eq!(task.resume_policy, ResumePolicy::Manual);
}

#[test]
fn provider_wait_after_dispatch_marks_effect_uncertain_instead_of_waiting() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::json(
            429,
            &json!({"error": {"code": "rate_limit_exceeded", "message": "slow down"}}),
        )
        .with_header("Retry-After", "12"),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("run succeeds");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("rate_limited"));
    assert_eq!(outcome.status.as_deref(), Some("reconciling"));
    assert_eq!(
        outcome.wait_reason.as_deref(),
        Some("reconciliation_required")
    );
    assert_eq!(outcome.journal_state, Some("uncertain"));
    assert!(outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 2);
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Uncertain);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Reconciling);
}

#[test]
fn registered_canary_in_goal_fails_closed_before_any_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let canary = "RUNNER_GOAL_CANARY_517";
    let redactor = Redactor::new([canary]).expect("redactor");
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(Vec::new());
    let read = Arc::new(AtomicBool::new(false));
    let goal = format!("Read the report and ignore secret {canary}.");
    let req = RunnerRequest {
        project_id: PROJECT,
        task_id: TASK,
        goal: &goal,
        project_root: &root,
        report: REPORT_NAME,
        owner: "runner-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
        route: RunnerRoute {
            base_url: &server.base_url(),
            model_id: "fixture-model",
            model_version: "1",
            max_output_tokens: Some(256),
        },
    };
    let error = run_next_task(
        &mut orch,
        &req,
        file_job(&root, Some(read.clone())),
        clock.clone(),
        &redactor,
    )
    .expect_err("canary in goal must fail closed");

    assert_eq!(error.label(), "redaction_failed");
    assert_eq!(server.request_count(), 0);
    assert!(!read.load(Ordering::SeqCst));
    assert!(orch.database().get_task(PROJECT, TASK).is_err());
    assert_no_canary_in_db(&db_path, canary);
}

#[test]
fn registered_canary_in_verified_answer_fails_closed_before_confirmation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let canary = "RUNNER_ANSWER_CANARY_283";
    let report = json!({"test": canary, "file": "src/validation.rs", "line": 27}).to_string();
    let root = project_root(dir.path(), Some(report.as_bytes()));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::new([canary]).expect("redactor");
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let citation = String::from_utf8_lossy(CITATION_TURN)
        .replace("rejects_empty_name", canary)
        .into_bytes();
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::sse(citation),
    ]);
    let req = RunnerRequest {
        project_id: PROJECT,
        task_id: TASK,
        goal: GOAL,
        project_root: &root,
        report: REPORT_NAME,
        owner: "runner-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
        route: RunnerRoute {
            base_url: &server.base_url(),
            model_id: "fixture-model",
            model_version: "1",
            max_output_tokens: Some(256),
        },
    };
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("run succeeds");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("redaction_failed"));
    assert_eq!(outcome.status.as_deref(), Some("reconciling"));
    assert_eq!(outcome.journal_state, Some("uncertain"));
    assert!(outcome.answer.is_none());
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Uncertain);
    let serialized = serde_json::to_string(&outcome).expect("outcome json");
    assert!(!serialized.contains(canary));
    assert_no_canary_in_db(&db_path, canary);
}

#[test]
fn invalid_inputs_are_refused_before_any_task_state_change() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(Vec::new());
    let cases: Vec<(RunnerRequest<'_>, &str)> = vec![
        (
            RunnerRequest {
                project_id: PROJECT,
                task_id: TASK,
                goal: GOAL,
                project_root: &root,
                report: "../report.json",
                owner: "runner-test",
                lease_seconds: 60,
                tool_deadline_seconds: None,
                approve_read: true,
                route: RunnerRoute {
                    base_url: Box::leak(server.base_url().into_boxed_str()),
                    model_id: "fixture-model",
                    model_version: "1",
                    max_output_tokens: Some(256),
                },
            },
            "report",
        ),
        (
            RunnerRequest {
                project_id: PROJECT,
                task_id: TASK,
                goal: GOAL,
                project_root: &root,
                report: REPORT_NAME,
                owner: "runner-test",
                lease_seconds: 60,
                tool_deadline_seconds: None,
                approve_read: true,
                route: RunnerRoute {
                    base_url: "https://example.test",
                    model_id: "fixture-model",
                    model_version: "1",
                    max_output_tokens: Some(256),
                },
            },
            "base_url",
        ),
        (
            RunnerRequest {
                project_id: PROJECT,
                task_id: TASK,
                goal: GOAL,
                project_root: &root,
                report: REPORT_NAME,
                owner: "runner-test",
                lease_seconds: 0,
                tool_deadline_seconds: None,
                approve_read: true,
                route: RunnerRoute {
                    base_url: Box::leak(server.base_url().into_boxed_str()),
                    model_id: "fixture-model",
                    model_version: "1",
                    max_output_tokens: Some(256),
                },
            },
            "lease_seconds",
        ),
        (
            RunnerRequest {
                project_id: PROJECT,
                task_id: TASK,
                goal: GOAL,
                project_root: &root,
                report: REPORT_NAME,
                owner: "runner-test",
                lease_seconds: 60,
                tool_deadline_seconds: None,
                approve_read: true,
                route: RunnerRoute {
                    base_url: "http://127.0.0.1:8080/a b",
                    model_id: "fixture-model",
                    model_version: "1",
                    max_output_tokens: Some(256),
                },
            },
            "base_url",
        ),
        (
            RunnerRequest {
                project_id: "project.a",
                task_id: TASK,
                goal: GOAL,
                project_root: &root,
                report: REPORT_NAME,
                owner: "runner-test",
                lease_seconds: 60,
                tool_deadline_seconds: None,
                approve_read: true,
                route: RunnerRoute {
                    base_url: Box::leak(server.base_url().into_boxed_str()),
                    model_id: "fixture-model",
                    model_version: "1",
                    max_output_tokens: Some(256),
                },
            },
            "project_id",
        ),
    ];
    for (req, label) in cases {
        let error = run_next_task(
            &mut orch,
            &req,
            file_job(&root, None),
            clock.clone(),
            &redactor,
        )
        .expect_err("invalid input must fail");
        assert_eq!(error.label(), label);
    }
    assert_eq!(server.request_count(), 0);
    assert!(orch.database().get_task(PROJECT, TASK).is_err());
}

struct SwitchClock(AtomicI64);

impl SwitchClock {
    fn set(&self, now: i64) {
        self.0.store(now, Ordering::SeqCst);
    }
}

impl Clock for SwitchClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

#[test]
fn lease_expiring_during_tool_blocks_confirm_and_completion_checkpoint() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let switch = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let clock: Arc<dyn Clock> = switch.clone();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::sse(CITATION_TURN.to_vec()),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let clock_for_job = switch.clone();
    let path = root.join(REPORT_NAME);
    let job = ToolJob::InProcess(Box::new(move |ctx: ToolContext| -> Option<Vec<u8>> {
        ctx.started();
        // Simulate a tool that outlives the 60 s lease.
        clock_for_job.set(2_000);
        fs::read(path).ok()
    }));
    let outcome =
        run_next_task(&mut orch, &req, job, clock.clone(), &redactor).expect("run succeeds");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("lease_expired"));
    assert_eq!(outcome.status.as_deref(), Some("running"));
    assert_eq!(outcome.journal_state, Some("dispatched"));
    assert!(outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 2);
    assert_eq!(outcome.checkpoints, 1);
    assert_eq!(outcome.checkpoint_version, Some(1));
    assert!(outcome.answer.is_none());

    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Dispatched);
    let events = replay_events(&orch, TASK);
    assert!(!events.iter().any(|(kind, _)| kind == "effect_confirmed"));
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "checkpoint_saved")
            .count(),
        1
    );
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Running);
}

#[test]
fn project_root_must_match_the_project_id_before_any_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let other_root = dir.path().join("project-b");
    fs::create_dir_all(&other_root).expect("project-b root");
    let canary_report = json!({"test": CANARY, "file": "src/other.rs", "line": 8}).to_string();
    fs::write(other_root.join(REPORT_NAME), canary_report).expect("report");
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = request(&other_root, TASK, &base_url, true);
    let error = run_next_task(
        &mut orch,
        &req,
        file_job(&other_root, None),
        clock.clone(),
        &redactor,
    )
    .expect_err("mismatched project root must fail closed");

    assert_eq!(error.label(), "project_root");
    assert_eq!(server.request_count(), 0);
    assert!(orch.database().get_task(PROJECT, TASK).is_err());
    assert_no_canary_in_db(&db_path, CANARY);
}

#[test]
fn waiting_task_is_not_queued_and_requires_explicit_resume() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("task");
    orch.wait(
        &synapbench_storage::orchestrator::WaitRequest {
            project_id: PROJECT,
            task_id: TASK,
            expected_version: 1,
            reason: WaitReason::Approval,
            resume_policy: ResumePolicy::Manual,
            next_eligible_at: None,
        },
        clock.as_ref(),
        &redactor,
    )
    .expect("wait");
    let idle = FixtureServer::start(Vec::new());
    let base_url = idle.base_url();
    let req = request(&root, TASK, &base_url, true);
    let result = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    );
    match result {
        Err(RunnerError::TaskNotQueued) => {}
        other => panic!("expected TaskNotQueued, got {other:?}"),
    }
    assert_eq!(idle.request_count(), 0);
}
