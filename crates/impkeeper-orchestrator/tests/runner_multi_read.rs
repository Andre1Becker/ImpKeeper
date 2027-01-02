//! Fixture-backed runner tests for the FT-01b multi-read tool loop (runner
//! contract 42): several bounded repository reads per attempt under the fixed
//! turn cap and token/cost budget, durable per-call IDs, restart and handover
//! keeping those IDs, and fail-closed parallel/range/redaction handling. Every
//! assertion here is fixture/loopback evidence: scripted loopback
//! `FixtureServer` provider turns, no live provider call, no credential and no
//! network beyond loopback.

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::ResumePolicy;
use impkeeper_orchestrator::runner::{
    RUNNER_CONTRACT_VERSION, RunnerFailover, RunnerFailoverRoute, RunnerProviderAuth,
    RunnerRequest, RunnerRoute, run_next_task, validate_request,
};
use impkeeper_orchestrator::{
    CheckpointDraft, ContextEntryDraft, FailoverHandoverBuildFields, FailoverHandoverFields,
    FailoverResolution, FinishRequest, Orchestrator, ProviderFailureDraft, ProviderFailureInput,
    RotationReason, RotationResource, TaskAuthorityRefs, route_breaker_key,
};
use impkeeper_providers::backoff::BackoffPolicy;
use impkeeper_providers::contract::{Effort, ErrorKind, ProviderKind, RouteClass};
use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
use impkeeper_providers::quota_failover::{QuotaState, RouteCandidate, RouteRequirements};
use impkeeper_runtime::{
    MAX_REPOSITORY_READ_BYTES, MAX_TOOL_LOOP_TOKENS, READ_REPOSITORY_FILE_TOOL, ToolContext,
    ToolJob,
};
use impkeeper_storage::{FinishOutcome, JournalState, LeaseProof, NewEffect, StorageError};
use serde_json::{Value, json};

const PROJECT: &str = "project-a";
const TASK: &str = "task-1";
const REPORT_NAME: &str = "report.json";
const SOURCE_PATH: &str = "src/validation.rs";
const SECOND_PATH: &str = "src/second.txt";
const GOAL: &str = "Read project source files and state what they declare.";
const ANSWER: &str = "The files were read.";
const SOURCE_CANARY: &str = "WP05_FT01B_SOURCE_CANARY_552";
const SOURCE_CONTENT: &str = "fn rejects_empty_name() {\n    // WP05_FT01B_SOURCE_CANARY_552\n}\n";
const SECOND_CONTENT: &str = "second file content\n";
const ACCOUNT_A: &str = "acct-runner";
const ACCOUNT_B: &str = "acct-runner-b";
const CREDENTIAL_B: &str = "runner-key-b";
const MODEL_A: &str = "fixture-model";
const MODEL_B: &str = "fixture-model-b";
const MODEL_VERSION: &str = "1";
const REPORT: &[u8] = include_bytes!("../../../fixtures/wp04/test-report.json");

struct SharedClock(std::sync::Arc<FixedClock>);

impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

fn fixed_clock(now: i64) -> (std::sync::Arc<FixedClock>, std::sync::Arc<dyn Clock>) {
    let fixed = std::sync::Arc::new(FixedClock::new(now));
    let clock: std::sync::Arc<dyn Clock> = std::sync::Arc::new(SharedClock(fixed.clone()));
    (fixed, clock)
}

