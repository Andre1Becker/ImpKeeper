use std::fs;
mod support;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::impact::ImpactBudget;
use impkeeper_core::quota::TelemetryLabel;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_orchestrator::runner::{
    RUNNER_CONTRACT_VERSION, RunnerError, RunnerOutcome, RunnerProviderAuth, RunnerRequest,
    RunnerRoute, run_next_task, run_next_task_with_approvals,
};
use impkeeper_orchestrator::{CheckpointDraft, Orchestrator};
use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
use impkeeper_runtime::{MAX_REPORT_BYTES, ToolContext, ToolJob};
use impkeeper_security::approvals::ApprovalStore;
use impkeeper_security::policy::{PolicyEngine, ProjectPolicy};
use impkeeper_storage::{EmergencyTaskRef, JournalState, NewEffect, ReplayOutcome};
use serde_json::json;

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
    let mut orch = Orchestrator::open(db_path, clock, &mut random).expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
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
        provider_auth: RunnerProviderAuth::LoopbackFixture,
        failover: None,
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
fn post_checkpoint_approval_error_blocks_and_releases_runner_lease() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let approvals =
        ApprovalStore::open_durable(&db_path, Box::new(FixedClock::new(1_000)), redactor.clone())
            .expect("open durable approval store");
    let fault = rusqlite::Connection::open(&db_path).expect("open fault injection connection");
    fault
        .execute_batch(
            "CREATE TRIGGER reject_approval_insert BEFORE INSERT ON approvals
             BEGIN SELECT RAISE(ABORT, 'fixture approval failure'); END;",
        )
        .expect("inject approval insert failure");

    let server = FixtureServer::start(vec![FixtureResponse::sse(TOOL_TURN.to_vec())]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let called = Arc::new(AtomicBool::new(false));
    let result = run_next_task_with_approvals(
        &mut orch,
        &req,
        file_job(&root, Some(called.clone())),
        clock.clone(),
        &redactor,
        Some(&approvals),
    );
    assert!(matches!(result, Err(RunnerError::Approval)));
    assert_eq!(server.request_count(), 0);
    assert!(!called.load(Ordering::SeqCst));

    drop(orch);
    let reopened = open_orchestrator(&db_path, clock.as_ref());
    let checkpoints = reopened
        .database()
        .list_checkpoint_history(PROJECT, TASK)
        .expect("history");
    assert_eq!(checkpoints.len(), 1);
    assert_eq!(checkpoints[0].step, 1);
    let task = reopened.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.wait_reason.as_deref(), Some("runner_error"));
    assert!(
        reopened
            .database()
            .get_lease(PROJECT, TASK)
            .expect("lease lookup")
            .is_none()
    );
    assert!(replay_events(&reopened, TASK).contains(&(
        "task_status_changed".into(),
        json!({"from": "running", "to": "blocked", "reason": "runner_error"}),
    )));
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
            task_version: Some(6),
            lease_epoch: Some(1),
            checkpoints: 3,
            checkpoint_version: Some(3),
            journal_state: Some("confirmed"),
            provider_turns: 2,
            tool_dispatched: true,
            injected_quota: false,
            injected_quota_request: None,
            usage_unrecorded: 0,
            usage_unrecorded_label: None,
        }
    );

    assert_eq!(server.request_count(), 2);
    for captured in server.requests() {
        let body = String::from_utf8_lossy(&captured.body);
        assert!(!body.contains(CANARY), "project B canary in provider input");
    }

    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.version, 6);

    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Confirmed);
    let receipt = journal.receipt.expect("receipt");
    assert_eq!(
        receipt,
        json!({"report": {"test": "rejects_empty_name", "file": "src/validation.rs", "line": 27}})
    );
    let steps: Vec<i64> = orch
        .database()
        .list_checkpoint_history(PROJECT, TASK)
        .expect("history")
        .into_iter()
        .map(|checkpoint| checkpoint.step)
        .collect();
    assert_eq!(steps, vec![1, 2, 3]);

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
        3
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
    assert_eq!(second.task_version, Some(6));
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

