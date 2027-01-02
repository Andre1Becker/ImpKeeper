//! Fixture-backed runner tests for the FT-01 bounded repository read tool
//! loop (runner contract 41). Every assertion here is fixture/loopback
//! evidence: scripted loopback `FixtureServer` provider turns, no live provider
//! call, no credential and no network beyond loopback.

mod support;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};
use std::thread;
use std::time::Duration;

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::TaskStatus;
use impkeeper_orchestrator::Orchestrator;
use impkeeper_orchestrator::runner::{
    RUNNER_CONTRACT_VERSION, RunnerFailover, RunnerFailoverRoute, RunnerOutcome,
    RunnerProviderAuth, RunnerRequest, RunnerRoute, run_next_task, run_next_task_with_approvals,
};
use impkeeper_orchestrator::{ForkRequest, TaskRevalidation};
use impkeeper_providers::backoff::BackoffPolicy;
use impkeeper_providers::contract::{Effort, ProviderKind, RouteClass};
use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
use impkeeper_providers::quota_failover::{QuotaState, RouteCandidate, RouteRequirements};
use impkeeper_runtime::{
    MAX_REPORT_BYTES, MAX_REPOSITORY_READ_BYTES, READ_REPOSITORY_FILE_TOOL, RepositoryRead,
    ToolContext, ToolJob,
};
use impkeeper_security::approvals::ApprovalStore;
use impkeeper_storage::{JournalState, SteerUpdate};
use serde_json::json;

const PROJECT: &str = "project-a";
const TASK: &str = "task-1";
const REPORT_NAME: &str = "report.json";
const SOURCE_PATH: &str = "src/validation.rs";
const GOAL: &str = "Read a project source file and state which test it declares.";
const ANSWER: &str = "The file declares rejects_empty_name on line 27.";
const SOURCE_CANARY: &str = "WP05_FT01_SOURCE_CANARY_917";
const SOURCE_CONTENT: &str = "fn rejects_empty_name() {\n    // WP05_FT01_SOURCE_CANARY_917\n}\n";
const CHANGED_CONTENT: &str = "CHANGED_AFTER_CONFIRMED_READ_CANARY_641";
const REPORT: &[u8] = include_bytes!("../../../fixtures/wp04/test-report.json");
const REPORT_TOOL_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/tool-turn.sse");
const REPORT_CITATION_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/citation-turn.sse");
const FAILOVER_MODEL: &str = "fixture-model-b";

fn sse_tool_turn(id: &str, path: &str) -> Vec<u8> {
    let text = json!({
        "id": "ft01-tool-turn",
        "choices": [{"delta": {"content": "I will read the file."}}]
    });
    let call = json!({
        "id": "ft01-tool-turn",
        "choices": [{"delta": {"tool_calls": [{
            "index": 0,
            "id": id,
            "function": {
                "name": READ_REPOSITORY_FILE_TOOL,
                "arguments": json!({"path": path}).to_string(),
            }
        }]}}]
    });
    let finish = json!({"choices": [{"finish_reason": "tool_calls"}]});
    format!("data: {text}\n\ndata: {call}\n\ndata: {finish}\n\ndata: [DONE]\n\n").into_bytes()
}

fn sse_text_turn(text: &str) -> Vec<u8> {
    let delta = json!({
        "id": "ft01-answer-turn",
        "choices": [{"delta": {"content": text}}]
    });
    let finish = json!({"choices": [{"finish_reason": "stop"}]});
    format!("data: {delta}\n\ndata: {finish}\n\ndata: [DONE]\n\n").into_bytes()
}

fn quota_error_response() -> FixtureResponse {
    FixtureResponse::json(
        429,
        &json!({"error": {"code": "insufficient_quota", "message": "quota exhausted"}}),
    )
}

struct SharedClock(Arc<FixedClock>);

impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

fn fixed_clock(now: i64) -> (Arc<FixedClock>, Arc<dyn Clock>) {
    let fixed = Arc::new(FixedClock::new(now));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(Arc::clone(&fixed)));
    (fixed, clock)
}