fn open_orchestrator(db_path: &Path, clock: &dyn Clock) -> Orchestrator {
    let mut random = DeterministicRandom::new(7);
    let mut orch = Orchestrator::open(db_path, clock, &mut random).expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn project_root(dir: &Path, files: &[(&str, &[u8])]) -> PathBuf {
    let root = dir.join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    fs::write(root.join(REPORT_NAME), REPORT).expect("report file");
    for (path, content) in files {
        let target = root.join(path);
        fs::create_dir_all(target.parent().expect("parent")).expect("parent dir");
        fs::write(target, content).expect("fixture file");
    }
    root
}

fn file_job(root: &Path) -> ToolJob {
    let path = root.join(REPORT_NAME);
    ToolJob::InProcess(Box::new(move |ctx: ToolContext| -> Option<Vec<u8>> {
        ctx.started();
        fs::read(&path).ok()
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

fn sse_repository_turn(id: &str, arguments: Value, total_tokens: Option<u64>) -> Vec<u8> {
    let text = json!({
        "id": "ft01b-tool-turn",
        "choices": [{"delta": {"content": "I will read the file."}}]
    });
    let call = json!({
        "id": "ft01b-tool-turn",
        "choices": [{"delta": {"tool_calls": [{
            "index": 0,
            "id": id,
            "function": {
                "name": READ_REPOSITORY_FILE_TOOL,
                "arguments": arguments.to_string(),
            }
        }]}}]
    });
    let finish = if let Some(total) = total_tokens {
        json!({
            "id": "ft01b-tool-turn",
            "choices": [{"delta": {}, "finish_reason": "tool_calls"}],
            "usage": {
                "prompt_tokens": total.saturating_sub(1).max(1),
                "completion_tokens": 1,
                "total_tokens": total,
            }
        })
    } else {
        json!({"choices": [{"finish_reason": "tool_calls"}]})
    };
    format!("data: {text}\n\ndata: {call}\n\ndata: {finish}\n\ndata: [DONE]\n\n").into_bytes()
}

fn sse_parallel_turn() -> Vec<u8> {
    let call = json!({
        "id": "ft01b-parallel",
        "choices": [{"delta": {"tool_calls": [
            {"index": 0, "id": "p1", "function": {
                "name": READ_REPOSITORY_FILE_TOOL,
                "arguments": json!({"path": SOURCE_PATH}).to_string()
            }},
            {"index": 1, "id": "p2", "function": {
                "name": READ_REPOSITORY_FILE_TOOL,
                "arguments": json!({"path": SECOND_PATH}).to_string()
            }}
        ]}}]
    });
    let finish = json!({"choices": [{"finish_reason": "tool_calls"}]});
    format!("data: {call}\n\ndata: {finish}\n\ndata: [DONE]\n\n").into_bytes()
}

fn sse_text_turn(text: &str) -> Vec<u8> {
    let delta = json!({
        "id": "ft01b-answer-turn",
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

fn journal_count(db_path: &Path) -> usize {
    let connection = rusqlite::Connection::open(db_path).expect("journal connection");
    connection
        .query_row(
            "SELECT COUNT(*) FROM journal WHERE project_id = ?1 AND task_id = ?2",
            rusqlite::params![PROJECT, TASK],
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

fn checkpoint_states(orch: &Orchestrator) -> Vec<(i64, Value)> {
    orch.database()
        .list_checkpoint_history(PROJECT, TASK)
        .expect("checkpoint history")
        .into_iter()
        .map(|checkpoint| (checkpoint.step, checkpoint.state))
        .collect()
}

#[test]
fn multi_read_attempt_replays_several_reads_with_distinct_durable_ids() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-multi-read.sqlite");
    let root = project_root(
        dir.path(),
        &[
            (SOURCE_PATH, SOURCE_CONTENT.as_bytes()),
            (SECOND_PATH, SECOND_CONTENT.as_bytes()),
        ],
    );
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_repository_turn(
            "call-a1",
            json!({"path": SOURCE_PATH}),
            None,
        )),
        FixtureResponse::sse(sse_repository_turn(
            "call-a2",
            json!({"path": SOURCE_PATH}),
            None,
        )),
        FixtureResponse::sse(sse_repository_turn(
            "call-b1",
            json!({"path": SECOND_PATH}),
            None,
        )),
        FixtureResponse::sse(sse_text_turn(ANSWER)),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("run task");
    assert_eq!(outcome.contract_version, RUNNER_CONTRACT_VERSION);
    assert_eq!(outcome.outcome, "completed", "{outcome:?}");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.provider_turns, 4);
    assert_eq!(outcome.checkpoints, 5);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert!(outcome.tool_dispatched);
    assert_eq!(server.request_count(), 4);

    // The same tool twice in one attempt does not collide: slot 1 keeps the
    // FT-01 attempt key, slot 2 and 3 carry their durable call ID suffix.
    let first_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let second_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report:synread02");
    let third_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report:synread03");
    assert_eq!(journal_count(&db_path), 3);
    for (key, content) in [
        (&first_key, SOURCE_CONTENT),
        (&second_key, SOURCE_CONTENT),
        (&third_key, SECOND_CONTENT),
    ] {
        let journal = orch.database().get_journal(key).expect("journal");
        assert_eq!(journal.state, JournalState::Confirmed, "{key}");
        assert_eq!(
            journal.receipt,
            Some(
                json!({"repository_read": {"path": if key == &third_key { SECOND_PATH } else { SOURCE_PATH }, "content": content}})
            ),
            "{key}"
        );
    }
    let second_journal = orch.database().get_journal(&second_key).expect("journal");
    assert_eq!(
        second_journal.payload.get("call").and_then(Value::as_str),
        Some("synread02")
    );

    let checkpoints = checkpoint_states(&orch);
    assert_eq!(
        checkpoints
            .iter()
            .map(|(step, _)| *step)
            .collect::<Vec<_>>(),
        vec![1, 2, 2, 2, 3]
    );
    for (index, call_id) in [(1, "synread01"), (2, "synread02"), (3, "synread03")] {
        let progress: Vec<&str> = checkpoints[index].1["progress"]
            .as_array()
            .expect("progress")
            .iter()
            .filter_map(|item| item.as_str())
            .collect();
        assert!(progress.contains(&"repository_read"));
        assert!(progress.contains(&"path_confined"));
        assert!(progress.contains(&call_id), "{call_id}");
    }

    let requests = server.requests();
    let final_request = requests[3].body_json().expect("final request body");
    let messages = final_request["messages"].as_array().expect("messages");
    let roles: Vec<&str> = messages
        .iter()
        .filter_map(|message| message["role"].as_str())
        .collect();
    assert_eq!(
        roles,
        vec![
            "system",
            "user",
            "assistant",
            "tool",
            "assistant",
            "tool",
            "assistant",
            "tool"
        ]
    );
    for (assistant_index, tool_index, id) in
        [(2, 3, "call-a1"), (4, 5, "call-a2"), (6, 7, "call-b1")]
    {
        assert_eq!(messages[assistant_index]["tool_calls"][0]["id"], id);
        assert_eq!(messages[tool_index]["tool_call_id"], id);
        assert_eq!(
            messages[assistant_index]["tool_calls"][0]["function"]["name"],
            READ_REPOSITORY_FILE_TOOL
        );
    }
    let first_payload = messages[3]["content"].as_str().expect("tool content");
    assert!(first_payload.contains(SOURCE_CANARY));
    let last_payload: Value =
        serde_json::from_str(messages[7]["content"].as_str().expect("tool content"))
            .expect("last payload");
    assert_eq!(last_payload["content"], SECOND_CONTENT);
}

#[test]
fn restart_after_two_confirmed_reads_keeps_durable_ids_without_new_rows_or_reads() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-multi-read-restart.sqlite");
    let root = project_root(
        dir.path(),
        &[
            (SOURCE_PATH, SOURCE_CONTENT.as_bytes()),
            (SECOND_PATH, SECOND_CONTENT.as_bytes()),
        ],
    );
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_repository_turn(
            "call-a1",
            json!({"path": SOURCE_PATH}),
            None,
        )),
        FixtureResponse::sse(sse_repository_turn(
            "call-a2",
            json!({"path": SECOND_PATH}),
            None,
        )),
        quota_error_response(),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let first = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("first run");
    assert_eq!(first.outcome, "waiting", "{first:?}");
    assert_eq!(first.wait_reason.as_deref(), Some("quota"));
    assert_eq!(first.journal_state, Some("confirmed"));
    assert_eq!(first.provider_turns, 3);
    assert_eq!(first.checkpoints, 3);
    assert_eq!(journal_count(&db_path), 2);

    // The confirmed reads are retained: changed files must never be read or
    // reach the resumed provider turn.
    fs::write(root.join(SOURCE_PATH), "CHANGED_AFTER_CONFIRMED_READ").expect("change source");
    fs::write(root.join(SECOND_PATH), "CHANGED_SECOND_FILE").expect("change second");
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    let resumed = orch
        .resume(PROJECT, TASK, task.version, clock.as_ref(), &redactor)
        .expect("resume waiting task");
    assert_eq!(resumed.status.as_str(), "queued");

    let server2 = FixtureServer::start(vec![FixtureResponse::sse(sse_text_turn(ANSWER))]);
    let base_url2 = server2.base_url();
    let req2 = request(&root, TASK, &base_url2, true);
    let second = run_next_task(&mut orch, &req2, file_job(&root), clock.clone(), &redactor)
        .expect("resumed run");
    assert_eq!(second.outcome, "completed");
    assert_eq!(second.answer.as_deref(), Some(ANSWER));
    assert_eq!(second.provider_turns, 1);
    assert_eq!(second.checkpoints, 1);
    assert_eq!(second.journal_state, Some("confirmed"));
    assert!(!second.tool_dispatched);
    assert_eq!(server2.request_count(), 1);
    assert_eq!(journal_count(&db_path), 2);
    let body = server2.requests()[0].body_json().expect("resumed body");
    assert!(body.get("tools").is_none());
    let messages = body["messages"].as_array().expect("messages");
    let roles: Vec<&str> = messages
        .iter()
        .filter_map(|message| message["role"].as_str())
        .collect();
    assert_eq!(
        roles,
        vec!["system", "user", "assistant", "tool", "assistant", "tool"]
    );
    assert_eq!(messages[2]["tool_calls"][0]["id"], "synread01");
    assert_eq!(messages[3]["tool_call_id"], "synread01");
    assert_eq!(messages[4]["tool_calls"][0]["id"], "synread02");
    assert_eq!(messages[5]["tool_call_id"], "synread02");
    for (index, expected) in [(3, SOURCE_CONTENT), (5, SECOND_CONTENT)] {
        let content = messages[index]["content"].as_str().expect("tool content");
        assert!(!content.contains("CHANGED_"));
        let payload: Value = serde_json::from_str(content).expect("tool payload");
        assert_eq!(payload["content"], expected);
    }
    let second_journal = orch
        .database()
        .get_journal(&format!(
            "{PROJECT}:{TASK}:attempt1:read_test_report:synread02"
        ))
        .expect("journal");
    assert_eq!(second_journal.state, JournalState::Confirmed);
}

#[test]
fn budget_exhaustion_refuses_before_read_with_zero_effects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-budget.sqlite");
    let root = project_root(dir.path(), &[(SOURCE_PATH, SOURCE_CONTENT.as_bytes())]);
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_repository_turn(
            "call-budget",
            json!({"path": SOURCE_PATH}),
            Some(MAX_TOOL_LOOP_TOKENS),
        )),
        FixtureResponse::sse(sse_text_turn("control regression would consume")),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("run task");
    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("tool_loop_budget"));
    assert_eq!(outcome.journal_state, None);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 1);
    // Zero effects: no journal row, no continuation provider request, no read
    // bytes in the outcome, events or database files.
    assert_eq!(journal_count(&db_path), 0);
    assert_eq!(server.request_count(), 1);
    assert!(outcome.answer.is_none());
    let rendered = serde_json::to_string(&outcome).expect("outcome json");
    assert!(!rendered.contains(SOURCE_CANARY));
    let events = events_json(&orch);
    assert!(!events.contains(SOURCE_CANARY));
    let checkpoints = checkpoint_states(&orch);
    assert_eq!(
        checkpoints
            .iter()
            .map(|(step, _)| *step)
            .collect::<Vec<_>>(),
        vec![1]
    );
    assert!(!checkpoints[0].1.to_string().contains(SOURCE_CANARY));
    assert_absent(&db_path, SOURCE_CANARY);
}

#[test]
fn parallel_tool_calls_refuse_whole_turn_with_zero_effects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-parallel.sqlite");
    let root = project_root(
        dir.path(),
        &[
            (SOURCE_PATH, SOURCE_CONTENT.as_bytes()),
            (SECOND_PATH, SECOND_CONTENT.as_bytes()),
        ],
    );
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_parallel_turn()),
        FixtureResponse::sse(sse_text_turn("control regression would consume")),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("run task");
    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("parallel_tool_calls"));
    assert_eq!(outcome.journal_state, None);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(journal_count(&db_path), 0);
    assert_eq!(server.request_count(), 1);
    assert!(outcome.answer.is_none());
    assert!(
        !serde_json::to_string(&outcome)
            .expect("outcome")
            .contains(SOURCE_CANARY)
    );
    assert!(!events_json(&orch).contains(SOURCE_CANARY));
    assert_absent(&db_path, SOURCE_CANARY);
}