/// ADR 0160 same-second boundary: a runner tick in the emergency-stop
/// activation second (the stop is already released again) refuses to submit a
/// dead-on-arrival approval, spends no provider turn and parks the task in the
/// normal waiting-for-approval state. After the clock second advances, a
/// resumed tick submits a fresh post-stop approval and makes exactly one
/// provider request before waiting for the owner again.
#[test]
fn same_second_emergency_stop_refusal_waits_then_resumes_after_the_second_advances() {
    struct SharedClock(Arc<FixedClock>);
    impl Clock for SharedClock {
        fn now_unix_seconds(&self) -> i64 {
            self.0.now_unix_seconds()
        }
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("create task");
    // Activate the stop at 1000 and release the task in that very second:
    // the watermark is 1000 and the task is selectable again.
    let activated = orch
        .database_mut()
        .activate_emergency_stop("owner", clock.as_ref())
        .expect("activate stop");
    orch.database_mut()
        .release_emergency_stop(
            "owner",
            activated.state.version,
            &[EmergencyTaskRef {
                project_id: PROJECT.into(),
                task_id: TASK.into(),
            }],
            clock.as_ref(),
        )
        .expect("release stop");
    let approvals = ApprovalStore::open_durable(
        &db_path,
        Box::new(SharedClock(Arc::clone(&fixed))),
        redactor.clone(),
    )
    .expect("open durable approvals");
    let server = FixtureServer::start(vec![FixtureResponse::sse(TOOL_TURN.to_vec())]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, false);

    // Tick 1 in the activation second: no provider request, no dead pending
    // approval row, and the task waits for approval instead of blocking.
    let first = run_next_task_with_approvals(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
        Some(&approvals),
    )
    .expect("same-second tick succeeds");
    assert_eq!(first.outcome, "waiting");
    assert_eq!(first.status.as_deref(), Some("waiting"));
    assert_eq!(first.reason.as_deref(), Some("approval"));
    assert_eq!(first.wait_reason.as_deref(), Some("approval"));
    assert_eq!(first.provider_turns, 0);
    assert_eq!(server.request_count(), 0);
    assert!(
        approvals.try_list_pending().expect("pending").is_empty(),
        "no dead-on-arrival pending approval is inserted"
    );
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Waiting);
    assert_eq!(task.wait_reason.as_deref(), Some("approval"));
    assert_eq!(task.resume_policy, ResumePolicy::Manual);

    // Tick 2 after the clock second advances: the task is resumed by the
    // owner, creates one fresh post-stop pending approval and spends exactly
    // one provider request before returning to the normal approval wait.
    fixed.set(1_001);
    let resumed = orch
        .resume(PROJECT, TASK, task.version, clock.as_ref(), &redactor)
        .expect("resume waiting task");
    assert_eq!(resumed.status, TaskStatus::Queued);
    let second = run_next_task_with_approvals(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
        Some(&approvals),
    )
    .expect("post-second tick succeeds");
    assert_eq!(second.outcome, "waiting");
    assert_eq!(second.reason.as_deref(), Some("approval"));
    assert_eq!(second.wait_reason.as_deref(), Some("approval"));
    assert_eq!(second.provider_turns, 1);
    assert_eq!(server.request_count(), 1);
    let pending = approvals.try_list_pending().expect("pending");
    assert_eq!(pending.len(), 1, "one fresh post-stop pending approval");
    assert_eq!(pending[0].created_at, 1_001);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Waiting);
    assert_eq!(task.resume_policy, ResumePolicy::Manual);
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
fn citation_mismatch_after_confirmed_read_finishes_failed_with_confirmed_effect() {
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
    assert_eq!(outcome.status.as_deref(), Some("failed"));
    assert_eq!(outcome.wait_reason, None);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert!(outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 2);
    assert_eq!(outcome.checkpoints, 2);
    assert_eq!(outcome.checkpoint_version, Some(2));
    assert!(outcome.answer.is_none());

    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Confirmed);
    let events = replay_events(&orch, TASK);
    assert!(
        events.iter().any(|(kind, _)| kind == "effect_confirmed"),
        "missing confirmation event"
    );
    assert!(
        !events.iter().any(
            |(kind, payload)| kind == "task_status_changed" && payload["reason"] == "completed"
        )
    );
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Failed);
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
fn dispatched_journal_without_confirmation_is_marked_uncertain_without_second_read() {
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
    assert_eq!(outcome.reason.as_deref(), Some("reconciliation_required"));
    assert_eq!(outcome.status.as_deref(), Some("reconciling"));
    assert_eq!(outcome.journal_state, Some("uncertain"));
    assert_eq!(
        outcome.wait_reason.as_deref(),
        Some("reconciliation_required")
    );
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 0);
    assert_eq!(outcome.checkpoints, 0);
    assert_eq!(outcome.lease_epoch, Some(1));
    assert_eq!(outcome.task_version, Some(3));
    assert!(!read.load(Ordering::SeqCst), "duplicate dispatch happened");
    assert_eq!(server.request_count(), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Reconciling);
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Uncertain);
    let events = replay_events(&orch, TASK);
    assert!(events.iter().any(|(kind, payload)| {
        kind == "effect_uncertain" && payload["reason"] == "read_back_unavailable"
    }));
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
    assert_eq!(task.resume_policy, ResumePolicy::Auto);
}

#[test]
fn quota_exhausted_without_a_due_time_stays_manual() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![FixtureResponse::json(
        402,
        &json!({"error": {"code": "insufficient_quota", "message": "no credit"}}),
    )]);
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
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(outcome.reason.as_deref(), Some("quota_exhausted"));
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Waiting);
    assert_eq!(task.wait_reason.as_deref(), Some("quota"));
    assert_eq!(task.next_eligible_at, None);
    assert_eq!(task.resume_policy, ResumePolicy::Manual);
}

#[test]
fn quota_wait_resume_policy_requires_a_future_due_time() {
    for retry_after in ["0", "1"] {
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
            .with_header("Retry-After", retry_after),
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
        assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
        let task = orch.database().get_task(PROJECT, TASK).expect("task");
        assert_eq!(task.status, TaskStatus::Waiting);
        let expected_due = 1_000 + retry_after.parse::<i64>().expect("seconds");
        assert_eq!(task.next_eligible_at, Some(expected_due));
        if expected_due > 1_000 {
            assert_eq!(task.resume_policy, ResumePolicy::Auto);
        } else {
            // A due time at or before now is never auto-resumable: it would
            // wake on the very next tick without a new provider signal.
            assert_eq!(task.resume_policy, ResumePolicy::Manual);
        }
    }
}

#[test]
fn quota_wait_with_a_past_reset_header_stays_manual() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(2_000_000_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::json(
            429,
            &json!({"error": {"code": "rate_limit_exceeded", "message": "slow down"}}),
        )
        .with_header("x-ratelimit-reset-at", "1999999990"),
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
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Waiting);
    assert_eq!(task.next_eligible_at, Some(1_999_999_990));
    assert_eq!(task.resume_policy, ResumePolicy::Manual);
}

