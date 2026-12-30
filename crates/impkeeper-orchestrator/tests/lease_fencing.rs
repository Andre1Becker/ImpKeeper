//! Fixture-backed tests for the lease-fenced continuation dispatch, fenced
//! quota-wait mutation and fenced failover application slice (runner contract
//! version 23, orchestrator contract 38, quota/failover contract 8).

mod support;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};
use std::thread;
use std::time::Duration;

use impkeeper_core::clock::Clock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::quota::FailureClass;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_orchestrator::runner::{
    RunnerProviderAuth, RunnerRequest, RunnerRoute, run_next_task,
};
use impkeeper_orchestrator::{
    CheckpointDraft, FailoverActionDraft, FailoverApplyDraft, FailoverDecisionDraft,
    FailoverResolution, Orchestrator, OrchestratorError, ProjectPolicy, ProviderFailureDraft,
    ProviderFailureInput, RouteMode, TaskAuthorityRefs, ThresholdStage, route_breaker_key,
};
use impkeeper_providers::backoff::BackoffPolicy;
use impkeeper_providers::contract::{ErrorKind, ProviderKind};
use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
use impkeeper_providers::quota_failover::RouteRequirements;
use impkeeper_runtime::{MAX_REPORT_BYTES, ToolContext, ToolJob};
use impkeeper_storage::{LeaseProof, StorageError, WaitRequest};
use serde_json::json;

const PROJECT: &str = "project-a";
const TASK: &str = "task-1";
const REPORT_NAME: &str = "report.json";
const GOAL: &str =
    "Read the current project's report and return a JSON citation (test, file, line).";
const REPORT: &[u8] = include_bytes!("../../../fixtures/wp04/test-report.json");
const TOOL_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/tool-turn.sse");

