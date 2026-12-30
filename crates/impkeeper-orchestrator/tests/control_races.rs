//! Task controls that land from a second connection while the service runs a
//! task (ADR 0158). None of them may end the service loop.

mod support;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_core::task::TaskStatus;
use impkeeper_orchestrator::runner::{RunnerProviderAuth, RunnerRoute};
use impkeeper_orchestrator::service::{ServeRequest, ServeTick, serve_tick};
use impkeeper_orchestrator::{CheckpointDraft, Orchestrator, TaskRevalidation};
use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
use impkeeper_runtime::{ToolContext, ToolJob};
use impkeeper_storage::Database;
use serde_json::{Value, json};

const TOOL_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/tool-turn.sse");
const CITATION_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/citation-turn.sse");
const REPORT: &[u8] = include_bytes!("../../../fixtures/wp04/test-report.json");
const GOAL: &str =
    "Read the current project's report and return a JSON citation (test, file, line).";
const NOW: i64 = 1000;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: PathBuf,
    orch: Orchestrator,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("project-a");
    std::fs::create_dir_all(&root).expect("root");
    std::fs::write(root.join("report.json"), REPORT).expect("report");
    let db = dir.path().join("db.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = Orchestrator::open(&db, &clock, &mut DeterministicRandom::new(7)).expect("open");
    support::activate_orchestrator(&mut orch);
    orch.database_mut()
        .create_task("project-a", "t", &clock, &Redactor::empty())
        .expect("create");
    let draft = CheckpointDraft::minimal(1, GOAL, "read the bound test report");
    orch.checkpoint("project-a", "t", &draft, &clock, &Redactor::empty())
        .expect("checkpoint");
    Fixture {
        _dir: dir,
        root,
        db,
        orch,
    }
}

fn tick(
    orch: &mut Orchestrator,
    root: &Path,
    url: &str,
    redactor: &dyn PayloadRedactor,
) -> ServeTick {
    let request = ServeRequest {
        project_id: "project-a",
        project_root: root,
        report: "report.json",
        owner: "service",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
        route: RunnerRoute {
            base_url: url,
            model_id: "fixture-model",
            model_version: "1",
            max_output_tokens: Some(256),
        },
        provider_auth: RunnerProviderAuth::LoopbackFixture,
        failover: None,
        seed: None,
        approvals: None,
        poll_interval_millis: 0,
        max_ticks: None,
        stop_file: None,
        waiting_revalidation: Some(TaskRevalidation::all_clear()),
    };
    let job = ToolJob::InProcess(Box::new(|context: ToolContext| {
        context.started();
        Some(REPORT.to_vec())
    }));
    serve_tick(
        orch,
        &request,
        job,
        Arc::new(FixedClock::new(NOW)),
        redactor,
        1,
    )
    .expect("tick")
}

fn control(db: &Path, action: &str) {
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut db = Database::open(db).expect("open");
    let version = db.get_task("project-a", "t").expect("task").version;
    match action {
        "pause" => db.pause_task_at_checkpoint("project-a", "t", version, &clock, &redactor),
        _ => db.resume_task("project-a", "t", version, &clock, &redactor),
    }
    .expect(action);
}

fn assert_released(tick: &ServeTick, status: &str, reason: &str) {
    assert_eq!(tick.kind, "ran", "{tick:?}");
    let runner = tick.runner.as_ref().expect("runner");
    assert_eq!(runner.outcome, "failed", "{tick:?}");
    assert_eq!(runner.status.as_deref(), Some(status), "{tick:?}");
    assert_eq!(runner.reason.as_deref(), Some(reason), "{tick:?}");
}

/// Applies the writes of a pause from inside the runner's own transaction, so
/// they land exactly before its next `finish`.
fn pause_on(db: &Path, event: &str) {
    rusqlite::Connection::open(db)
        .expect("raw")
        .execute_batch(&format!(
            "CREATE TRIGGER simulated_pause AFTER {event}
             BEGIN
               DELETE FROM task_leases WHERE task_id = 't';
               UPDATE tasks SET status = 'paused', version = version + 1 WHERE task_id = 't';
             END;"
        ))
        .expect("trigger");
}

#[test]
fn a_pause_before_a_successful_finish_is_not_a_service_error() {
    let mut fx = fixture();
    pause_on(
        &fx.db,
        "INSERT ON events WHEN NEW.type = 'checkpoint_saved' \
         AND NEW.payload_json LIKE '%\"step\":3%'",
    );
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::sse(CITATION_TURN.to_vec()),
    ]);
    let completed = tick(
        &mut fx.orch,
        &fx.root,
        &server.base_url(),
        &Redactor::empty(),
    );
    assert_released(&completed, "paused", "lease_lost");

    // The resumed task only finalizes; pause it again between that path's
    // heartbeat and its finish.
    let raw = rusqlite::Connection::open(&fx.db).expect("raw");
    raw.execute_batch("DROP TRIGGER simulated_pause;")
        .expect("drop");
    control(&fx.db, "resume");
    pause_on(&fx.db, "UPDATE OF heartbeat_at ON task_leases");
    let finalized = tick(
        &mut fx.orch,
        &fx.root,
        &server.base_url(),
        &Redactor::empty(),
    );
    assert_released(&finalized, "paused", "lease_lost");
    assert_eq!(finalized.runner.expect("runner").provider_turns, 0);
    assert_eq!(server.request_count(), 2);
}