#[test]
fn provider_wait_in_continuation_keeps_confirmed_effect_and_waits() {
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

    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.reason.as_deref(), Some("rate_limited"));
    assert_eq!(outcome.status.as_deref(), Some("waiting"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert!(outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 2);
    assert_eq!(outcome.checkpoints, 2);
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Confirmed);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Waiting);
    assert_eq!(task.wait_reason.as_deref(), Some("quota"));
    assert_eq!(task.next_eligible_at, Some(1_012));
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
        provider_auth: RunnerProviderAuth::LoopbackFixture,
        failover: None,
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
fn registered_canary_in_read_result_fails_closed_before_confirmation() {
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
        provider_auth: RunnerProviderAuth::LoopbackFixture,
        failover: None,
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
    assert_eq!(outcome.status.as_deref(), Some("running"));
    assert_eq!(outcome.journal_state, Some("dispatched"));
    assert!(outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(outcome.checkpoints, 1);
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
                provider_auth: RunnerProviderAuth::LoopbackFixture,
                failover: None,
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
                provider_auth: RunnerProviderAuth::LoopbackFixture,
                failover: None,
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
                provider_auth: RunnerProviderAuth::LoopbackFixture,
                failover: None,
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
                provider_auth: RunnerProviderAuth::LoopbackFixture,
                failover: None,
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
                provider_auth: RunnerProviderAuth::LoopbackFixture,
                failover: None,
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
    assert_eq!(outcome.reason.as_deref(), Some("lease_lost"));
    assert_eq!(outcome.status.as_deref(), Some("running"));
    assert_eq!(outcome.journal_state, Some("dispatched"));
    assert!(outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 1);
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
        &impkeeper_storage::orchestrator::WaitRequest {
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

/// Drives one fresh runner invocation into a continuation quota wait, then
/// resumes and claims the task with another worker's lease, so the durable
/// state equals a worker killed after the confirmed report read: task
/// `running`, lease active until the clock advances, journal confirmed with
/// the report receipt and the step-2 checkpoint retained.
fn crashed_after_confirmed_read(
    orch: &mut Orchestrator,
    root: &Path,
    switch: &Arc<SwitchClock>,
    redactor: &Redactor,
) {
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::json(
            429,
            &json!({"error": {"code": "rate_limit_exceeded", "message": "slow down"}}),
        )
        .with_header("Retry-After", "12"),
    ]);
    let base_url = server.base_url();
    let clock: Arc<dyn Clock> = switch.clone();
    let req = request(root, TASK, &base_url, true);
    let outcome = run_next_task(orch, &req, file_job(root, None), clock.clone(), redactor)
        .expect("phase a run");
    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.journal_state, Some("confirmed"));
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    orch.resume(PROJECT, TASK, task.version, switch.as_ref(), redactor)
        .expect("resume");
    let claimed = orch
        .claim_next(PROJECT, "crashed-worker", 60, switch.as_ref(), redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claimed.task.status, TaskStatus::Running);
}

fn checkpoint_steps(orch: &Orchestrator) -> Vec<i64> {
    orch.database()
        .list_checkpoint_history(PROJECT, TASK)
        .expect("history")
        .into_iter()
        .map(|checkpoint| checkpoint.step)
        .collect()
}

#[test]
fn continuation_quota_wait_resumes_from_confirmed_citation() {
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
    .expect("phase a run");
    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(outcome.checkpoints, 2);

    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    orch.resume(PROJECT, TASK, task.version, clock.as_ref(), &redactor)
        .expect("resume");
    fs::remove_file(root.join(REPORT_NAME)).expect("remove report");
    let server = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let base_url = server.base_url();
    let read = Arc::new(AtomicBool::new(false));
    let req = request(&root, TASK, &base_url, false);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, Some(read.clone())),
        clock.clone(),
        &redactor,
    )
    .expect("resumed run");
    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.provider_turns, 1);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.checkpoints, 1);
    assert_eq!(outcome.checkpoint_version, Some(3));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert!(!read.load(Ordering::SeqCst), "report was read again");
    assert_eq!(server.request_count(), 1);
    assert_eq!(checkpoint_steps(&orch), vec![1, 2, 3]);
}

#[test]
fn killed_after_confirmed_read_resumes_continuation_without_a_second_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let switch = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let clock: Arc<dyn Clock> = switch.clone();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    crashed_after_confirmed_read(&mut orch, &root, &switch, &redactor);
    switch.set(1_100);
    fs::remove_file(root.join(REPORT_NAME)).expect("remove report");

    let server = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let base_url = server.base_url();
    let read = Arc::new(AtomicBool::new(false));
    let req = request(&root, TASK, &base_url, false);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, Some(read.clone())),
        clock.clone(),
        &redactor,
    )
    .expect("resumed run");

    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.status.as_deref(), Some("completed"));
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.provider_turns, 1);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.checkpoints, 1);
    assert_eq!(outcome.checkpoint_version, Some(3));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(outcome.lease_epoch, Some(3));
    assert!(!read.load(Ordering::SeqCst), "report was read again");
    assert_eq!(server.request_count(), 1);

    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(outcome.task_version, Some(task.version));
    let steps = checkpoint_steps(&orch);
    assert_eq!(steps, vec![1, 2, 3]);
    let events = replay_events(&orch, TASK);
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "effect_prepared")
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "effect_confirmed")
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "checkpoint_saved")
            .count(),
        3
    );
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Confirmed);
    assert!(
        orch.database()
            .get_journal(&format!("{PROJECT}:{TASK}:attempt2:read_test_report"))
            .is_err(),
        "resume must stay on the same attempt effect key"
    );
}

