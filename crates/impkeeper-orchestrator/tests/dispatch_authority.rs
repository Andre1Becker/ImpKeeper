use std::fs;
mod support;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};
use std::thread;
use std::time::Duration;

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::TaskStatus;
use impkeeper_orchestrator::runner::{
    RunnerProviderAuth, RunnerRequest, RunnerRoute, run_next_task, run_next_task_with_approvals,
};
use impkeeper_orchestrator::{CheckpointDraft, Orchestrator};
use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
use impkeeper_runtime::{MAX_REPORT_BYTES, ToolContext, ToolJob};
use impkeeper_security::approvals::ApprovalStore;
use impkeeper_storage::{EmergencyTaskRef, JournalState, SteerUpdate};
use serde_json::json;

const PROJECT: &str = "project-a";
const TASK: &str = "task-1";
const REPORT_NAME: &str = "report.json";
const GOAL: &str =
    "Read the current project's report and return a JSON citation (test, file, line).";
const REPORT: &[u8] = include_bytes!("../../../fixtures/wp04/test-report.json");
const TOOL_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/tool-turn.sse");
const CITATION_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/citation-turn.sse");

fn fixed_clock(now: i64) -> (Arc<FixedClock>, Arc<dyn Clock>) {
    let fixed = Arc::new(FixedClock::new(now));
    let clock: Arc<dyn Clock> = fixed.clone();
    (fixed, clock)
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

struct GateServer {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
    received: Receiver<usize>,
    releases: Vec<SyncSender<()>>,
}

impl GateServer {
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
}

impl Drop for GateServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn checkpoint_steps(orch: &Orchestrator) -> Vec<i64> {
    orch.database()
        .list_checkpoint_history(PROJECT, TASK)
        .expect("history")
        .into_iter()
        .map(|checkpoint| checkpoint.step)
        .collect()
}

fn steer(
    orch: &mut Orchestrator,
    clock: &dyn Clock,
    redactor: &Redactor,
    from_step: i64,
    steps: Vec<i64>,
    approvals: Vec<String>,
) {
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    orch.steer(
        PROJECT,
        TASK,
        task.version,
        &SteerUpdate {
            from_step,
            invalidated_steps: steps,
            invalidated_approvals: approvals,
            note: None,
        },
        None,
        clock,
        redactor,
    )
    .expect("steer");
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

/// ADR 0160: a stop that activates during the provider turn while the task's
/// approved (pre-stop) approval is already bound makes the runtime stale
/// approval refusal (`emergency_stop_authority`) block the task at the safe
/// point with the live stop label instead of failing or dispatching.
#[test]
fn mid_turn_emergency_stop_activation_blocks_with_live_stop_label() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    {
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        orch.database_mut()
            .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
            .expect("task");
    }
    let server = GateServer::start(vec![(TOOL_TURN.to_vec(), true)]);
    let base_url = server.base_url();
    let db_for_thread = db_path.clone();
    let root_for_thread = root.clone();
    let base_url_for_thread = base_url.clone();
    let clock_for_thread = clock.clone();
    let handle = thread::spawn(move || {
        let mut orch = open_orchestrator(&db_for_thread, clock_for_thread.as_ref());
        let redactor = Redactor::empty();
        let req = request(&root_for_thread, TASK, &base_url_for_thread, true);
        let approvals = ApprovalStore::open_durable(
            &db_for_thread,
            Box::new(FixedClock::new(1_000)),
            redactor.clone(),
        )
        .expect("thread durable approvals");
        run_next_task_with_approvals(
            &mut orch,
            &req,
            file_job(&root_for_thread, None),
            clock_for_thread,
            &redactor,
            Some(&approvals),
        )
        .expect("runner thread")
    });
    server.wait_request(1);
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .activate_emergency_stop("owner", clock.as_ref())
        .expect("activate stop");
    server.release(0);
    let outcome = handle.join().expect("join runner");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("emergency_stop_active"));
    assert_eq!(outcome.status.as_deref(), Some("blocked"));
    assert_eq!(outcome.provider_turns, 1);
    assert!(!outcome.tool_dispatched);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.wait_reason.as_deref(), Some("emergency_stop_active"));
}