#[test]
fn redactor_changed_source_text_is_refused_fail_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-redaction.sqlite");
    let root = project_root(dir.path(), &[(SOURCE_PATH, SOURCE_CONTENT.as_bytes())]);
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::new([SOURCE_CANARY]).expect("canary redactor");
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_repository_turn(
            "call-redact",
            json!({"path": SOURCE_PATH}),
            None,
        )),
        FixtureResponse::sse(sse_text_turn("control regression would consume")),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("run task");
    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("redaction_failed"));
    assert_eq!(outcome.journal_state, Some("dispatched"));
    assert!(outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 1);
    // The raw canary never reaches the model request, outcome, events,
    // checkpoints, journal receipt or database files.
    assert_eq!(server.request_count(), 1);
    assert_eq!(journal_count(&db_path), 1);
    let journal = orch
        .database()
        .get_journal(&format!("{PROJECT}:{TASK}:attempt1:read_test_report"))
        .expect("journal");
    assert_eq!(journal.state, JournalState::Dispatched);
    assert_eq!(journal.receipt, None);
    assert!(outcome.answer.is_none());
    let rendered = serde_json::to_string(&outcome).expect("outcome json");
    assert!(!rendered.contains(SOURCE_CANARY));
    assert!(!events_json(&orch).contains(SOURCE_CANARY));
    let checkpoints = checkpoint_states(&orch);
    assert_eq!(
        checkpoints
            .iter()
            .map(|(step, _)| *step)
            .collect::<Vec<_>>(),
        vec![1]
    );
    for request in server.requests() {
        assert!(
            !String::from_utf8_lossy(&request.body).contains(SOURCE_CANARY),
            "raw canary reached a provider request"
        );
    }
    assert_absent(&db_path, SOURCE_CANARY);
}