#[test]
fn killed_after_completion_checkpoint_finishes_without_a_provider_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let switch = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let clock: Arc<dyn Clock> = switch.clone();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    crashed_after_confirmed_read(&mut orch, &root, &switch, &redactor);
    switch.set(1_100);
    orch.database_mut()
        .reclaim_stale_lease(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("reclaim");
    let claimed = orch
        .claim_next(PROJECT, "second-crashed", 60, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claimed.task.status, TaskStatus::Running);
    let mut completion = CheckpointDraft::minimal(3, GOAL, "complete");
    completion.progress = vec!["report_read".into(), "citation_verified".into()];
    completion.verification = vec!["citation_verified".into()];
    completion.external_effects = vec!["read_test_report".into()];
    orch.checkpoint(PROJECT, TASK, &completion, clock.as_ref(), &redactor)
        .expect("completion checkpoint");
    switch.set(1_200);

    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let read = Arc::new(AtomicBool::new(false));
    let req = request(&root, TASK, &base_url, false);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, Some(read.clone())),
        clock.clone(),
        &redactor,
    )
    .expect("finalize run");

    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.provider_turns, 0);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.checkpoints, 0);
    assert_eq!(outcome.checkpoint_version, Some(3));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(server.request_count(), 0);
    assert!(!read.load(Ordering::SeqCst));
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(checkpoint_steps(&orch), vec![1, 2, 3]);
    let events = replay_events(&orch, TASK);
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "effect_confirmed")
            .count(),
        1
    );
}

#[test]
fn active_lease_fails_closed_without_claim_or_provider_call() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let switch = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let clock: Arc<dyn Clock> = switch.clone();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    crashed_after_confirmed_read(&mut orch, &root, &switch, &redactor);
    let before = orch.database().get_task(PROJECT, TASK).expect("task");

    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("run outcome");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("lease_active"));
    assert_eq!(outcome.status.as_deref(), Some("running"));
    assert_eq!(outcome.task_version, Some(before.version));
    assert_eq!(outcome.provider_turns, 0);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(outcome.checkpoints, 0);
    assert_eq!(server.request_count(), 0);
    let after = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(after.version, before.version);
    assert_eq!(after.status, TaskStatus::Running);
}

#[test]
fn resume_with_mismatched_goal_fails_closed_before_claim() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let switch = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let clock: Arc<dyn Clock> = switch.clone();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    crashed_after_confirmed_read(&mut orch, &root, &switch, &redactor);
    switch.set(1_100);

    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let other_goal = "Read a different report and return its citation.";
    let req = RunnerRequest {
        project_id: PROJECT,
        task_id: TASK,
        goal: other_goal,
        project_root: &root,
        report: REPORT_NAME,
        owner: "runner-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
        route: RunnerRoute {
            base_url: &base_url,
            model_id: "fixture-model",
            model_version: "1",
            max_output_tokens: Some(256),
        },
        provider_auth: RunnerProviderAuth::LoopbackFixture,
        failover: None,
    };
    let read = Arc::new(AtomicBool::new(false));
    let error = run_next_task(
        &mut orch,
        &req,
        file_job(&root, Some(read.clone())),
        clock.clone(),
        &redactor,
    )
    .expect_err("goal mismatch must fail closed");

    assert_eq!(error.label(), "resume_goal_mismatch");
    assert_eq!(server.request_count(), 0);
    assert!(!read.load(Ordering::SeqCst));
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Queued);
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none(),
        "no claim may follow a refused resume"
    );
    let events = replay_events(&orch, TASK);
    assert!(
        !events
            .iter()
            .any(|(kind, payload)| kind == "checkpoint_saved" && payload["step"] == 3),
        "no completion checkpoint may be written"
    );
}

#[test]
fn resume_with_mismatched_report_binding_fails_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let switch = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let clock: Arc<dyn Clock> = switch.clone();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    crashed_after_confirmed_read(&mut orch, &root, &switch, &redactor);
    switch.set(1_100);

    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = RunnerRequest {
        project_id: PROJECT,
        task_id: TASK,
        goal: GOAL,
        project_root: &root,
        report: "other-report.json",
        owner: "runner-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
        route: RunnerRoute {
            base_url: &base_url,
            model_id: "fixture-model",
            model_version: "1",
            max_output_tokens: Some(256),
        },
        provider_auth: RunnerProviderAuth::LoopbackFixture,
        failover: None,
    };
    let error = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect_err("report binding mismatch must fail closed");

    assert_eq!(error.label(), "resume_binding_mismatch");
    assert_eq!(server.request_count(), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Queued);
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none(),
        "no claim may follow a refused resume"
    );
}

