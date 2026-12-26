//! Task controls that land from a second connection while the service runs a
//! task (ADR 0158). None of them may end the service loop.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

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

/// Runs a resumed continuation whose provider answer is delayed, applies
/// `actions` while the call is in flight and returns the tick.
fn resumed_continuation(answer: FixtureResponse, actions: &[&str]) -> ServeTick {
    continuation_on(&mut fixture(), answer, actions)
}

fn continuation_on(fx: &mut Fixture, answer: FixtureResponse, actions: &[&str]) -> ServeTick {
    let limited = json!({"error": {"message": "rate limited"}});
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::json(429, &limited),
        answer.with_delay_ms(1500),
    ]);
    let url = server.base_url();
    let first = tick(&mut fx.orch, &fx.root, &url, &Redactor::empty());
    assert_eq!(first.runner.expect("runner").outcome, "waiting");
    control(&fx.db, "resume");
    std::thread::scope(|scope| {
        let (server, db) = (&server, &fx.db);
        scope.spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(30);
            while server.requests().len() < 3 {
                assert!(Instant::now() < deadline, "continuation never sent");
                std::thread::sleep(Duration::from_millis(5));
            }
            for action in actions {
                control(db, action);
            }
        });
        tick(&mut fx.orch, &fx.root, &url, &Redactor::empty())
    })
}

#[test]
fn a_released_claim_on_a_wait_or_failure_is_not_a_service_error() {
    let limited = json!({"error": {"message": "rate limited"}});
    let broken = json!({"error": {"message": "broken"}});
    for (status_code, body) in [(429, &limited), (500, &broken)] {
        for (actions, status) in [
            (&["pause"][..], "paused"),
            (&["pause", "resume"][..], "queued"),
        ] {
            let ran = resumed_continuation(FixtureResponse::json(status_code, body), actions);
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
    let ran = continuation_on(
        &mut fx,
        FixtureResponse::sse(body.as_bytes().to_vec()),
        &["pause"],
    );
    assert_released(&ran, "paused", "lease_lost");
    let records = fx
        .orch
        .list_cost_evidence("project-a", 0, 256)
        .expect("cost evidence");
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].input_tokens, Some(11));
    assert_eq!(records[0].output_tokens, Some(7));
}