#[test]
fn range_read_over_4kib_returns_bounded_content_with_honest_flags() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-range.sqlite");
    let big = format!("{}END!", "x".repeat(5000));
    let root = project_root(dir.path(), &[("big.txt", big.as_bytes())]);
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_repository_turn(
            "call-range",
            json!({"path": "big.txt", "offset": 5000, "length": 4}),
            None,
        )),
        FixtureResponse::sse(sse_text_turn(ANSWER)),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let outcome = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("run task");
    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    let requests = server.requests();
    let second = requests[1].body_json().expect("second request body");
    let messages = second["messages"].as_array().expect("messages");
    let payload: Value =
        serde_json::from_str(messages[3]["content"].as_str().expect("tool content"))
            .expect("range payload");
    assert_eq!(payload["content"], "END!");
    assert_eq!(payload["offset"], 5000);
    assert_eq!(payload["truncated"], true);
    let journal = orch
        .database()
        .get_journal(&format!("{PROJECT}:{TASK}:attempt1:read_test_report"))
        .expect("journal");
    assert_eq!(
        journal.receipt,
        Some(json!({"repository_read": {
            "path": "big.txt",
            "content": "END!",
            "offset": 5000,
            "truncated": true
        }}))
    );

    // An overlong range is refused before any dispatch, journal row or read.
    let dir2 = tempfile::tempdir().expect("tempdir");
    let db_path2 = dir2.path().join("runner-range-invalid.sqlite");
    let root2 = project_root(dir2.path(), &[("big.txt", big.as_bytes())]);
    let mut orch2 = open_orchestrator(&db_path2, clock.as_ref());
    let server2 = FixtureServer::start(vec![
        FixtureResponse::sse(sse_repository_turn(
            "call-range",
            json!({"path": "big.txt", "offset": 0, "length": MAX_REPOSITORY_READ_BYTES + 1}),
            None,
        )),
        FixtureResponse::sse(sse_text_turn("control regression would consume")),
    ]);
    let base_url2 = server2.base_url();
    let req2 = request(&root2, TASK, &base_url2, true);
    let refused = run_next_task(
        &mut orch2,
        &req2,
        file_job(&root2),
        clock.clone(),
        &redactor,
    )
    .expect("run task");
    assert_eq!(refused.outcome, "failed");
    assert_eq!(refused.reason.as_deref(), Some("read_range_invalid"));
    assert!(!refused.tool_dispatched);
    assert_eq!(journal_count(&db_path2), 0);
    assert_eq!(server2.request_count(), 1);
}