/// ADR 0160: when the stop activates and the task is released again during
/// the provider turn, the stale approval refusal blocks with
/// `approval_invalidated` instead of the live stop label.
#[test]
fn mid_turn_released_emergency_stop_blocks_with_approval_invalidated() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    {
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        orch.database_mut()
            .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
            .expect("task");
    }
    let server = GateServer::start(vec![(TOOL_TURN.to_vec(), true)]);
    let base_url = server.base_url();
    let db_for_thread = db_path.clone();
    let root_for_thread = root.clone();
    let base_url_for_thread = base_url.clone();
    let clock_for_thread = clock.clone();
    let handle = thread::spawn(move || {
        let mut orch = open_orchestrator(&db_for_thread, clock_for_thread.as_ref());
        let redactor = Redactor::empty();
        let req = request(&root_for_thread, TASK, &base_url_for_thread, true);
        let approvals = ApprovalStore::open_durable(
            &db_for_thread,
            Box::new(FixedClock::new(1_000)),
            redactor.clone(),
        )
        .expect("thread durable approvals");
        run_next_task_with_approvals(
            &mut orch,
            &req,
            file_job(&root_for_thread, None),
            clock_for_thread,
            &redactor,
            Some(&approvals),
        )
        .expect("runner thread")
    });
    server.wait_request(1);
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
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
    server.release(0);
    let outcome = handle.join().expect("join runner");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("approval_invalidated"));
    assert_eq!(outcome.status.as_deref(), Some("blocked"));
    assert_eq!(outcome.provider_turns, 1);
    assert!(!outcome.tool_dispatched);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.wait_reason.as_deref(), Some("approval_invalidated"));
}

#[test]
fn fresh_steering_invalidated_step_blocks_before_provider_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("task");
    steer(&mut orch, clock.as_ref(), &redactor, 1, vec![1], Vec::new());

    let server = FixtureServer::start(Vec::new());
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
    .expect("safe point run");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("steering_invalidated"));
    assert_eq!(outcome.status.as_deref(), Some("blocked"));
    assert_eq!(outcome.provider_turns, 0);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.checkpoints, 0);
    assert_eq!(outcome.journal_state, None);
    assert_eq!(server.request_count(), 0);
    assert!(!read.load(Ordering::SeqCst), "report job must not run");
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.wait_reason.as_deref(), Some("steering_invalidated"));
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none(),
        "blocked task must release its lease"
    );
    assert!(checkpoint_steps(&orch).is_empty());
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert!(orch.database().get_journal(&idem_key).is_err());
}

#[test]
fn fresh_steering_invalidated_approval_blocks_before_provider_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![FixtureResponse::sse(TOOL_TURN.to_vec())]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, false);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("approval wait run");
    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.wait_reason.as_deref(), Some("approval"));
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    orch.resume(PROJECT, TASK, task.version, clock.as_ref(), &redactor)
        .expect("resume");
    steer(
        &mut orch,
        clock.as_ref(),
        &redactor,
        1,
        Vec::new(),
        vec!["approval-000001".to_string()],
    );

    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, false);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("invalidated approval run");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("approval_invalidated"));
    assert_eq!(outcome.status.as_deref(), Some("blocked"));
    assert_eq!(outcome.provider_turns, 0);
    assert_eq!(outcome.journal_state, None);
    assert_eq!(server.request_count(), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.wait_reason.as_deref(), Some("approval_invalidated"));
}

#[test]
fn mid_turn_steering_blocks_at_dispatch_gate_without_journal_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    {
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        orch.database_mut()
            .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
            .expect("task");
    }
    let server = GateServer::start(vec![(TOOL_TURN.to_vec(), true)]);
    let base_url = server.base_url();
    let db_for_thread = db_path.clone();
    let root_for_thread = root.clone();
    let base_url_for_thread = base_url.clone();
    let clock_for_thread = clock.clone();
    let read = Arc::new(AtomicBool::new(false));
    let read_for_thread = read.clone();
    let handle = thread::spawn(move || {
        let mut orch = open_orchestrator(&db_for_thread, clock_for_thread.as_ref());
        let redactor = Redactor::empty();
        let req = request(&root_for_thread, TASK, &base_url_for_thread, true);
        run_next_task(
            &mut orch,
            &req,
            file_job(&root_for_thread, Some(read_for_thread)),
            clock_for_thread,
            &redactor,
        )
        .expect("runner thread")
    });
    server.wait_request(1);
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    steer(&mut orch, clock.as_ref(), &redactor, 2, vec![2], Vec::new());
    server.release(0);
    let outcome = handle.join().expect("join runner");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("steering_invalidated"));
    assert_eq!(outcome.status.as_deref(), Some("blocked"));
    assert_eq!(outcome.provider_turns, 1);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, None);
    assert!(server.received.try_recv().is_err());
    assert!(!read.load(Ordering::SeqCst), "report job must not run");
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert!(orch.database().get_journal(&idem_key).is_err());
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.wait_reason.as_deref(), Some("steering_invalidated"));
    assert_eq!(outcome.task_version, Some(task.version));
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none(),
        "blocked task must release its lease"
    );
}