fn open_orchestrator(db_path: &Path, clock: &dyn Clock) -> Orchestrator {
    let mut random = DeterministicRandom::new(7);
    let mut orch = Orchestrator::open(db_path, clock, &mut random).expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn project_root(dir: &Path) -> PathBuf {
    let root = dir.join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    fs::write(root.join(REPORT_NAME), REPORT).expect("report file");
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

fn request<'a>(root: &'a Path, task: &'a str, base_url: &'a str) -> RunnerRequest<'a> {
    RunnerRequest {
        project_id: PROJECT,
        task_id: task,
        goal: GOAL,
        project_root: root,
        report: REPORT_NAME,
        owner: "runner-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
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

fn decision_draft<'a>(
    project_id: &'a str,
    task_id: &'a str,
    note: &'a str,
) -> FailoverDecisionDraft<'a> {
    FailoverDecisionDraft {
        project_id,
        task_id,
        failure_class: FailureClass::Quota,
        route_mode: RouteMode::Automatic,
        policy: ProjectPolicy::Standard,
        selected_provider: None,
        selected_model: None,
        selected_effort: None,
        threshold_stage: ThresholdStage::Normal,
        paid_fallback_authorized: false,
        paid_fallback_billed: false,
        exclusions: &[],
        note,
    }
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

struct GateServer {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
    received: Receiver<usize>,
    releases: Vec<SyncSender<()>>,
}

impl GateServer {
    fn start(script: Vec<(u16, Vec<u8>, bool)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind gate listener");
        let addr = listener.local_addr().expect("gate addr");
        let shutdown = Arc::new(AtomicBool::new(false));
        let flag = shutdown.clone();
        let (received_tx, received) = channel();
        let mut releases = Vec::new();
        let mut receivers = Vec::new();
        let mut gated = Vec::new();
        for (status, body, gate) in script {
            let (tx, rx) = sync_channel::<()>(1);
            releases.push(tx);
            receivers.push(rx);
            gated.push((status, body, gate));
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
                let Some((status, response, gate)) = gated.get(index) else {
                    break;
                };
                if *gate {
                    let _ = receivers[index].recv_timeout(Duration::from_secs(5));
                }
                let content_type = if *status == 200 {
                    "text/event-stream"
                } else {
                    "application/json"
                };
                let mut header = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n",
                    response.len()
                );
                if *status == 429 {
                    header.push_str("Retry-After: 12\r\n");
                }
                header.push_str("\r\n");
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

fn event_count(db_path: &Path) -> i64 {
    rusqlite::Connection::open(db_path)
        .expect("raw connection")
        .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
        .expect("event count")
}

fn breaker_row_count(db_path: &Path) -> i64 {
    rusqlite::Connection::open(db_path)
        .expect("raw connection")
        .query_row("SELECT COUNT(*) FROM circuit_breaker_state", [], |row| {
            row.get(0)
        })
        .expect("breaker count")
}

fn failover_decision_count(db_path: &Path) -> i64 {
    rusqlite::Connection::open(db_path)
        .expect("raw connection")
        .query_row("SELECT COUNT(*) FROM failover_decisions", [], |row| {
            row.get(0)
        })
        .expect("decision count")
}

#[test]
fn wait_fenced_requires_current_lease_and_keeps_task_unchanged() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fencing.sqlite");
    let clock = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("task");
    let claimed = orch
        .claim_next(PROJECT, "runner-test", 1, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claimed");
    let version = claimed.task.version;
    let events_before = event_count(&db_path);
    let request = WaitRequest {
        project_id: PROJECT,
        task_id: TASK,
        expected_version: version,
        reason: WaitReason::Input,
        resume_policy: ResumePolicy::Manual,
        next_eligible_at: None,
    };

    let stale = orch.wait_fenced(
        &request,
        LeaseProof {
            owner: "other-worker",
            lease_epoch: claimed.lease.lease_epoch,
        },
        clock.as_ref(),
        &redactor,
    );
    assert!(matches!(
        stale,
        Err(OrchestratorError::Storage(StorageError::StaleLease { .. }))
    ));
    let wrong_epoch = orch.wait_fenced(
        &request,
        LeaseProof {
            owner: "runner-test",
            lease_epoch: claimed.lease.lease_epoch + 1,
        },
        clock.as_ref(),
        &redactor,
    );
    assert!(matches!(
        wrong_epoch,
        Err(OrchestratorError::Storage(StorageError::StaleLease { .. }))
    ));
    clock.set(1_002);
    let expired = orch.wait_fenced(
        &request,
        LeaseProof {
            owner: "runner-test",
            lease_epoch: claimed.lease.lease_epoch,
        },
        clock.as_ref(),
        &redactor,
    );
    assert!(matches!(
        expired,
        Err(OrchestratorError::Storage(
            StorageError::LeaseExpired { .. }
        ))
    ));
    let unchanged = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(unchanged.version, version);
    assert_eq!(unchanged.status, TaskStatus::Running);
    assert_eq!(unchanged.wait_reason, None);
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_some()
    );
    assert_eq!(event_count(&db_path), events_before);

    clock.set(1_000);
    let current = orch
        .wait_fenced(
            &request,
            LeaseProof {
                owner: "runner-test",
                lease_epoch: claimed.lease.lease_epoch,
            },
            clock.as_ref(),
            &redactor,
        )
        .expect("current proof applies wait");
    assert_eq!(current.version, version + 1);
    assert_eq!(current.status, TaskStatus::Waiting);
    assert_eq!(current.wait_reason.as_deref(), Some("input"));
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none()
    );
    assert_eq!(event_count(&db_path), events_before + 1);

    // Missing lease: task is claimed, then the lease row disappears.
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fencing.sqlite");
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("task");
    let claimed = orch
        .claim_next(PROJECT, "runner-test", 60, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claimed");
    rusqlite::Connection::open(&db_path)
        .expect("raw connection")
        .execute("DELETE FROM task_leases WHERE task_id = ?1", [TASK])
        .expect("delete lease");
    let missing = orch.wait_fenced(
        &WaitRequest {
            project_id: PROJECT,
            task_id: TASK,
            expected_version: claimed.task.version,
            reason: WaitReason::Input,
            resume_policy: ResumePolicy::Manual,
            next_eligible_at: None,
        },
        LeaseProof {
            owner: "runner-test",
            lease_epoch: claimed.lease.lease_epoch,
        },
        clock.as_ref(),
        &redactor,
    );
    assert!(matches!(
        missing,
        Err(OrchestratorError::Storage(
            StorageError::LeaseNotFound { .. }
        ))
    ));
    let unchanged = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(unchanged.version, claimed.task.version);
    assert_eq!(unchanged.status, TaskStatus::Running);
    assert_eq!(unchanged.wait_reason, None);
}

#[test]
fn apply_failover_fenced_requires_current_lease_and_writes_nothing_on_refusal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fencing.sqlite");
    let clock = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("task");
    let claimed = orch
        .claim_next(PROJECT, "runner-test", 1, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claimed");
    let draft = || FailoverApplyDraft {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: claimed.task.version,
        decision: decision_draft(PROJECT, TASK, "fenced record"),
        action: FailoverActionDraft::RecordOnly,
    };

    let stale = orch.database_mut().apply_failover_fenced(
        draft(),
        LeaseProof {
            owner: "other-worker",
            lease_epoch: claimed.lease.lease_epoch,
        },
        clock.as_ref(),
        &redactor,
    );
    assert!(matches!(stale, Err(StorageError::StaleLease { .. })));
    clock.set(1_002);
    let expired = orch.database_mut().apply_failover_fenced(
        draft(),
        LeaseProof {
            owner: "runner-test",
            lease_epoch: claimed.lease.lease_epoch,
        },
        clock.as_ref(),
        &redactor,
    );
    assert!(matches!(expired, Err(StorageError::LeaseExpired { .. })));
    assert_eq!(failover_decision_count(&db_path), 0);
    let unchanged = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(unchanged.version, claimed.task.version);
    assert_eq!(unchanged.status, TaskStatus::Running);

    rusqlite::Connection::open(&db_path)
        .expect("raw connection")
        .execute("DELETE FROM task_leases WHERE task_id = ?1", [TASK])
        .expect("delete lease");
    let missing = orch.database_mut().apply_failover_fenced(
        draft(),
        LeaseProof {
            owner: "runner-test",
            lease_epoch: claimed.lease.lease_epoch,
        },
        clock.as_ref(),
        &redactor,
    );
    assert!(matches!(missing, Err(StorageError::LeaseNotFound { .. })));
    assert_eq!(failover_decision_count(&db_path), 0);

    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fencing.sqlite");
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("task");
    let claimed = orch
        .claim_next(PROJECT, "runner-test", 60, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claimed");
    let applied = orch
        .database_mut()
        .apply_failover_fenced(
            FailoverApplyDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: claimed.task.version,
                decision: decision_draft(PROJECT, TASK, "fenced record"),
                action: FailoverActionDraft::RecordOnly,
            },
            LeaseProof {
                owner: "runner-test",
                lease_epoch: claimed.lease.lease_epoch,
            },
            clock.as_ref(),
            &redactor,
        )
        .expect("current proof applies");
    let _ = applied;
    assert_eq!(failover_decision_count(&db_path), 1);
}

#[test]
fn handle_provider_failure_fenced_requires_current_lease() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fencing.sqlite");
    let clock = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("task");
    let claimed = orch
        .claim_next(PROJECT, "runner-test", 1, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claimed");
    let breaker = route_breaker_key(
        ProviderKind::OpenAiCompatible,
        "acct-runner",
        "fixture-model",
    );
    let policy = BackoffPolicy {
        max_attempts: 1,
        ..BackoffPolicy::default()
    };
    let requirements = RouteRequirements::default();
    let refs = TaskAuthorityRefs::default();
    let mut random = DeterministicRandom::new(3);
    let draft = |version: u32| ProviderFailureDraft {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: version,
        failure: ProviderFailureInput::Normalized(ErrorKind::QuotaExhausted),
        breaker_key: &breaker,
        breaker_failure_threshold: 2,
        breaker_open_duration_s: 600,
        quota_reset_at: None,
        wait_attempt: policy.max_attempts,
        wait_policy: &policy,
        wait_limit_seconds: 3_600,
        wait_resume_policy: ResumePolicy::Auto,
        candidates: &[],
        requirements: &requirements,
        handover: None,
        decision_note: "quota exhausted fenced",
        authority: None,
        authority_refs: &refs,
    };
    let events_before = event_count(&db_path);

    let stale = orch.handle_provider_failure_fenced(
        draft(claimed.task.version),
        LeaseProof {
            owner: "other-worker",
            lease_epoch: claimed.lease.lease_epoch,
        },
        clock.as_ref(),
        &mut random,
        &redactor,
    );
    assert!(matches!(
        stale,
        Err(OrchestratorError::Storage(StorageError::StaleLease { .. }))
    ));
    clock.set(1_002);
    let expired = orch.handle_provider_failure_fenced(
        draft(claimed.task.version),
        LeaseProof {
            owner: "runner-test",
            lease_epoch: claimed.lease.lease_epoch,
        },
        clock.as_ref(),
        &mut random,
        &redactor,
    );
    assert!(matches!(
        expired,
        Err(OrchestratorError::Storage(
            StorageError::LeaseExpired { .. }
        ))
    ));
    assert_eq!(failover_decision_count(&db_path), 0);
    assert_eq!(event_count(&db_path), events_before);
    assert_eq!(breaker_row_count(&db_path), 0);
    let unchanged = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(unchanged.version, claimed.task.version);
    assert_eq!(unchanged.status, TaskStatus::Running);
    rusqlite::Connection::open(&db_path)
        .expect("raw connection")
        .execute("DELETE FROM task_leases WHERE task_id = ?1", [TASK])
        .expect("delete lease");
    let missing = orch.handle_provider_failure_fenced(
        draft(claimed.task.version),
        LeaseProof {
            owner: "runner-test",
            lease_epoch: claimed.lease.lease_epoch,
        },
        clock.as_ref(),
        &mut random,
        &redactor,
    );
    assert!(matches!(
        missing,
        Err(OrchestratorError::Storage(
            StorageError::LeaseNotFound { .. }
        ))
    ));
    assert_eq!(failover_decision_count(&db_path), 0);
    assert_eq!(event_count(&db_path), events_before);
    assert_eq!(breaker_row_count(&db_path), 0);

    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fencing.sqlite");
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("task");
    let claimed = orch
        .claim_next(PROJECT, "runner-test", 60, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claimed");
    let resolution = orch
        .handle_provider_failure_fenced(
            draft(claimed.task.version),
            LeaseProof {
                owner: "runner-test",
                lease_epoch: claimed.lease.lease_epoch,
            },
            clock.as_ref(),
            &mut random,
            &redactor,
        )
        .expect("current proof applies");
    assert!(matches!(
        resolution,
        FailoverResolution::WaitExhausted(_) | FailoverResolution::Recorded(_)
    ));
    assert_eq!(failover_decision_count(&db_path), 1);
    assert_eq!(breaker_row_count(&db_path), 0);
}

#[test]
fn continuation_resume_lost_lease_blocks_before_provider_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fencing.sqlite");
    let root = project_root(dir.path());
    let clock: Arc<dyn Clock> = Arc::new(SwitchClock(AtomicI64::new(1_000)));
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
    let req = request(&root, TASK, &base_url);
    let outcome =
        run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor).expect("phase a");
    assert_eq!(outcome.outcome, "waiting");
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    orch.resume(PROJECT, TASK, task.version, clock.as_ref(), &redactor)
        .expect("resume");
    {
        let conn = rusqlite::Connection::open(&db_path).expect("raw connection");
        conn.execute_batch(
            "CREATE TRIGGER fixture_expire_lease_on_claim
             AFTER INSERT ON events
             WHEN NEW.type = 'task_status_changed'
               AND json_extract(NEW.payload_json, '$.reason') = 'lease_acquired'
             BEGIN
               UPDATE task_leases SET expires_at = acquired_at WHERE task_id = 'task-1';
             END;",
        )
        .expect("trigger");
    }
    let server = FixtureServer::start(Vec::new());
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url);
    let outcome = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("resumed run");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("lease_lost"));
    assert_eq!(outcome.status.as_deref(), Some("running"));
    assert_eq!(outcome.provider_turns, 0);
    assert_eq!(outcome.checkpoints, 0);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(server.request_count(), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Running);
    assert_eq!(outcome.task_version, Some(task.version));
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert_eq!(
        orch.database()
            .get_journal(&idem_key)
            .expect("journal")
            .state,
        impkeeper_storage::JournalState::Confirmed
    );
}