#[test]
fn goal_bound_is_accepted_and_bound_plus_one_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = project_root(dir.path(), &[(SOURCE_PATH, SOURCE_CONTENT.as_bytes())]);
    let at_bound = "a".repeat(512);
    let over_bound = "a".repeat(513);
    let base_url = "http://127.0.0.1:9";
    let ok = RunnerRequest {
        goal: at_bound.as_str(),
        ..request(&root, TASK, base_url, true)
    };
    validate_request(&ok).expect("512-character goal accepted");
    let over = RunnerRequest {
        goal: over_bound.as_str(),
        ..request(&root, TASK, base_url, true)
    };
    let refused = validate_request(&over).expect_err("513-character goal refused");
    assert_eq!(refused.label(), "goal");
}

#[test]
fn restart_from_step3_repository_checkpoint_replays_durable_ids_without_new_rows_or_reads() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-multi-read-step3.sqlite");
    let root = project_root(
        dir.path(),
        &[
            (SOURCE_PATH, SOURCE_CONTENT.as_bytes()),
            (SECOND_PATH, SECOND_CONTENT.as_bytes()),
        ],
    );
    let (fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_repository_turn(
            "call-a1",
            json!({"path": SOURCE_PATH}),
            None,
        )),
        FixtureResponse::sse(sse_repository_turn(
            "call-a2",
            json!({"path": SECOND_PATH}),
            None,
        )),
        quota_error_response(),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let first = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("first run");
    assert_eq!(first.outcome, "waiting", "{first:?}");
    assert_eq!(first.journal_state, Some("confirmed"));
    assert_eq!(journal_count(&db_path), 2);

    // The confirmed reads are retained: changed files must never be read or
    // reach the resumed provider turn.
    fs::write(root.join(SOURCE_PATH), "CHANGED_AFTER_STEP3").expect("change source");
    fs::write(root.join(SECOND_PATH), "CHANGED_SECOND_AFTER_STEP3").expect("change second");
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    let resumed = orch
        .resume(PROJECT, TASK, task.version, clock.as_ref(), &redactor)
        .expect("resume waiting task");
    assert_eq!(resumed.status.as_str(), "queued");

    // Simulate a worker that died after saving the step-3 completion checkpoint
    // of a repository read and before finish: claim the queued attempt, save the
    // completion checkpoint with the highest confirmed durable call ID, then
    // let its lease expire.
    let claim = orch
        .claim_next(PROJECT, "seeder", 60, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claim.attempt.attempt_number, 1);
    let mut step3 = CheckpointDraft::minimal(3, GOAL, "complete");
    step3.progress = vec![
        "repository_read".into(),
        "path_confined".into(),
        "synread02".into(),
    ];
    step3.verification = vec!["path_confined".into()];
    step3.external_effects = vec![READ_REPOSITORY_FILE_TOOL.into()];
    let completion = orch
        .checkpoint(PROJECT, TASK, &step3, clock.as_ref(), &redactor)
        .expect("step 3 checkpoint");
    assert_eq!(completion.step, 3);
    fixed.advance(120);

    let server2 = FixtureServer::start(vec![FixtureResponse::sse(sse_text_turn(ANSWER))]);
    let base_url2 = server2.base_url();
    let req2 = request(&root, TASK, &base_url2, true);
    let second = run_next_task(&mut orch, &req2, file_job(&root), clock.clone(), &redactor)
        .expect("resumed run");
    assert_eq!(second.outcome, "completed", "{second:?}");
    assert_eq!(second.answer.as_deref(), Some(ANSWER));
    assert_eq!(second.provider_turns, 1);
    assert_eq!(second.checkpoints, 1);
    assert_eq!(second.journal_state, Some("confirmed"));
    assert!(!second.tool_dispatched);
    assert_eq!(server2.request_count(), 1);
    assert_eq!(journal_count(&db_path), 2);
    let body = server2.requests()[0].body_json().expect("resumed body");
    assert!(body.get("tools").is_none());
    let messages = body["messages"].as_array().expect("messages");
    let roles: Vec<&str> = messages
        .iter()
        .filter_map(|message| message["role"].as_str())
        .collect();
    assert_eq!(
        roles,
        vec!["system", "user", "assistant", "tool", "assistant", "tool"]
    );
    assert_eq!(messages[2]["tool_calls"][0]["id"], "synread01");
    assert_eq!(messages[3]["tool_call_id"], "synread01");
    assert_eq!(messages[4]["tool_calls"][0]["id"], "synread02");
    assert_eq!(messages[5]["tool_call_id"], "synread02");
    for (index, expected) in [(3, SOURCE_CONTENT), (5, SECOND_CONTENT)] {
        let content = messages[index]["content"].as_str().expect("tool content");
        assert!(!content.contains("CHANGED_"));
        let payload: Value = serde_json::from_str(content).expect("tool payload");
        assert_eq!(payload["content"], expected);
    }
}