#[test]
fn dispatch_gate_approval_invalidation_precedes_step_invalidation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    {
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        orch.database_mut()
            .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
            .expect("task");
    }
    let server = GateServer::start(vec![(TOOL_TURN.to_vec(), true)]);
    let base_url = server.base_url();
    let db_for_thread = db_path.clone();
    let root_for_thread = root.clone();
    let base_url_for_thread = base_url.clone();
    let clock_for_thread = clock.clone();
    let read = Arc::new(AtomicBool::new(false));
    let read_for_thread = read.clone();
    let handle = thread::spawn(move || {
        let mut orch = open_orchestrator(&db_for_thread, clock_for_thread.as_ref());
        let redactor = Redactor::empty();
        let req = request(&root_for_thread, TASK, &base_url_for_thread, true);
        run_next_task(
            &mut orch,
            &req,
            file_job(&root_for_thread, Some(read_for_thread)),
            clock_for_thread,
            &redactor,
        )
        .expect("runner thread")
    });
    server.wait_request(1);
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    steer(
        &mut orch,
        clock.as_ref(),
        &redactor,
        2,
        vec![2],
        vec!["approval-000001".to_string()],
    );
    server.release(0);
    let outcome = handle.join().expect("join runner");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("approval_invalidated"));
    assert_eq!(outcome.status.as_deref(), Some("blocked"));
    assert_eq!(outcome.provider_turns, 1);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, None);
    assert!(!read.load(Ordering::SeqCst));
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert!(orch.database().get_journal(&idem_key).is_err());
}

#[test]
fn dispatch_gate_stop_precedes_step_invalidation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    {
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        orch.database_mut()
            .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
            .expect("task");
    }
    let server = GateServer::start(vec![(TOOL_TURN.to_vec(), true)]);
    let base_url = server.base_url();
    let db_for_thread = db_path.clone();
    let root_for_thread = root.clone();
    let base_url_for_thread = base_url.clone();
    let clock_for_thread = clock.clone();
    let read = Arc::new(AtomicBool::new(false));
    let read_for_thread = read.clone();
    let handle = thread::spawn(move || {
        let mut orch = open_orchestrator(&db_for_thread, clock_for_thread.as_ref());
        let redactor = Redactor::empty();
        let req = request(&root_for_thread, TASK, &base_url_for_thread, true);
        run_next_task(
            &mut orch,
            &req,
            file_job(&root_for_thread, Some(read_for_thread)),
            clock_for_thread,
            &redactor,
        )
        .expect("runner thread")
    });
    server.wait_request(1);
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    steer(
        &mut orch,
        clock.as_ref(),
        &redactor,
        2,
        vec![2],
        vec!["approval-000001".to_string()],
    );
    orch.activate_emergency_stop("fixture", None, clock.as_ref())
        .expect("activate stop");
    server.release(0);
    let outcome = handle.join().expect("join runner");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("emergency_stop_active"));
    assert_eq!(outcome.status.as_deref(), Some("blocked"));
    assert_eq!(outcome.provider_turns, 1);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, None);
    assert!(!read.load(Ordering::SeqCst));
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert!(orch.database().get_journal(&idem_key).is_err());
}