#[test]
fn fresh_continuation_lost_lease_fails_with_lease_lost_before_second_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fencing.sqlite");
    let root = project_root(dir.path());
    let clock: Arc<dyn Clock> = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    {
        let conn = rusqlite::Connection::open(&db_path).expect("raw connection");
        conn.execute_batch(
            "CREATE TRIGGER fixture_expire_lease_on_confirm
             AFTER UPDATE ON journal
             WHEN NEW.state = 'confirmed'
             BEGIN
               UPDATE task_leases SET expires_at = acquired_at WHERE task_id = 'task-1';
             END;",
        )
        .expect("trigger");
    }
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::sse(include_bytes!("../../../fixtures/wp04/citation-turn.sse").to_vec()),
    ]);
    let base_url = server.base_url();
    let req = request(&root, TASK, &base_url);
    let outcome = run_next_task(&mut orch, &req, file_job(&root), clock.clone(), &redactor)
        .expect("fresh run");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("lease_lost"));
    assert_eq!(outcome.status.as_deref(), Some("running"));
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(outcome.checkpoints, 2);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(server.request_count(), 1);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Running);
    assert_eq!(outcome.task_version, Some(task.version));
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert_eq!(
        orch.database()
            .get_journal(&idem_key)
            .expect("journal")
            .state,
        impkeeper_storage::JournalState::Confirmed
    );
}