#[test]
fn resume_without_retained_checkpoint_fails_closed() {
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
    let payload = json!({"project": PROJECT, "report": REPORT_NAME});
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: TASK,
                idem_key: &idem_key,
                effect_id: &idem_key,
                payload: &payload,
            },
            clock.as_ref(),
            &redactor,
        )
        .expect("prepare");
    orch.database_mut()
        .mark_dispatched(&idem_key, clock.as_ref(), &redactor)
        .expect("mark dispatched");
    let receipt =
        json!({"report": {"test": "rejects_empty_name", "file": "src/validation.rs", "line": 27}});
    orch.database_mut()
        .confirm_effect(&idem_key, &receipt, clock.as_ref(), &redactor)
        .expect("confirm");

    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, false);
    let error = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect_err("missing checkpoint must fail closed");

    assert_eq!(error.label(), "resume_checkpoint_missing");
    assert_eq!(server.request_count(), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Queued);
    assert_eq!(task.version, 1);
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none(),
        "no claim may follow a refused resume"
    );
}

#[test]
fn registered_canary_in_formatted_answer_fails_closed_after_confirmed_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let canary = "failed at";
    let redactor = Redactor::new([canary]).expect("redactor");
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

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("redaction_failed"));
    assert_eq!(outcome.status.as_deref(), Some("failed"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert!(outcome.answer.is_none());
    let serialized = serde_json::to_string(&outcome).expect("outcome json");
    assert!(!serialized.contains(canary));
    assert_no_canary_in_db(&db_path, canary);
}

#[test]
fn prepared_journal_with_mismatched_binding_fails_closed_before_claim() {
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
    let payload = json!({"project": PROJECT, "report": REPORT_NAME});
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: TASK,
                idem_key: &idem_key,
                effect_id: &idem_key,
                payload: &payload,
            },
            clock.as_ref(),
            &redactor,
        )
        .expect("prepare");

    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = RunnerRequest {
        project_id: PROJECT,
        task_id: TASK,
        goal: GOAL,
        project_root: &root,
        report: "other-report.json",
        owner: "runner-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
        route: RunnerRoute {
            base_url: &base_url,
            model_id: "fixture-model",
            model_version: "1",
            max_output_tokens: Some(256),
        },
        provider_auth: RunnerProviderAuth::LoopbackFixture,
        failover: None,
    };
    let read = Arc::new(AtomicBool::new(false));
    let error = run_next_task(
        &mut orch,
        &req,
        file_job(&root, Some(read.clone())),
        clock.clone(),
        &redactor,
    )
    .expect_err("prepared binding mismatch must fail closed");

    assert_eq!(error.label(), "resume_binding_mismatch");
    assert_eq!(server.request_count(), 0);
    assert!(!read.load(Ordering::SeqCst));
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Queued);
    assert_eq!(task.version, 1);
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none(),
        "no claim may follow a refused prepared binding"
    );
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Prepared);
}

#[test]
fn prepared_journal_with_matching_binding_runs_fresh_with_one_prepared_event() {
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
    let payload = json!({"project": PROJECT, "report": REPORT_NAME});
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: TASK,
                idem_key: &idem_key,
                effect_id: &idem_key,
                payload: &payload,
            },
            clock.as_ref(),
            &redactor,
        )
        .expect("prepare");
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

    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.checkpoints, 3);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(server.request_count(), 2);
    let events = replay_events(&orch, TASK);
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "effect_prepared")
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "effect_confirmed")
            .count(),
        1
    );
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Confirmed);
}

#[test]
fn journal_payload_redaction_change_fails_closed_before_prepare() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::new(["report.json"]).expect("redactor");
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![FixtureResponse::sse(TOOL_TURN.to_vec())]);
    let base_url = server.base_url();
    let read = Arc::new(AtomicBool::new(false));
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
    assert_eq!(outcome.reason.as_deref(), Some("redaction_failed"));
    assert_eq!(outcome.status.as_deref(), Some("failed"));
    assert_eq!(outcome.journal_state, None);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(outcome.checkpoints, 1);
    assert_eq!(server.request_count(), 1);
    assert!(
        !read.load(Ordering::SeqCst),
        "report I/O after redaction refusal"
    );
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert!(orch.database().get_journal(&idem_key).is_err());
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Failed);
}

/// The fixture turn plus the usage chunk an OpenAI-compatible provider sends.
fn with_usage(turn: &[u8], input: u64, output: u64) -> FixtureResponse {
    let chunk = json!({"choices": [], "usage": {
        "prompt_tokens": input,
        "completion_tokens": output,
        "total_tokens": input + output,
    }});
    let body = String::from_utf8_lossy(turn)
        .replace("data: [DONE]", &format!("data: {chunk}\n\ndata: [DONE]"));
    FixtureResponse::sse(body.into_bytes())
}

/// `(input, output)` of every stored record, asserting the fixed labels and
/// that no cost or price is invented.
fn recorded_usage(orch: &Orchestrator) -> Vec<(u64, u64)> {
    orch.list_cost_evidence(PROJECT, 0, 256)
        .expect("cost evidence")
        .into_iter()
        .map(|record| {
            assert_eq!(record.token_label, TelemetryLabel::ProviderReported);
            assert_eq!(record.cost_label, TelemetryLabel::Unknown);
            assert_eq!(record.cost_micros, None);
            assert_eq!(record.pricing_snapshot_version, None);
            (
                record.input_tokens.expect("input"),
                record.output_tokens.expect("output"),
            )
        })
        .collect()
}

/// One runner invocation against a fresh fixture provider.
fn invoke(
    orch: &mut Orchestrator,
    root: &Path,
    clock: &Arc<dyn Clock>,
    approve: bool,
    replies: Vec<FixtureResponse>,
) -> (RunnerOutcome, usize) {
    let server = FixtureServer::start(replies);
    let base_url = server.base_url();
    let req = request(root, TASK, &base_url, approve);
    let outcome = run_next_task(
        orch,
        &req,
        file_job(root, None),
        clock.clone(),
        &Redactor::empty(),
    )
    .expect("run");
    let requests = server.request_count();
    (outcome, requests)
}