fn open_orchestrator(db_path: &Path, clock: &dyn Clock) -> Orchestrator {
    let mut random = DeterministicRandom::new(7);
    let mut orch = Orchestrator::open(db_path, clock, &mut random).expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn project_root(dir: &Path, source: Option<&str>) -> PathBuf {
    let root = dir.join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    fs::write(root.join(REPORT_NAME), REPORT).expect("report file");
    if let Some(source) = source {
        let path = root.join(SOURCE_PATH);
        fs::create_dir_all(path.parent().expect("source parent")).expect("source dir");
        fs::write(path, source).expect("source file");
    }
    root
}

fn file_job(root: &Path) -> ToolJob {
    let path = root.join(REPORT_NAME);
    ToolJob::InProcess(Box::new(move |ctx: ToolContext| -> Option<Vec<u8>> {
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

fn journal_count(db_path: &Path) -> usize {
    journal_count_for(db_path, TASK)
}

fn journal_count_for(db_path: &Path, task: &str) -> usize {
    let connection = rusqlite::Connection::open(db_path).expect("journal connection");
    connection
        .query_row(
            "SELECT COUNT(*) FROM journal WHERE project_id = ?1 AND task_id = ?2",
            rusqlite::params![PROJECT, task],
            |row| row.get::<_, i64>(0),
        )
        .expect("journal count") as usize
}

fn assert_absent(path: &Path, needle: &str) {
    let mut candidates = vec![path.to_path_buf()];
    candidates.push(PathBuf::from(format!("{}-wal", path.display())));
    candidates.push(PathBuf::from(format!("{}-shm", path.display())));
    for candidate in candidates {
        if let Ok(bytes) = fs::read(&candidate) {
            assert!(
                !bytes
                    .windows(needle.len())
                    .any(|window| window == needle.as_bytes()),
                "found {needle} in {}",
                candidate.display()
            );
        }
    }
}

fn events_json(orch: &Orchestrator) -> String {
    match orch
        .database()
        .replay(PROJECT, TASK, None)
        .expect("replay events")
    {
        impkeeper_storage::ReplayOutcome::Events(page) => {
            serde_json::to_string(&page.events).expect("events json")
        }
        impkeeper_storage::ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

fn checkpoint_states(orch: &Orchestrator) -> Vec<(i64, serde_json::Value)> {
    orch.database()
        .list_checkpoint_history(PROJECT, TASK)
        .expect("checkpoint history")
        .into_iter()
        .map(|checkpoint| (checkpoint.step, checkpoint.state))
        .collect()
}

#[test]
fn repository_read_tool_turn_replays_result_and_completes_with_one_confirmed_effect() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-repository.sqlite");
    let root = project_root(dir.path(), Some(SOURCE_CONTENT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_tool_turn("ft01read1", SOURCE_PATH)),
        FixtureResponse::sse(sse_text_turn(ANSWER)),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("run task");

    assert_eq!(outcome.contract_version, RUNNER_CONTRACT_VERSION);
    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.status.as_deref(), Some("completed"));
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.provider_turns, 2);
    assert_eq!(outcome.checkpoints, 3);
    assert_eq!(outcome.checkpoint_version, Some(3));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert!(outcome.tool_dispatched);
    assert_eq!(outcome.task_version, Some(6));
    assert_eq!(outcome.lease_epoch, Some(1));

    assert_eq!(server.request_count(), 2);
    let requests = server.requests();
    let first = requests[0].body_json().expect("first request body");
    let tool_names: Vec<&str> = first["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    assert_eq!(
        tool_names,
        vec!["read_test_report", READ_REPOSITORY_FILE_TOOL]
    );
    let system = first["messages"][0]["content"]
        .as_str()
        .expect("system text");
    assert!(system.contains(READ_REPOSITORY_FILE_TOOL));
    assert!(system.contains("plain text"));
    let second = requests[1].body_json().expect("second request body");
    let second_tools: Vec<&str> = second["tools"]
        .as_array()
        .expect("re-offered tools")
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    assert_eq!(
        second_tools,
        vec!["read_test_report", READ_REPOSITORY_FILE_TOOL]
    );
    let messages = second["messages"].as_array().expect("messages");
    let roles: Vec<&str> = messages
        .iter()
        .filter_map(|message| message["role"].as_str())
        .collect();
    assert_eq!(roles, vec!["system", "user", "assistant", "tool"]);
    let assistant = &messages[2];
    assert_eq!(assistant["content"], "I will read the file.");
    assert_eq!(assistant["tool_calls"][0]["id"], "ft01read1");
    assert_eq!(
        assistant["tool_calls"][0]["function"]["name"],
        READ_REPOSITORY_FILE_TOOL
    );
    let arguments: serde_json::Value = serde_json::from_str(
        assistant["tool_calls"][0]["function"]["arguments"]
            .as_str()
            .expect("arguments string"),
    )
    .expect("arguments json");
    assert_eq!(arguments, json!({"path": SOURCE_PATH}));
    let tool = &messages[3];
    assert_eq!(tool["tool_call_id"], "ft01read1");
    let payload: RepositoryRead =
        serde_json::from_str(tool["content"].as_str().expect("tool content"))
            .expect("read payload");
    assert_eq!(payload.path, SOURCE_PATH);
    assert_eq!(payload.content, SOURCE_CONTENT);
    assert!(
        tool["content"]
            .as_str()
            .expect("tool content")
            .contains(SOURCE_CANARY)
    );

    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Confirmed);
    assert_eq!(
        journal.receipt,
        Some(json!({"repository_read": {
            "path": SOURCE_PATH,
            "content": SOURCE_CONTENT
        }}))
    );
    assert_eq!(journal_count(&db_path), 1);
    let second_key = format!("{PROJECT}:{TASK}:attempt2:read_test_report");
    assert!(orch.database().get_journal(&second_key).is_err());

    let checkpoints = checkpoint_states(&orch);
    assert_eq!(
        checkpoints
            .iter()
            .map(|(step, _)| *step)
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    for (step, state) in &checkpoints[1..] {
        let progress: Vec<&str> = state["progress"]
            .as_array()
            .expect("progress")
            .iter()
            .filter_map(|item| item.as_str())
            .collect();
        assert!(progress.contains(&"repository_read"), "step {step}");
        assert!(progress.contains(&"path_confined"), "step {step}");
        assert_eq!(
            state["external_effects"],
            json!([READ_REPOSITORY_FILE_TOOL]),
            "step {step}"
        );
    }
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
}

#[test]
fn restart_after_confirmed_repository_read_does_not_repeat_dispatch_or_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-repository-restart.sqlite");
    let root = project_root(dir.path(), Some(SOURCE_CONTENT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_tool_turn("ft01read1", SOURCE_PATH)),
        quota_error_response(),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let first = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("first run");
    assert_eq!(first.outcome, "waiting");
    assert_eq!(first.wait_reason.as_deref(), Some("quota"));
    assert_eq!(first.journal_state, Some("confirmed"));
    assert_eq!(first.provider_turns, 2);
    assert_eq!(first.checkpoints, 2);
    assert_eq!(first.checkpoint_version, Some(2));
    assert!(first.tool_dispatched);
    assert_eq!(server.request_count(), 2);
    assert_eq!(journal_count(&db_path), 1);

    // The confirmed read is retained: a changed file must never be read or
    // reach the resumed provider turn.
    fs::write(root.join(SOURCE_PATH), CHANGED_CONTENT).expect("change source file");
    assert_ne!(SOURCE_CONTENT, CHANGED_CONTENT);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    let resumed = orch
        .resume(PROJECT, TASK, task.version, clock.as_ref(), &redactor)
        .expect("resume waiting task");
    assert_eq!(resumed.status, TaskStatus::Queued);

    let server2 = FixtureServer::start(vec![FixtureResponse::sse(sse_text_turn(ANSWER))]);
    let base_url2 = server2.base_url();
    let req2 = request(&root, TASK, &base_url2, true);
    let second = run_next_task(&mut orch, &req2, file_job(&root), clock.clone(), &redactor)
        .expect("resumed run");
    assert_eq!(second.outcome, "completed");
    assert_eq!(second.answer.as_deref(), Some(ANSWER));
    assert_eq!(second.provider_turns, 1);
    assert_eq!(second.checkpoints, 1);
    assert_eq!(second.checkpoint_version, Some(3));
    assert_eq!(second.journal_state, Some("confirmed"));
    assert!(!second.tool_dispatched);
    assert_eq!(server2.request_count(), 1);
    let requests = server2.requests();
    let body = requests[0].body_json().expect("resumed request body");
    assert!(body.get("tools").is_none());
    let messages = body["messages"].as_array().expect("messages");
    let roles: Vec<&str> = messages
        .iter()
        .filter_map(|message| message["role"].as_str())
        .collect();
    assert_eq!(roles, vec!["system", "user", "assistant", "tool"]);
    assert_eq!(messages[2]["tool_calls"][0]["id"], "synread01");
    assert_eq!(
        messages[2]["tool_calls"][0]["function"]["name"],
        READ_REPOSITORY_FILE_TOOL
    );
    assert_eq!(messages[3]["tool_call_id"], "synread01");
    let content = messages[3]["content"].as_str().expect("tool content");
    assert!(content.contains(SOURCE_CANARY));
    assert!(!content.contains(CHANGED_CONTENT));
    let payload: RepositoryRead = serde_json::from_str(content).expect("read payload");
    assert_eq!(payload.content, SOURCE_CONTENT);
    assert_eq!(journal_count(&db_path), 1);
    let journal = orch
        .database()
        .get_journal(&format!("{PROJECT}:{TASK}:attempt1:read_test_report"))
        .expect("journal");
    assert_eq!(journal.state, JournalState::Confirmed);
    assert_eq!(
        journal.receipt,
        Some(json!({"repository_read": {
            "path": SOURCE_PATH,
            "content": SOURCE_CONTENT
        }}))
    );

    // A restart of the completed task reads and dispatches nothing.
    let server3 = FixtureServer::start(vec![FixtureResponse::sse(sse_text_turn("unused"))]);
    let base_url3 = server3.base_url();
    let req3 = request(&root, TASK, &base_url3, true);
    let third = run_next_task(&mut orch, &req3, file_job(&root), clock.clone(), &redactor)
        .expect("third run");
    assert_eq!(third.outcome, "no_eligible_task");
    assert_eq!(third.status.as_deref(), Some("completed"));
    assert_eq!(third.provider_turns, 0);
    assert!(!third.tool_dispatched);
    assert_eq!(server3.request_count(), 0);
    assert_eq!(journal_count(&db_path), 1);
}

#[test]
fn repository_path_refusals_leave_no_journal_row_and_no_file_content() {
    let outside = tempfile::tempdir().expect("outside tempdir");
    let outside_secret = outside.path().join("secret.txt");
    fs::write(&outside_secret, format!("OUTSIDE_SECRET_{SOURCE_CANARY}")).expect("outside file");
    for (label, path, symlink) in [
        ("read_path_invalid", "/etc/passwd", false),
        ("read_path_invalid", "../secret.txt", false),
        ("read_path_outside_root", "escape.txt", true),
        ("read_file_missing", "src/missing.rs", false),
        ("read_not_a_file", "src", false),
        ("read_file_too_large", "oversize.txt", false),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("runner-refusal.sqlite");
        let root = project_root(dir.path(), Some(SOURCE_CONTENT));
        if symlink {
            std::os::unix::fs::symlink(&outside_secret, root.join("escape.txt"))
                .expect("escape symlink");
        }
        fs::write(
            root.join("oversize.txt"),
            vec![b'a'; MAX_REPOSITORY_READ_BYTES + 1],
        )
        .expect("oversize file");
        let (_fixed, clock) = fixed_clock(1_000);
        let redactor = Redactor::empty();
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        let server = FixtureServer::start(vec![
            FixtureResponse::sse(sse_tool_turn("ft01read1", path)),
            FixtureResponse::sse(sse_text_turn("must not be reached")),
        ]);
        let base_url = server.base_url();
        let req = request(&root, TASK, &base_url, true);
        let outcome = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
            .expect("run task");
        assert_eq!(outcome.outcome, "failed", "{path}");
        assert_eq!(outcome.reason.as_deref(), Some(label), "{path}");
        assert_eq!(outcome.status.as_deref(), Some("failed"), "{path}");
        assert_eq!(outcome.journal_state, None, "{path}");
        assert!(!outcome.tool_dispatched, "{path}");
        assert_eq!(outcome.provider_turns, 1, "{path}");
        assert_eq!(outcome.checkpoints, 1, "{path}");
        assert!(outcome.answer.is_none(), "{path}");
        assert_eq!(server.request_count(), 1, "{path}");
        assert_eq!(journal_count(&db_path), 0, "{path}");
        let rendered = serde_json::to_string(&outcome).expect("outcome json");
        let events = events_json(&orch);
        let request_text = String::from_utf8_lossy(&server.requests()[0].body).into_owned();
        for needle in [SOURCE_CANARY, "OUTSIDE_SECRET"] {
            assert!(!rendered.contains(needle), "{path} outcome leaked {needle}");
            assert!(!events.contains(needle), "{path} events leaked {needle}");
            assert!(
                !request_text.contains(needle),
                "{path} request leaked {needle}"
            );
            assert_absent(&db_path, needle);
        }
    }
}

#[test]
fn repository_binary_content_refusal_returns_fixed_label_without_content_exposure() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-binary.sqlite");
    let root = project_root(dir.path(), None);
    fs::create_dir_all(root.join("src")).expect("src dir");
    let bytes = format!("{SOURCE_CANARY}\0binary_payload_marker").into_bytes();
    fs::write(root.join(SOURCE_PATH), &bytes).expect("binary file");
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_tool_turn("ft01read1", SOURCE_PATH)),
        FixtureResponse::sse(sse_text_turn("must not be reached")),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("run task");
    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("read_file_binary"));
    assert_eq!(outcome.status.as_deref(), Some("reconciling"));
    assert_eq!(
        outcome.wait_reason.as_deref(),
        Some("reconciliation_required")
    );
    assert_eq!(outcome.journal_state, Some("uncertain"));
    assert!(outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(outcome.checkpoints, 1);
    assert!(outcome.answer.is_none());
    assert_eq!(server.request_count(), 1);
    assert_eq!(journal_count(&db_path), 1);
    let journal = orch
        .database()
        .get_journal(&format!("{PROJECT}:{TASK}:attempt1:read_test_report"))
        .expect("journal");
    assert_eq!(journal.state, JournalState::Uncertain);
    assert_eq!(journal.receipt, None);
    let rendered = serde_json::to_string(&outcome).expect("outcome json");
    let events = events_json(&orch);
    for needle in [SOURCE_CANARY, "binary_payload_marker"] {
        assert!(!rendered.contains(needle));
        assert!(!events.contains(needle));
        assert_absent(&db_path, needle);
    }
}

#[test]
fn fifth_tool_call_after_four_reads_refuses_tool_turn_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-limit.sqlite");
    let root = project_root(dir.path(), Some(SOURCE_CONTENT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_tool_turn("ft01read1", SOURCE_PATH)),
        FixtureResponse::sse(sse_tool_turn("ft01read2", SOURCE_PATH)),
        FixtureResponse::sse(sse_tool_turn("ft01read3", SOURCE_PATH)),
        FixtureResponse::sse(sse_tool_turn("ft01read4", SOURCE_PATH)),
        FixtureResponse::sse(sse_tool_turn("ft01read5", SOURCE_PATH)),
        FixtureResponse::sse(sse_text_turn("unused")),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("run task");
    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("tool_turn_limit"));
    assert_eq!(outcome.status.as_deref(), Some("failed"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert!(outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 5);
    assert_eq!(outcome.checkpoints, 5);
    assert_eq!(server.request_count(), 5);
    // The four capped calls were dispatched and confirmed under distinct keys;
    // the fifth was refused before any path check or dispatch.
    assert_eq!(journal_count(&db_path), 4);
    for key in [
        format!("{PROJECT}:{TASK}:attempt1:read_test_report"),
        format!("{PROJECT}:{TASK}:attempt1:read_test_report:synread02"),
        format!("{PROJECT}:{TASK}:attempt1:read_test_report:synread03"),
        format!("{PROJECT}:{TASK}:attempt1:read_test_report:synread04"),
    ] {
        let journal = orch.database().get_journal(&key).expect("journal");
        assert_eq!(journal.state, JournalState::Confirmed, "{key}");
    }
    let requests = server.requests();
    for request in &requests[1..4] {
        let body = request.body_json().expect("continuation request");
        assert!(body.get("tools").is_some(), "tools re-offered below cap");
    }
    let fifth = requests[4].body_json().expect("fifth request");
    assert!(fifth.get("tools").is_none(), "tools cleared at the cap");
}

#[test]
fn mid_turn_emergency_stop_blocks_repository_dispatch_with_zero_effect() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-stop.sqlite");
    let root = project_root(dir.path(), Some(SOURCE_CONTENT));
    let (_fixed, clock) = fixed_clock(1_000);
    let server = GatedServer::start(vec![
        (sse_tool_turn("ft01read1", SOURCE_PATH), true),
        (sse_text_turn(ANSWER), false),
    ]);
    let base_url = server.base_url();
    let handle = spawn_runner(
        db_path.clone(),
        root.clone(),
        base_url.clone(),
        clock.clone(),
    );
    server.wait_request(1);
    {
        let redactor = Redactor::empty();
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        orch.database_mut()
            .activate_emergency_stop("owner", clock.as_ref())
            .expect("activate stop");
        let _ = redactor;
    }
    server.release(0);
    let outcome = handle.join().expect("join runner");
    assert_zero_effect_refusal(
        &outcome,
        &db_path,
        &server,
        "emergency_stop_active",
        Some("blocked"),
    );
}

#[test]
fn mid_turn_steering_invalidation_blocks_repository_dispatch_with_zero_effect() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-steering.sqlite");
    let root = project_root(dir.path(), Some(SOURCE_CONTENT));
    let (_fixed, clock) = fixed_clock(1_000);
    let server = GatedServer::start(vec![
        (sse_tool_turn("ft01read1", SOURCE_PATH), true),
        (sse_text_turn(ANSWER), false),
    ]);
    let base_url = server.base_url();
    let handle = spawn_runner(
        db_path.clone(),
        root.clone(),
        base_url.clone(),
        clock.clone(),
    );
    server.wait_request(1);
    {
        let redactor = Redactor::empty();
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        let task = orch.database().get_task(PROJECT, TASK).expect("task");
        orch.steer(
            PROJECT,
            TASK,
            task.version,
            &SteerUpdate {
                from_step: 2,
                invalidated_steps: vec![2],
                invalidated_approvals: Vec::new(),
                note: None,
            },
            None,
            clock.as_ref(),
            &redactor,
        )
        .expect("steer");
    }
    server.release(0);
    let outcome = handle.join().expect("join runner");
    assert_zero_effect_refusal(
        &outcome,
        &db_path,
        &server,
        "steering_invalidated",
        Some("blocked"),
    );
}

fn spawn_runner(
    db_path: PathBuf,
    root: PathBuf,
    base_url: String,
    clock: Arc<dyn Clock>,
) -> thread::JoinHandle<RunnerOutcome> {
    thread::spawn(move || {
        let redactor = Redactor::empty();
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        let req = request(&root, TASK, &base_url, true);
        run_next_task(&mut orch, &req, file_job(&root), clock, &redactor).expect("runner thread")
    })
}

fn assert_zero_effect_refusal(
    outcome: &RunnerOutcome,
    db_path: &Path,
    server: &GatedServer,
    label: &str,
    status: Option<&str>,
) {
    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some(label));
    assert_eq!(outcome.status.as_deref(), status);
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(outcome.checkpoints, 1);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, None);
    assert!(outcome.answer.is_none());
    assert_eq!(server.request_count(), 1);
    assert_eq!(journal_count(db_path), 0);
    let rendered = serde_json::to_string(outcome).expect("outcome json");
    assert!(!rendered.contains(SOURCE_CANARY));
    assert_absent(db_path, SOURCE_CANARY);
}