fn handover_candidate() -> RouteCandidate {
    RouteCandidate {
        provider: ProviderKind::OpenAiCompatible,
        account_id: ACCOUNT_B.to_string(),
        model: MODEL_B.to_string(),
        model_version: MODEL_VERSION.into(),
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
    }
}

/// Seeds attempt 1 with two confirmed repository read call slots, their step-2
/// checkpoints and the failover handover of attempt 2 to route B with the last
/// step-2 checkpoint.
fn seed_handover_after_two_repository_reads(
    orch: &mut Orchestrator,
    clock: &dyn Clock,
    redactor: &Redactor,
) {
    orch.database_mut()
        .create_task(PROJECT, TASK, clock, redactor)
        .expect("create task");
    let claim = orch
        .claim_next(PROJECT, "seeder", 60, clock, redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claim.attempt.attempt_number, 1);
    let step1 = CheckpointDraft::minimal(
        1,
        GOAL,
        "read the bound test report and verify the citation",
    );
    orch.checkpoint(PROJECT, TASK, &step1, clock, redactor)
        .expect("step 1 checkpoint");
    let mut checkpoint_version = 0;
    for (index, path, content) in [
        (1u32, SOURCE_PATH, SOURCE_CONTENT),
        (2, SECOND_PATH, SECOND_CONTENT),
    ] {
        let call_id = format!("synread{index:02}");
        let mut step2 =
            CheckpointDraft::minimal(2, GOAL, "answer from the confined repository read");
        step2.progress = vec![
            "repository_read".into(),
            "path_confined".into(),
            call_id.clone(),
        ];
        step2.verification = vec!["path_confined".into()];
        step2.external_effects = vec![READ_REPOSITORY_FILE_TOOL.into()];
        checkpoint_version = orch
            .checkpoint(PROJECT, TASK, &step2, clock, redactor)
            .expect("step 2 checkpoint")
            .version;
        let key = if index == 1 {
            format!("{PROJECT}:{TASK}:attempt1:read_test_report")
        } else {
            format!("{PROJECT}:{TASK}:attempt1:read_test_report:{call_id}")
        };
        let payload = if index == 1 {
            json!({"project": PROJECT, "report": REPORT_NAME})
        } else {
            json!({"project": PROJECT, "report": REPORT_NAME, "call": call_id})
        };
        orch.database_mut()
            .prepare_effect(
                &NewEffect {
                    project_id: PROJECT,
                    task_id: TASK,
                    idem_key: &key,
                    effect_id: &key,
                    payload: &payload,
                },
                clock,
                redactor,
            )
            .expect("prepare effect");
        assert!(
            orch.database_mut()
                .try_mark_dispatched(&key, clock, redactor)
                .expect("dispatch")
                .is_some()
        );
        orch.database_mut()
            .confirm_effect(
                &key,
                &json!({"repository_read": {"path": path, "content": content}}),
                clock,
                redactor,
            )
            .expect("confirm effect");
    }
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    orch.finish(
        &FinishRequest {
            project_id: PROJECT,
            task_id: TASK,
            expected_version: task.version,
            proof: LeaseProof {
                owner: "seeder",
                lease_epoch: claim.lease.lease_epoch,
            },
            outcome: FinishOutcome::Failed {
                reason: "quota_exhausted",
            },
        },
        clock,
        redactor,
    )
    .expect("finish failed");
    let failed = orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("failed task");
    let authority_entries = [ContextEntryDraft {
        kind: "objective",
        content: GOAL,
    }];
    let semantic_entries: [ContextEntryDraft<'_>; 0] = [];
    let loss_notes: [&str; 0] = [];
    let build = FailoverHandoverBuildFields {
        rotation_reason: RotationReason::ProviderChange,
        resource: RotationResource {
            tokens_before: 400,
            tokens_after: 200,
        },
        authority_entries: &authority_entries,
        semantic_entries: &semantic_entries,
        loss_notes: &loss_notes,
    };
    let handover_fields = FailoverHandoverFields {
        source_provider: "openai_compatible",
        source_model: MODEL_A,
        source_session: "session-a",
        target_session: "session-b",
        checkpoint_version,
        context_version: 0,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: "quota failover",
        build: Some(build),
    };
    let breaker_key = route_breaker_key(ProviderKind::OpenAiCompatible, ACCOUNT_A, MODEL_A);
    let candidates = [handover_candidate()];
    let requirements = RouteRequirements::default();
    let policy = BackoffPolicy::default();
    let refs = TaskAuthorityRefs::default();
    let mut random = DeterministicRandom::new(1);
    let resolution = orch
        .handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: failed.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::QuotaExhausted),
                breaker_key: &breaker_key,
                breaker_failure_threshold: 3,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &candidates,
                requirements: &requirements,
                handover: Some(&handover_fields),
                decision_note: "quota failover",
                authority: None,
                authority_refs: &refs,
            },
            clock,
            &mut random,
            redactor,
        )
        .expect("failover handover");
    let FailoverResolution::Handover { outcome, .. } = resolution else {
        panic!("expected handover resolution");
    };
    assert_eq!(outcome.task.status.as_str(), "queued");
    assert_eq!(outcome.task.attempt, 2);
}