fn usage_fixture() -> (tempfile::TempDir, PathBuf, PathBuf, Arc<dyn Clock>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    (dir, db_path, root, clock)
}

#[test]
fn each_provider_turn_with_usage_is_recorded_exactly_once() {
    let (_dir, db_path, root, clock) = usage_fixture();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let (outcome, _) = invoke(
        &mut orch,
        &root,
        &clock,
        true,
        vec![
            with_usage(TOOL_TURN, 11, 7),
            with_usage(CITATION_TURN, 23, 5),
        ],
    );
    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.usage_unrecorded, 0);
    assert_eq!(recorded_usage(&orch), vec![(11, 7), (23, 5)]);

    // A replayed invocation and a reopened store add nothing.
    drop(orch);
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let (again, requests) = invoke(&mut orch, &root, &clock, true, vec![]);
    assert_eq!(again.outcome, "no_eligible_task");
    assert_eq!(requests, 0);
    assert_eq!(recorded_usage(&orch), vec![(11, 7), (23, 5)]);
}

#[test]
fn missing_usage_records_nothing() {
    let (_dir, db_path, root, clock) = usage_fixture();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let (outcome, _) = invoke(
        &mut orch,
        &root,
        &clock,
        true,
        vec![
            FixtureResponse::sse(TOOL_TURN.to_vec()),
            FixtureResponse::sse(CITATION_TURN.to_vec()),
        ],
    );
    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.usage_unrecorded, 0);
    assert_eq!(recorded_usage(&orch), vec![]);
}

#[test]
fn usage_of_a_failing_turn_is_kept() {
    let (_dir, db_path, root, clock) = usage_fixture();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let (outcome, _) = invoke(
        &mut orch,
        &root,
        &clock,
        true,
        vec![
            with_usage(TOOL_TURN, 11, 7),
            with_usage(&mismatch_turn(), 23, 5),
        ],
    );
    assert_eq!(outcome.outcome, "failed");
    assert_eq!(recorded_usage(&orch), vec![(11, 7), (23, 5)]);
}

#[test]
fn approval_resume_records_only_the_turns_actually_made() {
    let (_dir, db_path, root, clock) = usage_fixture();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let (waiting, _) = invoke(
        &mut orch,
        &root,
        &clock,
        false,
        vec![with_usage(TOOL_TURN, 11, 7)],
    );
    assert_eq!(waiting.outcome, "waiting");
    assert_eq!(recorded_usage(&orch), vec![(11, 7)]);

    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    orch.resume(
        PROJECT,
        TASK,
        task.version,
        clock.as_ref(),
        &Redactor::empty(),
    )
    .expect("resume");
    let (done, _) = invoke(
        &mut orch,
        &root,
        &clock,
        true,
        vec![
            with_usage(TOOL_TURN, 13, 3),
            with_usage(CITATION_TURN, 23, 5),
        ],
    );
    assert_eq!(done.outcome, "completed");
    assert_eq!(recorded_usage(&orch), vec![(11, 7), (13, 3), (23, 5)]);
}

#[test]
fn resumed_continuation_adds_one_record_to_the_retained_one() {
    let (_dir, db_path, root, clock) = usage_fixture();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let (waiting, _) = invoke(
        &mut orch,
        &root,
        &clock,
        true,
        vec![
            with_usage(TOOL_TURN, 11, 7),
            FixtureResponse::json(
                429,
                &json!({"error": {"code": "rate_limit_exceeded", "message": "slow down"}}),
            )
            .with_header("Retry-After", "12"),
        ],
    );
    assert_eq!(waiting.outcome, "waiting");
    assert_eq!(recorded_usage(&orch), vec![(11, 7)]);

    drop(orch);
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    orch.resume(
        PROJECT,
        TASK,
        task.version,
        clock.as_ref(),
        &Redactor::empty(),
    )
    .expect("resume");
    let (done, _) = invoke(
        &mut orch,
        &root,
        &clock,
        false,
        vec![with_usage(CITATION_TURN, 23, 5)],
    );
    assert_eq!(done.outcome, "completed");
    assert_eq!(recorded_usage(&orch), vec![(11, 7), (23, 5)]);
}

#[test]
fn refused_usage_write_is_reported_and_repeats_nothing() {
    let (_dir, db_path, root, clock) = usage_fixture();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    rusqlite::Connection::open(&db_path)
        .expect("fault connection")
        .execute_batch(
            "CREATE TRIGGER reject_usage BEFORE INSERT ON events
             WHEN NEW.type = 'cost_evidence_recorded'
             BEGIN SELECT RAISE(ABORT, 'fixture usage failure'); END;",
        )
        .expect("inject usage write failure");
    let (outcome, requests) = invoke(
        &mut orch,
        &root,
        &clock,
        true,
        vec![
            with_usage(TOOL_TURN, 11, 7),
            with_usage(CITATION_TURN, 23, 5),
        ],
    );
    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.usage_unrecorded, 2);
    assert_eq!(outcome.usage_unrecorded_label, Some("storage_error"));
    assert_eq!(
        serde_json::to_value(&outcome).expect("json")["usage_unrecorded"],
        2
    );
    assert_eq!(requests, 2);
    assert_eq!(recorded_usage(&orch), vec![]);
    let effects = replay_events(&orch, TASK)
        .iter()
        .filter(|(kind, _)| kind == "effect_dispatched")
        .count();
    assert_eq!(effects, 1);
}