#[test]
fn denied_approval_refuses_repository_read_with_zero_effect() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-denied.sqlite");
    let root = project_root(dir.path(), Some(SOURCE_CONTENT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let approvals =
        ApprovalStore::open_durable(&db_path, Box::new(FixedClock::new(1_000)), redactor.clone())
            .expect("durable approvals");
    let waiting_server = FixtureServer::start(vec![FixtureResponse::sse(sse_tool_turn(
        "ft01read1",
        SOURCE_PATH,
    ))]);
    let base_url = waiting_server.base_url();
    let waiting_req = request(&root, TASK, &base_url, false);
    let waiting = run_next_task_with_approvals(
        &mut orch,
        &waiting_req,
        file_job(&root),
        clock.clone(),
        &redactor,
        Some(&approvals),
    )
    .expect("approval wait");
    assert_eq!(waiting.outcome, "waiting");
    assert_eq!(waiting.wait_reason.as_deref(), Some("approval"));
    assert_eq!(waiting.journal_state, None);
    assert_eq!(waiting.provider_turns, 1);
    assert_eq!(waiting_server.request_count(), 1);
    assert_eq!(journal_count(&db_path), 0);
    let pending = approvals.try_list_pending().expect("pending approvals");
    assert_eq!(pending.len(), 1);
    approvals.deny(&pending[0].id).expect("deny approval");
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    let resumed = orch
        .resume(PROJECT, TASK, task.version, clock.as_ref(), &redactor)
        .expect("resume task");
    assert_eq!(resumed.status, TaskStatus::Queued);

    let denied_server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_tool_turn("ft01read1", SOURCE_PATH)),
        FixtureResponse::sse(sse_text_turn(ANSWER)),
    ]);
    let base_url = denied_server.base_url();
    let denied_req = request(&root, TASK, &base_url, true);
    let denied = run_next_task_with_approvals(
        &mut orch,
        &denied_req,
        file_job(&root),
        clock.clone(),
        &redactor,
        Some(&approvals),
    )
    .expect("denied run");
    assert_eq!(denied.outcome, "failed");
    assert_eq!(denied.reason.as_deref(), Some("approval_invalid"));
    assert_eq!(denied.status.as_deref(), Some("failed"));
    assert_eq!(denied.journal_state, None);
    assert!(!denied.tool_dispatched);
    assert_eq!(denied.provider_turns, 1);
    assert_eq!(denied.checkpoints, 1);
    assert_eq!(denied_server.request_count(), 1);
    assert_eq!(journal_count(&db_path), 0);
    let rendered = serde_json::to_string(&denied).expect("outcome json");
    assert!(!rendered.contains(SOURCE_CANARY));
    assert_absent(&db_path, SOURCE_CANARY);
}