/// Status line, content type and body of one scripted provider answer.
type Answer = (&'static str, &'static str, Vec<u8>);

fn sse(body: &[u8]) -> Answer {
    ("200 OK", "text/event-stream", body.to_vec())
}

fn error_answer(status: &'static str, message: &str) -> Answer {
    let body = json!({"error": {"message": message}});
    (status, "application/json", body.to_string().into_bytes())
}

/// Runs a resumed continuation and applies `actions` while the call is in
/// flight. The released claim ends the same way whether the cancellation signal
/// sees it first or the answer arrives first. `uncommitted_pause` commits the
/// pause only after the answer is sent, so it covers the post-return path alone;
/// the other actions do not determine which path runs.
fn resumed_continuation(answer: Answer, actions: &[&str]) -> ServeTick {
    continuation_on(&mut fixture(), answer, actions)
}

fn continuation_on(fx: &mut Fixture, answer: Answer, actions: &[&str]) -> ServeTick {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    let answers = [
        sse(TOOL_TURN),
        error_answer("429 Too Many Requests", "rate limited"),
        answer,
    ];
    std::thread::scope(|scope| {
        let db = &fx.db;
        scope.spawn(move || {
            for (index, (status, content_type, body)) in answers.into_iter().enumerate() {
                let (mut stream, _) = listener.accept().expect("accept");
                read_request(&mut stream);
                let mut held = None;
                if index == 2 && actions == ["uncommitted_pause"] {
                    let raw = rusqlite::Connection::open(db).expect("raw");
                    raw.execute_batch(
                        "BEGIN IMMEDIATE;
                         DELETE FROM task_leases WHERE task_id = 't';
                         UPDATE tasks SET status = 'paused', version = version + 1
                         WHERE task_id = 't';",
                    )
                    .expect("pause");
                    held = Some(raw);
                } else if index == 2 {
                    for action in actions {
                        control(db, action);
                    }
                }
                let mut response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                response.extend(body);
                stream.write_all(&response).expect("answer");
                if let Some(raw) = held {
                    std::thread::sleep(Duration::from_millis(300));
                    raw.execute_batch("COMMIT").expect("commit");
                }
            }
        });
        let first = tick(&mut fx.orch, &fx.root, &url, &Redactor::empty());
        assert_eq!(first.runner.expect("runner").outcome, "waiting");
        control(&fx.db, "resume");
        tick(&mut fx.orch, &fx.root, &url, &Redactor::empty())
    })
}

fn read_request(stream: &mut std::net::TcpStream) {
    let mut reader = BufReader::new(stream);
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        assert!(reader.read_line(&mut line).expect("request line") > 0);
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().expect("content length");
        }
    }
    reader
        .read_exact(&mut vec![0u8; length])
        .expect("request body");
}

#[test]
fn a_released_claim_on_a_wait_or_failure_is_not_a_service_error() {
    for (status_line, message) in [
        ("429 Too Many Requests", "rate limited"),
        ("500 Internal Server Error", "broken"),
    ] {
        for (actions, status) in [
            (&["pause"][..], "paused"),
            (&["pause", "resume"][..], "queued"),
        ] {
            let ran = resumed_continuation(error_answer(status_line, message), actions);
            assert_released(&ran, status, "lease_lost");
        }
    }
}

/// Pauses between queue discovery and the runner's task read: the runner's
/// first redaction is of the goal it was handed.
struct PauseOnGoal(PathBuf, AtomicBool);

impl PayloadRedactor for PauseOnGoal {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        if value.get("goal").is_some() && !self.1.swap(true, Ordering::SeqCst) {
            control(&self.0, "pause");
        }
        Redactor::empty().redact(value)
    }
}

#[test]
fn a_task_that_left_the_queue_after_discovery_is_an_idle_tick() {
    let mut fx = fixture();
    let server = FixtureServer::start(vec![FixtureResponse::sse(TOOL_TURN.to_vec())]);
    let redactor = PauseOnGoal(fx.db.clone(), AtomicBool::new(false));
    let idle = tick(&mut fx.orch, &fx.root, &server.base_url(), &redactor);
    assert!(redactor.1.load(Ordering::SeqCst), "pause was injected");
    assert_eq!((idle.kind, idle.reason), ("idle", None));
    assert_eq!(server.request_count(), 0);
    let task = fx.orch.database().get_task("project-a", "t").expect("task");
    assert_eq!(task.status, TaskStatus::Paused);
}

#[test]
fn usage_of_a_call_whose_claim_was_released_is_still_recorded() {
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"late\"},\"finish_reason\":\"stop\"}],",
        "\"usage\":{\"prompt_tokens\":11,\"completion_tokens\":7}}\n\n",
        "data: [DONE]\n\n",
    );
    let mut fx = fixture();
    let ran = continuation_on(&mut fx, sse(body.as_bytes()), &["uncommitted_pause"]);
    assert_released(&ran, "paused", "lease_lost");
    let records = fx
        .orch
        .list_cost_evidence("project-a", 0, 256)
        .expect("cost evidence");
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].input_tokens, Some(11));
    assert_eq!(records[0].output_tokens, Some(7));
}