/// Counts the storage contract refuses (reasoning above output) are never
/// reshaped into a stored record.
#[test]
fn inconsistent_provider_counts_are_reported_as_unrecorded() {
    let (_dir, db_path, root, clock) = usage_fixture();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let body = String::from_utf8_lossy(TOOL_TURN).replace(
        "data: [DONE]",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":1,\
         \"completion_tokens_details\":{\"reasoning_tokens\":9}}}\n\ndata: [DONE]",
    );
    let (outcome, _) = invoke(
        &mut orch,
        &root,
        &clock,
        true,
        vec![
            FixtureResponse::sse(body.into_bytes()),
            with_usage(CITATION_TURN, 23, 5),
        ],
    );
    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.usage_unrecorded, 1);
    assert_eq!(outcome.usage_unrecorded_label, Some("telemetry_tokens"));
    assert_eq!(recorded_usage(&orch), vec![(23, 5)]);
}

#[test]
fn usage_reported_before_a_broken_stream_is_kept() {
    let (_dir, db_path, root, clock) = usage_fixture();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let cut = String::from_utf8_lossy(TOOL_TURN).replace(
        "data: [DONE]",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":11,\"completion_tokens\":7}}",
    );
    let (outcome, requests) = invoke(
        &mut orch,
        &root,
        &clock,
        true,
        vec![FixtureResponse::sse(cut.into_bytes())],
    );
    assert_eq!(outcome.outcome, "failed");
    assert_eq!(requests, 1);
    assert_eq!(recorded_usage(&orch), vec![(11, 7)]);
}

/// The usage record is stamped on the same raw clock as the neighbouring
/// runner events, so a durable watermark ahead of the wall clock neither makes
/// the task unreportable nor moves.
#[test]
fn usage_under_an_ahead_clock_watermark_keeps_the_task_reportable() {
    let (_dir, db_path, root, clock) = usage_fixture();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let connection = rusqlite::Connection::open(&db_path).expect("watermark connection");
    connection
        .execute(
            "INSERT OR REPLACE INTO clock_watermark (name, high_water, updated_at)
             VALUES ('wall_clock', 1005, 1005)",
            [],
        )
        .expect("advance watermark");
    let (outcome, _) = invoke(
        &mut orch,
        &root,
        &clock,
        true,
        vec![
            with_usage(TOOL_TURN, 11, 7),
            with_usage(CITATION_TURN, 23, 5),
        ],
    );
    assert_eq!(outcome.outcome, "completed");
    assert_eq!(recorded_usage(&orch), vec![(11, 7), (23, 5)]);
    orch.task_usage_report(PROJECT, TASK)
        .expect("usage report stays readable");
    assert_eq!(orch.clock_watermark().expect("watermark"), 1005);
}

/// A finalization from the completion checkpoint makes no provider request and
/// adds no record.
#[test]
fn checkpoint_finalization_adds_no_usage_record() {
    let (_dir, db_path, root, clock) = usage_fixture();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let fault = rusqlite::Connection::open(&db_path).expect("fault connection");
    fault
        .execute_batch(
            "CREATE TRIGGER reject_completion BEFORE UPDATE OF status ON tasks
             WHEN NEW.status = 'completed'
             BEGIN SELECT RAISE(ABORT, 'fixture completion failure'); END;",
        )
        .expect("inject completion failure");
    let server = FixtureServer::start(vec![
        with_usage(TOOL_TURN, 11, 7),
        with_usage(CITATION_TURN, 23, 5),
    ]);
    let base_url = server.base_url();
    run_next_task(
        &mut orch,
        &request(&root, TASK, &base_url, true),
        file_job(&root, None),
        clock.clone(),
        &Redactor::empty(),
    )
    .expect_err("completion write fails after the step-3 checkpoint");
    assert_eq!(checkpoint_steps(&orch), vec![1, 2, 3]);
    assert_eq!(recorded_usage(&orch), vec![(11, 7), (23, 5)]);

    fault
        .execute_batch("DROP TRIGGER reject_completion;")
        .expect("drop trigger");
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    orch.resume(
        PROJECT,
        TASK,
        task.version,
        clock.as_ref(),
        &Redactor::empty(),
    )
    .expect("resume");
    let (done, requests) = invoke(&mut orch, &root, &clock, false, vec![]);
    assert_eq!(done.outcome, "completed");
    assert_eq!(done.provider_turns, 0);
    assert_eq!(requests, 0);
    assert_eq!(recorded_usage(&orch), vec![(11, 7), (23, 5)]);
}

fn impact_policy(max_distinct_targets: u32) -> PolicyEngine {
    let mut policy = PolicyEngine::new();
    policy.set_project_policy(
        PROJECT,
        ProjectPolicy {
            impact_budget: Some(ImpactBudget {
                max_changed_files: 0,
                max_external_effects: 0,
                max_distinct_targets,
            }),
            ..ProjectPolicy::default()
        },
    );
    policy
}

#[test]
fn impact_budget_admits_the_read_within_the_bound() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&dir.path().join("runner.sqlite"), clock.as_ref());
    orch.set_host_policy(impact_policy(1));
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
    .expect("run");
    assert_eq!(outcome.outcome, "completed");
    let ledger = orch.list_impact_ledger(PROJECT, TASK).expect("ledger");
    assert_eq!(ledger.len(), 1);
    assert_eq!(ledger[0].state, "committed");
}