#[test]
fn quota_wait_with_expired_lease_is_refused_atomically() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fencing.sqlite");
    let root = project_root(dir.path());
    let switch = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let clock: Arc<dyn Clock> = switch.clone();
    let quart = (
        429u16,
        json!({"error": {"code": "rate_limit_exceeded", "message": "slow down"}})
            .to_string()
            .into_bytes(),
        true,
    );
    let server = GateServer::start(vec![(200u16, TOOL_TURN.to_vec(), false), quart]);
    let base_url = server.base_url();
    let db_for_thread = db_path.clone();
    let root_for_thread = root.clone();
    let base_url_for_thread = base_url.clone();
    let clock_for_thread = clock.clone();
    let handle = thread::spawn(move || {
        let mut orch = open_orchestrator(&db_for_thread, clock_for_thread.as_ref());
        let redactor = Redactor::empty();
        let req = request(&root_for_thread, TASK, &base_url_for_thread);
        run_next_task(
            &mut orch,
            &req,
            file_job(&root_for_thread),
            clock_for_thread,
            &redactor,
        )
        .expect("runner thread")
    });
    server.wait_request(2);
    switch.set(1_100);
    server.release(1);
    let outcome = handle.join().expect("join runner");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("lease_expired"));
    assert_eq!(outcome.status.as_deref(), Some("running"));
    assert_eq!(outcome.provider_turns, 2);
    assert_eq!(outcome.checkpoints, 2);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    let orch = open_orchestrator(&db_path, clock.as_ref());
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Running);
    assert_eq!(task.wait_reason, None);
    assert_eq!(outcome.task_version, Some(task.version));
    assert!(task.version >= 2);
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_some()
    );
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert_eq!(
        orch.database()
            .get_journal(&idem_key)
            .expect("journal")
            .state,
        impkeeper_storage::JournalState::Confirmed
    );
}