#[test]
fn continuation_completion_step_steering_blocks_before_finish() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let server = GateServer::start(vec![
        (TOOL_TURN.to_vec(), false),
        (CITATION_TURN.to_vec(), true),
    ]);
    let base_url = server.base_url();
    let db_for_thread = db_path.clone();
    let root_for_thread = root.clone();
    let base_url_for_thread = base_url.clone();
    let clock_for_thread = clock.clone();
    let handle = thread::spawn(move || {
        let mut orch = open_orchestrator(&db_for_thread, clock_for_thread.as_ref());
        let redactor = Redactor::empty();
        let req = request(&root_for_thread, TASK, &base_url_for_thread, true);
        run_next_task(
            &mut orch,
            &req,
            file_job(&root_for_thread, None),
            clock_for_thread,
            &redactor,
        )
        .expect("runner thread")
    });
    server.wait_request(2);
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    steer(&mut orch, clock.as_ref(), &redactor, 3, vec![3], Vec::new());
    server.release(1);
    let outcome = handle.join().expect("join runner");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("steering_invalidated"));
    assert_eq!(outcome.status.as_deref(), Some("blocked"));
    assert_eq!(outcome.provider_turns, 2);
    assert_eq!(outcome.checkpoints, 2);
    assert_eq!(outcome.checkpoint_version, Some(2));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert_eq!(
        orch.database()
            .get_journal(&idem_key)
            .expect("journal")
            .state,
        JournalState::Confirmed
    );
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.wait_reason.as_deref(), Some("steering_invalidated"));
    assert_eq!(outcome.task_version, Some(task.version));
    assert_eq!(checkpoint_steps(&orch), vec![1, 2]);
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none(),
        "blocked task must release its lease"
    );
}

#[test]
fn resume_steering_invalidated_step_blocks_before_continuation_turn() {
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
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    orch.resume(PROJECT, TASK, task.version, clock.as_ref(), &redactor)
        .expect("resume");
    steer(&mut orch, clock.as_ref(), &redactor, 2, vec![2], Vec::new());

    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, false);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("blocked continue run");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("steering_invalidated"));
    assert_eq!(outcome.status.as_deref(), Some("blocked"));
    assert_eq!(outcome.provider_turns, 0);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(server.request_count(), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.wait_reason.as_deref(), Some("steering_invalidated"));
    assert_eq!(checkpoint_steps(&orch), vec![1, 2]);
}

#[test]
fn emergency_stop_at_confirmation_blocks_before_continuation_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let activated = orch
        .activate_emergency_stop("fixture", None, clock.as_ref())
        .expect("activate stop");
    orch.release_emergency_stop(
        "fixture",
        activated.state.version,
        &[],
        None,
        clock.as_ref(),
    )
    .expect("release stop");
    {
        let conn = rusqlite::Connection::open(&db_path).expect("raw connection");
        conn.execute_batch(
            "CREATE TRIGGER fixture_stop_on_confirm
             AFTER UPDATE ON journal WHEN NEW.state = 'confirmed'
             BEGIN
               UPDATE emergency_stop_state
               SET active = 1, stop_epoch = stop_epoch + 1, version = version + 1
               WHERE id = 1;
             END;",
        )
        .expect("trigger");
    }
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
    .expect("stopped continuation run");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("emergency_stop_active"));
    assert_eq!(outcome.status.as_deref(), Some("blocked"));
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(server.request_count(), 1);
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Confirmed);
    assert_eq!(checkpoint_steps(&orch), vec![1, 2]);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.wait_reason.as_deref(), Some("emergency_stop_active"));
}

#[test]
fn finalize_with_invalidated_step_blocks_without_completion() {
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
    orch.claim_next(PROJECT, "second-crashed", 60, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claimed");
    let mut completion = CheckpointDraft::minimal(3, GOAL, "complete");
    completion.progress = vec!["report_read".into(), "citation_verified".into()];
    completion.verification = vec!["citation_verified".into()];
    completion.external_effects = vec!["read_test_report".into()];
    orch.checkpoint(PROJECT, TASK, &completion, clock.as_ref(), &redactor)
        .expect("completion checkpoint");
    switch.set(1_200);
    steer(&mut orch, clock.as_ref(), &redactor, 2, vec![2], Vec::new());

    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, false);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("blocked finalize run");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("steering_invalidated"));
    assert_eq!(outcome.status.as_deref(), Some("blocked"));
    assert_eq!(outcome.provider_turns, 0);
    assert_eq!(outcome.checkpoints, 0);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(server.request_count(), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.wait_reason.as_deref(), Some("steering_invalidated"));
    assert_eq!(checkpoint_steps(&orch), vec![1, 2, 3]);
}