#[test]
fn handover_after_two_confirmed_repository_reads_replays_durable_ids_without_new_rows_or_reads() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-multi-read-handover.sqlite");
    let root = project_root(
        dir.path(),
        &[
            (SOURCE_PATH, SOURCE_CONTENT.as_bytes()),
            (SECOND_PATH, SECOND_CONTENT.as_bytes()),
        ],
    );
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_handover_after_two_repository_reads(&mut orch, clock.as_ref(), &redactor);
    assert_eq!(journal_count(&db_path), 2);

    // The confirmed reads must survive the handover: changed files must never
    // be read or reach the resumed provider turn.
    fs::write(root.join(SOURCE_PATH), "CHANGED_AFTER_HANDOVER").expect("change source");
    fs::write(root.join(SECOND_PATH), "CHANGED_SECOND_AFTER_HANDOVER").expect("change second");

    let server = FixtureServer::start(vec![FixtureResponse::sse(sse_text_turn(ANSWER))]);
    let base_url = server.base_url();
    let candidates = [handover_candidate()];
    let requirements = RouteRequirements::default();
    let routes = [RunnerFailoverRoute {
        provider: ProviderKind::OpenAiCompatible,
        account_id: ACCOUNT_B,
        model: MODEL_B,
        model_version: MODEL_VERSION,
        base_url: &base_url,
        credential_ref: CREDENTIAL_B,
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
        wait_resume_policy: ResumePolicy::Auto,
        rotation_tokens_before: 400,
        rotation_tokens_after: 200,
        target_context_tokens: 100_000,
    };
    let req = RunnerRequest {
        failover: Some(failover),
        ..request(&root, TASK, &base_url, true)
    };
    let outcome = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("handover run");
    assert_eq!(outcome.outcome, "completed", "{outcome:?}");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(outcome.checkpoints, 1);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert!(!outcome.tool_dispatched);
    assert_eq!(server.request_count(), 1);
    assert_eq!(journal_count(&db_path), 2);
    let body = server.requests()[0].body_json().expect("handover body");
    assert!(body.get("tools").is_none());
    let messages = body["messages"].as_array().expect("messages");
    let roles: Vec<&str> = messages
        .iter()
        .filter_map(|message| message["role"].as_str())
        .collect();
    assert_eq!(
        roles,
        vec!["system", "user", "assistant", "tool", "assistant", "tool"]
    );
    assert_eq!(messages[2]["tool_calls"][0]["id"], "synread01");
    assert_eq!(messages[3]["tool_call_id"], "synread01");
    assert_eq!(messages[4]["tool_calls"][0]["id"], "synread02");
    assert_eq!(messages[5]["tool_call_id"], "synread02");
    for (index, expected) in [(3, SOURCE_CONTENT), (5, SECOND_CONTENT)] {
        let content = messages[index]["content"].as_str().expect("tool content");
        assert!(!content.contains("CHANGED_"));
        let payload: Value = serde_json::from_str(content).expect("tool payload");
        assert_eq!(payload["content"], expected);
    }
    let attempt_two_key = format!("{PROJECT}:{TASK}:attempt2:read_test_report");
    assert!(matches!(
        orch.database().get_journal(&attempt_two_key),
        Err(StorageError::JournalNotFound { .. })
    ));
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status.as_str(), "completed");
    assert_eq!(task.attempt, 2);
    let checkpoints = checkpoint_states(&orch);
    let (step, state) = checkpoints.last().expect("completion checkpoint");
    assert_eq!(*step, 3);
    let progress: Vec<&str> = state["progress"]
        .as_array()
        .expect("progress")
        .iter()
        .filter_map(|item| item.as_str())
        .collect();
    assert!(progress.contains(&"synread02"));
}