#[test]
fn handle_provider_failure_fenced_applies_wait_with_current_lease() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fencing.sqlite");
    let clock = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("task");
    let claimed = orch
        .claim_next(PROJECT, "runner-test", 60, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claimed");
    let checkpoint = CheckpointDraft::minimal(1, GOAL, "goal");
    let _saved = orch
        .checkpoint(PROJECT, TASK, &checkpoint, clock.as_ref(), &redactor)
        .expect("checkpoint");
    let version = orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task")
        .version;
    let breaker = route_breaker_key(
        ProviderKind::OpenAiCompatible,
        "acct-runner",
        "fixture-model",
    );
    let policy = BackoffPolicy::default();
    let requirements = RouteRequirements::default();
    let refs = TaskAuthorityRefs::default();
    let mut random = DeterministicRandom::new(3);
    let resolution = orch
        .handle_provider_failure_fenced(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: version,
                failure: ProviderFailureInput::Normalized(ErrorKind::QuotaExhausted),
                breaker_key: &breaker,
                breaker_failure_threshold: 2,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &[],
                requirements: &requirements,
                handover: None,
                decision_note: "quota wait fenced",
                authority: None,
                authority_refs: &refs,
            },
            LeaseProof {
                owner: claimed.lease.owner.as_str(),
                lease_epoch: claimed.lease.lease_epoch,
            },
            clock.as_ref(),
            &mut random,
            &redactor,
        )
        .expect("current proof applies wait");
    let task = match resolution {
        FailoverResolution::Waiting { task, .. } => task,
        other => panic!("expected waiting, got {other:?}"),
    };
    assert_eq!(task.status, TaskStatus::WaitingForQuota);
    assert_eq!(task.wait_reason.as_deref(), Some("quota"));
    assert_eq!(task.version, version + 1);
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none()
    );
    assert_eq!(failover_decision_count(&db_path), 1);
}