#[test]
fn blocked_steering_task_stays_blocked_on_resume_and_retry() {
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
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    orch.resume(PROJECT, TASK, task.version, clock.as_ref(), &redactor)
        .expect("resume");
    steer(&mut orch, clock.as_ref(), &redactor, 2, vec![2], Vec::new());
    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, false);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("blocked continue run");
    assert_eq!(outcome.reason.as_deref(), Some("steering_invalidated"));

    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    let task = orch
        .resume(PROJECT, TASK, task.version, clock.as_ref(), &redactor)
        .expect("explicit resume");
    assert_eq!(task.status, TaskStatus::Queued);
    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, false);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("resumed blocked run");
    assert_eq!(outcome.reason.as_deref(), Some("steering_invalidated"));
    assert_eq!(outcome.status.as_deref(), Some("blocked"));
    assert_eq!(server.request_count(), 0);

    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    let task = orch
        .retry(PROJECT, TASK, task.version, None, clock.as_ref(), &redactor)
        .expect("explicit retry");
    assert_eq!(task.status, TaskStatus::Queued);
    assert_eq!(task.attempt, 2);
    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, false);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("retried blocked run");
    assert_eq!(outcome.reason.as_deref(), Some("steering_invalidated"));
    assert_eq!(outcome.status.as_deref(), Some("blocked"));
    assert_eq!(server.request_count(), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.attempt, 2);
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert_eq!(
        orch.database()
            .get_journal(&idem_key)
            .expect("journal")
            .state,
        JournalState::Confirmed
    );
}

#[test]
fn emergency_start_errors_map_to_fixed_labels() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.activate_emergency_stop("fixture", None, clock.as_ref())
        .expect("activate stop");
    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let error = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect_err("active stop must fail closed");
    assert_eq!(error.label(), "emergency_stop_active");
    assert_eq!(server.request_count(), 0);

    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let switch = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let clock: Arc<dyn Clock> = switch.clone();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("task");
    orch.claim_next(PROJECT, "runner-test", 1, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claimed");
    let activated = orch
        .activate_emergency_stop("fixture", None, clock.as_ref())
        .expect("activate stop");
    orch.release_emergency_stop(
        "fixture",
        activated.state.version,
        &[],
        None,
        clock.as_ref(),
    )
    .expect("release stop");
    switch.set(1_002);
    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, true);
    let error = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect_err("unreleased halted task must fail closed");
    assert_eq!(error.label(), "emergency_stop_not_released");
    assert_eq!(server.request_count(), 0);
}

#[test]
fn finalize_under_active_stop_completes_already_finished_work() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner.sqlite");
    let root = project_root(dir.path(), Some(REPORT));
    let switch = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let clock: Arc<dyn Clock> = switch.clone();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let activated = orch
        .activate_emergency_stop("fixture", None, clock.as_ref())
        .expect("activate stop");
    orch.release_emergency_stop(
        "fixture",
        activated.state.version,
        &[],
        None,
        clock.as_ref(),
    )
    .expect("release stop");
    crashed_after_confirmed_read(&mut orch, &root, &switch, &redactor);
    switch.set(1_100);
    orch.database_mut()
        .reclaim_stale_lease(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("reclaim");
    orch.claim_next(PROJECT, "second-crashed", 60, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claimed");
    let mut completion = CheckpointDraft::minimal(3, GOAL, "complete");
    completion.progress = vec!["report_read".into(), "citation_verified".into()];
    completion.verification = vec!["citation_verified".into()];
    completion.external_effects = vec!["read_test_report".into()];
    orch.checkpoint(PROJECT, TASK, &completion, clock.as_ref(), &redactor)
        .expect("completion checkpoint");
    switch.set(1_200);
    {
        let conn = rusqlite::Connection::open(&db_path).expect("raw connection");
        conn.execute_batch(
            "CREATE TRIGGER fixture_stop_on_claim
             AFTER INSERT ON events
             WHEN NEW.type = 'task_status_changed'
               AND json_extract(NEW.payload_json, '$.reason') = 'lease_acquired'
             BEGIN
               UPDATE emergency_stop_state
               SET active = 1, stop_epoch = stop_epoch + 1, version = version + 1
               WHERE id = 1;
             END;",
        )
        .expect("trigger");
    }

    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url, false);
    let outcome = run_next_task(
        &mut orch,
        &req,
        file_job(&root, None),
        clock.clone(),
        &redactor,
    )
    .expect("stop-safe finalize run");

    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.reason, None);
    assert_eq!(outcome.provider_turns, 0);
    assert_eq!(outcome.checkpoints, 0);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(server.request_count(), 0);
    assert!(
        orch.emergency_stop_state().expect("stop state").active,
        "stop must have been active at completion"
    );
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(checkpoint_steps(&orch), vec![1, 2, 3]);
}