#[test]
fn over_budget_read_waits_without_dispatch_until_approval_and_resume() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::sse(CITATION_TURN.to_vec()),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let called = Arc::new(AtomicBool::new(false));
    let run = |orch: &mut Orchestrator| {
        run_next_task(
            orch,
            &req,
            file_job(&root, Some(called.clone())),
            clock.clone(),
            &redactor,
        )
        .expect("run")
    };
    let resume = |orch: &mut Orchestrator| {
        let version = orch
            .database()
            .get_task(PROJECT, TASK)
            .expect("task")
            .version;
        orch.resume(PROJECT, TASK, version, clock.as_ref(), &redactor)
            .expect("resume");
    };

    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.set_host_policy(impact_policy(0));
    // Without an approval, neither the first run nor a bare resume dispatches.
    for round in 0..2 {
        if round == 1 {
            resume(&mut orch);
        }
        let parked = run(&mut orch);
        assert_eq!(parked.outcome, "waiting");
        assert_eq!(parked.wait_reason.as_deref(), Some("budget"));
        assert!(!parked.tool_dispatched);
    }
    assert_eq!(server.request_count(), 0);
    assert!(!called.load(Ordering::SeqCst));

    let approvals =
        ApprovalStore::open_durable(&db_path, Box::new(FixedClock::new(1_000)), redactor.clone())
            .expect("approval store");
    let events = replay_events(&orch, TASK);
    let ids: Vec<&str> = events
        .iter()
        .filter_map(|(_, payload)| payload.get("approval_id").and_then(|id| id.as_str()))
        .collect();
    // Every park of the same action reuses one pending approval.
    assert!(ids.windows(2).all(|pair| pair[0] == pair[1]));
    let record = approvals.get(ids[0]).expect("pending approval");
    approvals
        .approve(&record.id, &record.scope, "owner", None)
        .expect("owner approve");

    // Restart: a fresh handle on the same store continues the action once.
    drop(orch);
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.set_host_policy(impact_policy(0));
    resume(&mut orch);
    let done = run(&mut orch);
    assert_eq!(done.outcome, "completed");
    assert!(done.tool_dispatched);
    assert_eq!(server.request_count(), 2);
    assert_eq!(run(&mut orch).outcome, "no_eligible_task");
    let ledger = orch.list_impact_ledger(PROJECT, TASK).expect("ledger");
    assert_eq!(ledger.len(), 1);
    assert_eq!(ledger[0].state, "committed");
}

#[test]
fn fork_of_a_confirmed_read_completes_without_a_second_dispatch_after_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let switch = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let clock: Arc<dyn Clock> = switch.clone();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    crashed_after_confirmed_read(&mut orch, &root, &switch, &redactor);
    // Fork the step-1 checkpoint, recorded before the read happened.
    orch.fork_task(
        &impkeeper_orchestrator::ForkRequest {
            project_id: PROJECT,
            origin_task_id: TASK,
            checkpoint_version: 1,
            new_task_id: "task-fork",
            worktree_ref: "worktrees/task-fork",
        },
        &impkeeper_orchestrator::TaskRevalidation::all_clear(),
        None,
        clock.as_ref(),
        &redactor,
    )
    .expect("fork");
    drop(orch);
    fs::remove_file(root.join(REPORT_NAME)).expect("remove report");
    let mut orch = open_orchestrator(&db_path, clock.as_ref());

    let server = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let base_url = server.base_url();
    let read = Arc::new(AtomicBool::new(false));
    let req = request(&root, "task-fork", &base_url, false);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, Some(read.clone())),
        clock.clone(),
        &redactor,
    )
    .expect("fork run");

    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert!(!outcome.tool_dispatched);
    assert!(!read.load(Ordering::SeqCst), "report was read again");
    assert_eq!(server.request_count(), 1);
    let events = replay_events(&orch, "task-fork");
    assert!(events.iter().all(|(kind, _)| !kind.starts_with("effect_")));
}

/// Without an activated setup record the runner refuses before creating,
/// reclaiming, resuming or claiming anything.
#[test]
fn missing_setup_record_refuses_runner_without_any_work() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut random = DeterministicRandom::new(7);
    let mut orch = Orchestrator::open(&db_path, clock.as_ref(), &mut random).expect("open");
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("task");
    let before = orch.database().get_task(PROJECT, TASK).expect("task");
    let events_before = replay_events(&orch, TASK).len();
    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();

    let error = run_next_task(
        &mut orch,
        &request(&root, TASK, &base_url, false),
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect_err("setup refusal");
    assert!(matches!(
        &error,
        RunnerError::Storage(impkeeper_storage::StorageError::SetupIncomplete)
    ));
    assert_eq!(error.label(), "setup.incomplete");
    let after = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(after.status, TaskStatus::Queued);
    assert_eq!(after.version, before.version);
    assert_eq!(after.lease_epoch, before.lease_epoch);
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none()
    );
    assert_eq!(replay_events(&orch, TASK).len(), events_before);

    let fresh_error = run_next_task(
        &mut orch,
        &request(&root, "new-task", &base_url, false),
        file_job(&root, None),
        clock,
        &redactor,
    )
    .expect_err("setup refusal");
    assert_eq!(fresh_error.label(), "setup.incomplete");
    assert!(matches!(
        orch.database().get_task(PROJECT, "new-task"),
        Err(impkeeper_storage::StorageError::TaskNotFound { .. })
    ));
    assert_eq!(server.request_count(), 0);
}