#[test]
fn quota_wait_with_stale_owner_lease_is_refused_atomically() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fencing.sqlite");
    let root = project_root(dir.path());
    let switch = Arc::new(SwitchClock(AtomicI64::new(1_000)));
    let clock: Arc<dyn Clock> = switch.clone();
    let quart = (
        429u16,
        json!({"error": {"code": "rate_limit_exceeded", "message": "slow down"}})
            .to_string()
            .into_bytes(),
        true,
    );
    let server = GateServer::start(vec![(200u16, TOOL_TURN.to_vec(), false), quart]);
    let base_url = server.base_url();
    let db_for_thread = db_path.clone();
    let root_for_thread = root.clone();
    let base_url_for_thread = base_url.clone();
    let clock_for_thread = clock.clone();
    let handle = thread::spawn(move || {
        let mut orch = open_orchestrator(&db_for_thread, clock_for_thread.as_ref());
        let redactor = Redactor::empty();
        let req = request(&root_for_thread, TASK, &base_url_for_thread);
        run_next_task(
            &mut orch,
            &req,
            file_job(&root_for_thread),
            clock_for_thread,
            &redactor,
        )
        .expect("runner thread")
    });
    server.wait_request(2);
    rusqlite::Connection::open(&db_path)
        .expect("raw connection")
        .execute(
            "UPDATE task_leases SET owner = 'intruder' WHERE task_id = ?1",
            [TASK],
        )
        .expect("steal lease owner");
    server.release(1);
    let outcome = handle.join().expect("join runner");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("stale_lease"));
    assert_eq!(outcome.status.as_deref(), Some("running"));
    assert_eq!(outcome.provider_turns, 2);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    let orch = open_orchestrator(&db_path, clock.as_ref());
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Running);
    assert_eq!(task.wait_reason, None);
    assert_eq!(outcome.task_version, Some(task.version));
    let lease = orch
        .database()
        .get_lease(PROJECT, TASK)
        .expect("lease")
        .expect("lease exists");
    assert_eq!(lease.owner, "intruder");
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert_eq!(
        orch.database()
            .get_journal(&idem_key)
            .expect("journal")
            .state,
        impkeeper_storage::JournalState::Confirmed
    );
}