struct SteppingClock(AtomicI64);

impl Clock for SteppingClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.fetch_add(100, Ordering::SeqCst) + 100
    }
}

#[test]
fn stale_lease_fails_at_repository_dispatch_gate_without_read_or_journal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-stale-lease.sqlite");
    let root = project_root(dir.path(), Some(SOURCE_CONTENT));
    let stepping = Arc::new(SteppingClock(AtomicI64::new(0)));
    let clock: Arc<dyn Clock> = stepping.clone();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_tool_turn("ft01read1", SOURCE_PATH)),
        FixtureResponse::sse(sse_text_turn(ANSWER)),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("run task");
    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("lease_lost"));
    assert_eq!(outcome.journal_state, None);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(outcome.checkpoints, 1);
    assert_eq!(server.request_count(), 1);
    assert_eq!(journal_count(&db_path), 0);
    let rendered = serde_json::to_string(&outcome).expect("outcome json");
    assert!(!rendered.contains(SOURCE_CANARY));
    assert!(!events_json(&orch).contains(SOURCE_CANARY));
    assert_absent(&db_path, SOURCE_CANARY);
}

#[test]
fn fork_family_confirmed_report_continuation_quota_enters_failover() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-fork-failover.sqlite");
    let root = project_root(dir.path(), None);
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    // The origin task confirms the report read, then its continuation hits
    // quota and waits.
    let origin_server = FixtureServer::start(vec![
        FixtureResponse::sse(REPORT_TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let origin_url = origin_server.base_url();
    let origin_req = request(&root, TASK, &origin_url, true);
    let origin = run_next_task(
        &mut orch,
        &origin_req,
        file_job(&root),
        clock.clone(),
        &redactor,
    )
    .expect("origin run");
    assert_eq!(origin.outcome, "waiting");
    assert_eq!(origin.wait_reason.as_deref(), Some("quota"));
    assert_eq!(origin.journal_state, Some("confirmed"));
    assert_eq!(journal_count(&db_path), 1);

    // Fork the step-2 checkpoint into a child task that has no own journal
    // row; its read confirmation is only the durable fork-family receipt.
    orch.fork_task(
        &ForkRequest {
            project_id: PROJECT,
            origin_task_id: TASK,
            checkpoint_version: 2,
            new_task_id: "task-fork",
            worktree_ref: "worktrees/task-fork",
        },
        &TaskRevalidation::all_clear(),
        None,
        clock.as_ref(),
        &redactor,
    )
    .expect("fork");
    assert!(matches!(
        orch.database()
            .get_journal(&format!("{PROJECT}:task-fork:attempt1:read_test_report")),
        Err(impkeeper_storage::StorageError::JournalNotFound { .. })
    ));

    let route_b_server =
        FixtureServer::start(vec![FixtureResponse::sse(REPORT_CITATION_TURN.to_vec())]);
    let route_b_url = route_b_server.base_url();
    let route_a_server = FixtureServer::start(vec![quota_error_response()]);
    let route_a_url = route_a_server.base_url();
    let candidates = [RouteCandidate {
        provider: ProviderKind::OpenAiCompatible,
        account_id: "loopback-fixture".to_string(),
        model: FAILOVER_MODEL.to_string(),
        model_version: "1".into(),
        effort: Some(Effort::Medium),
        route_class: RouteClass::Official,
        experimental_opted_in: false,
        external: false,
        consented: true,
        manual_selected: false,
        supports_tools: true,
        supports_structured: true,
        context_tokens: 200_000,
        quality_tier: 3,
        subscription: false,
        available: true,
        breaker_open: false,
        persistent_fault: false,
        quota: QuotaState::unknown(),
        cost_micros: 100,
        fallback_billed: false,
        disclosure_refused: false,
    }];
    let requirements = RouteRequirements::default();
    let routes = [RunnerFailoverRoute {
        provider: ProviderKind::OpenAiCompatible,
        account_id: "loopback-fixture",
        model: FAILOVER_MODEL,
        model_version: "1",
        base_url: &route_b_url,
        credential_ref: "loopback-fixture-key",
    }];
    let policy = BackoffPolicy::default();
    let failover = RunnerFailover {
        source_provider: ProviderKind::OpenAiCompatible,
        source_session: "session-a",
        target_session: "session-b",
        actor: "owner",
        decision_note: "quota failover",
        candidates: &candidates,
        requirements: &requirements,
        require_paid_fallback_opt_in: false,
        routes: &routes,
        breaker_failure_threshold: 3,
        breaker_open_duration_s: 600,
        wait_policy: &policy,
        wait_attempt: 0,
        wait_limit_seconds: 3_600,
        wait_resume_policy: impkeeper_core::task::ResumePolicy::Auto,
        rotation_tokens_before: 400,
        rotation_tokens_after: 200,
        target_context_tokens: 100_000,
    };
    let mut fork_req = request(&root, "task-fork", &route_a_url, true);
    fork_req.failover = Some(failover);
    let result = run_next_task(
        &mut orch,
        &fork_req,
        file_job(&root),
        clock.clone(),
        &redactor,
    );

    // The fork-family confirmed continuation entered failover instead of a
    // quota wait: one failover decision and one handover were recorded for the
    // child, and its own journal still has no row.
    let handovers = orch
        .list_handovers(PROJECT, "task-fork")
        .expect("handovers");
    assert_eq!(handovers.len(), 1);
    let decisions = orch
        .list_failover_decisions(PROJECT, "task-fork")
        .expect("decisions");
    assert_eq!(decisions.len(), 1);
    assert_eq!(journal_count_for(&db_path, "task-fork"), 0);
    assert_eq!(journal_count(&db_path), 1);

    // The failover decision and handover were recorded for the child instead
    // of a quota wait; the child's own journal still has no row. The
    // pre-existing handover resume path then reads the child's own journal row
    // and refuses with `resume_binding_mismatch` before any route B call.
    let error = result.expect_err("fork-family handover resume has no own journal row");
    assert_eq!(error.label(), "resume_binding_mismatch");
    assert_eq!(route_a_server.request_count(), 1);
    assert_eq!(route_b_server.request_count(), 0);
}

/// Loopback HTTP fixture that holds scripted provider responses until released
/// and counts every request received, so a regression that dispatched the tool
/// would make an observable second provider request.
struct GatedServer {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
    received: Receiver<usize>,
    releases: Vec<SyncSender<()>>,
    requests: Arc<AtomicUsize>,
}

impl GatedServer {
    fn start(script: Vec<(Vec<u8>, bool)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind gate listener");
        let addr = listener.local_addr().expect("gate addr");
        let shutdown = Arc::new(AtomicBool::new(false));
        let flag = shutdown.clone();
        let (received_tx, received) = channel();
        let mut releases = Vec::new();
        let mut receivers = Vec::new();
        let mut gated = Vec::new();
        for (body, gate) in script {
            let (tx, rx) = sync_channel::<()>(1);
            releases.push(tx);
            receivers.push(rx);
            gated.push((body, gate));
        }
        let requests = Arc::new(AtomicUsize::new(0));
        let counter = requests.clone();
        let handle = thread::spawn(move || {
            for (index, incoming) in listener.incoming().enumerate() {
                if flag.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = incoming else {
                    continue;
                };
                let stream_for_read = stream.try_clone().expect("clone gate stream");
                let mut reader = BufReader::new(stream_for_read);
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let done = line == "\r\n" || line == "\n";
                    head.push_str(&line);
                    if done {
                        break;
                    }
                }
                let length = head
                    .lines()
                    .find_map(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                let mut request_body = vec![0u8; length];
                let _ = reader.read_exact(&mut request_body);
                counter.fetch_add(1, Ordering::SeqCst);
                let _ = received_tx.send(index + 1);
                let Some((response, gate)) = gated.get(index) else {
                    break;
                };
                if *gate {
                    let _ = receivers[index].recv_timeout(Duration::from_secs(5));
                }
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    response.len()
                );
                let mut stream = stream;
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(response);
                let _ = stream.flush();
                if gated.len() == index + 1 {
                    break;
                }
            }
        });
        Self {
            addr,
            shutdown,
            handle: Some(handle),
            received,
            releases,
            requests,
        }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }

    fn wait_request(&self, count: usize) {
        loop {
            let seen = self
                .received
                .recv_timeout(Duration::from_secs(5))
                .expect("timed out waiting for request");
            if seen >= count {
                return;
            }
        }
    }

    fn release(&self, index: usize) {
        self.releases[index]
            .send(())
            .expect("release gate response");
    }

    fn request_count(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
}

impl Drop for GatedServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
