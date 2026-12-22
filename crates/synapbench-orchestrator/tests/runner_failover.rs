//! Fixture-backed runner tests for the quota-failure failover path (runner
//! contract version 8). The quota error is injected by a scripted loopback
//! fixture provider response at the adapter boundary; every assertion here is
//! fixture evidence, never live provider evidence.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use rusqlite::params;
use serde_json::json;
use synapbench_core::clock::{Clock, FixedClock};
use synapbench_core::event::EventType;
use synapbench_core::ids::DeterministicRandom;
use synapbench_core::quota::ProjectPolicy;
use synapbench_core::redaction::Redactor;
use synapbench_core::task::{ResumePolicy, TaskStatus};
use synapbench_orchestrator::runner::{
    RUNNER_CONTRACT_VERSION, RunnerFailover, RunnerFailoverRoute, RunnerProviderAuth,
    RunnerRequest, RunnerRoute, run_next_task, validate_request,
};
use synapbench_orchestrator::service::{ServeRequest, ServeSeed, serve_loop};
use synapbench_orchestrator::{
    CheckpointDraft, ContextEntryDraft, FailoverHandoverBuildFields, FailoverHandoverFields,
    FailoverResolution, FinishRequest, Orchestrator, ProviderFailureDraft, ProviderFailureInput,
    RotationReason, RotationResource, TaskAuthorityRefs, TaskRevalidation, route_breaker_key,
};
use synapbench_providers::backoff::BackoffPolicy;
use synapbench_providers::capability::{
    CapabilityRegistry, ConsentDecision, ModelCapabilities, ModelDescriptor, ProviderRuntimeGate,
};
use synapbench_providers::contract::{Effort, ErrorKind, Modality, ProviderKind, RouteClass};
use synapbench_providers::fixture_server::{FixtureResponse, FixtureServer};
use synapbench_providers::quota_failover::{QuotaState, RouteCandidate, RouteRequirements};
use synapbench_runtime::{MAX_REPORT_BYTES, ToolContext, ToolJob};
use synapbench_security::approvals::ApprovalStore;
use synapbench_security::audit::AuditLog;
use synapbench_security::broker::{Broker, Grant, TargetRule};
use synapbench_security::vault::{KdfParams, UnlockMode, Vault};
use synapbench_storage::{
    FinishOutcome, JournalState, LeaseProof, NewEffect, ReplayOutcome, StorageError,
};

const PROJECT: &str = "project-a";
const TASK: &str = "task-1";
const REPORT_NAME: &str = "report.json";
const GOAL: &str =
    "Read the current project's report and return a JSON citation (test, file, line).";
const ANSWER: &str = "`rejects_empty_name` failed at `src/validation.rs:27`.";
const ACCOUNT_A: &str = "acct-runner";
const ACCOUNT_B: &str = "acct-runner-b";
const CREDENTIAL_A: &str = "runner-key";
const CREDENTIAL_B: &str = "runner-key-b";
const MODEL_A: &str = "fixture-model";
const MODEL_B: &str = "fixture-model-b";
const MODEL_VERSION: &str = "1";
/// Synthetic vault credential values; never live secrets.
const SECRET_A: &str = "wp05-runner-failover-route-a-marker-91c3";
const SECRET_B: &str = "wp05-runner-failover-route-b-marker-47e8";
const NOW: i64 = 1_000;
const REPORT: &[u8] = include_bytes!("../../../fixtures/wp04/test-report.json");
const TOOL_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/tool-turn.sse");
const CITATION_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/citation-turn.sse");

struct SharedClock(Arc<FixedClock>);

impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

fn fixed_clock() -> (Arc<FixedClock>, Arc<dyn Clock>) {
    let fixed = Arc::new(FixedClock::new(NOW));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(Arc::clone(&fixed)));
    (fixed, clock)
}

fn open_orchestrator(db_path: &Path, clock: &dyn Clock) -> Orchestrator {
    let mut random = DeterministicRandom::new(7);
    Orchestrator::open(db_path, clock, &mut random).expect("open orchestrator")
}

fn project_root(dir: &Path) -> PathBuf {
    let root = dir.join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    fs::write(root.join(REPORT_NAME), REPORT).expect("report file");
    root
}

fn counting_job(root: &Path, reads: Arc<AtomicU32>) -> ToolJob {
    let path = root.join(REPORT_NAME);
    ToolJob::InProcess(Box::new(move |ctx: ToolContext| -> Option<Vec<u8>> {
        ctx.started();
        reads.fetch_add(1, Ordering::SeqCst);
        let bytes = fs::read(&path).ok()?;
        Some(bytes.into_iter().take(MAX_REPORT_BYTES).collect())
    }))
}

fn runner_capabilities() -> ModelCapabilities {
    ModelCapabilities {
        streaming: true,
        tools: true,
        modalities: vec![Modality::Text],
        ..ModelCapabilities::default()
    }
}

fn broker_fixture(dir: &Path, clock: &Arc<FixedClock>) -> Arc<Broker> {
    let clock_dyn: Arc<dyn Clock> = Arc::new(SharedClock(Arc::clone(clock)));
    let audit = Arc::new(
        AuditLog::open(&dir.join("runner-failover-audit.sqlite"), clock_dyn.clone())
            .expect("audit open"),
    );
    let approvals = Arc::new(ApprovalStore::new(Box::new(SharedClock(Arc::clone(clock)))));
    let mut random = DeterministicRandom::new(11);
    let kdf = KdfParams::fixture(&mut random).expect("kdf fixture");
    let mut vault = Vault::create(
        &dir.join("runner-failover-vault.syn"),
        b"fixture-passphrase",
        &mut random,
        clock_dyn.clone(),
        kdf,
        UnlockMode::Manual,
    )
    .expect("vault create");
    vault
        .put_secret(
            PROJECT,
            CREDENTIAL_A,
            "api_key",
            "Fixture route A credential",
            SECRET_A.as_bytes(),
        )
        .expect("put route A secret");
    vault
        .put_secret(
            PROJECT,
            CREDENTIAL_B,
            "api_key",
            "Fixture route B credential",
            SECRET_B.as_bytes(),
        )
        .expect("put route B secret");
    Arc::new(Broker::new(
        vault,
        approvals,
        audit,
        clock_dyn,
        Redactor::empty(),
    ))
}

fn registry_fixture(dir: &Path, clock: &Arc<FixedClock>) -> Arc<CapabilityRegistry> {
    let clock_dyn: Arc<dyn Clock> = Arc::new(SharedClock(Arc::clone(clock)));
    let registry = Arc::new(
        CapabilityRegistry::open(&dir.join("runner-failover-catalog.sqlite"), clock_dyn)
            .expect("registry open"),
    );
    for (account, model) in [(ACCOUNT_A, MODEL_A), (ACCOUNT_B, MODEL_B)] {
        registry
            .apply_refresh(
                ProviderKind::OpenAiCompatible,
                account,
                "fixture-catalog",
                Ok(vec![ModelDescriptor {
                    provider: ProviderKind::OpenAiCompatible,
                    account_id: account.into(),
                    model_id: model.into(),
                    model_version: MODEL_VERSION.into(),
                    capabilities: runner_capabilities(),
                }]),
            )
            .expect("apply refresh");
        registry
            .decide_consent(
                ProviderKind::OpenAiCompatible,
                account,
                model,
                MODEL_VERSION,
                ConsentDecision::Enabled,
            )
            .expect("decide consent");
    }
    registry
}

fn dyn_gate(registry: &Arc<CapabilityRegistry>) -> Arc<dyn ProviderRuntimeGate> {
    registry.clone()
}

fn grant(id: &str, credential_ref: &str, port: u16) -> Grant {
    Grant {
        id: id.to_string(),
        credential_ref: credential_ref.to_string(),
        project_id: PROJECT.to_string(),
        agent: "synapbench-runner".to_string(),
        tool: "provider".to_string(),
        operation: "generate".to_string(),
        target: TargetRule {
            allowed_hosts: vec!["127.0.0.1".to_string()],
            allowed_ports: vec![port],
            allowed_path_prefix: Some("/".to_string()),
            allowed_resolved_ips: vec!["127.0.0.1".to_string()],
        },
        task_id: Some(TASK.to_string()),
        workflow: None,
        expires_at: None,
        one_time: false,
        approval_id: None,
        created_at: NOW,
        revoked: false,
        consumed: false,
    }
}

fn broker_auth(broker: &Arc<Broker>, gate: Arc<dyn ProviderRuntimeGate>) -> RunnerProviderAuth {
    RunnerProviderAuth::Broker {
        broker: Arc::clone(broker),
        gate,
        account_id: ACCOUNT_A.to_string(),
        credential_ref: CREDENTIAL_A.to_string(),
    }
}

fn candidate(account: &str, model: &str, fallback_billed: bool) -> RouteCandidate {
    RouteCandidate {
        provider: ProviderKind::OpenAiCompatible,
        account_id: account.to_string(),
        model: model.to_string(),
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
        fallback_billed,
    }
}

fn quota_error_response() -> FixtureResponse {
    FixtureResponse::json(
        429,
        &json!({"error": {"code": "insufficient_quota", "message": "quota exhausted"}}),
    )
}

fn route_entry<'a>(base_url: &'a str) -> RunnerFailoverRoute<'a> {
    RunnerFailoverRoute {
        provider: ProviderKind::OpenAiCompatible,
        account_id: ACCOUNT_B,
        model: MODEL_B,
        model_version: MODEL_VERSION,
        base_url,
        credential_ref: CREDENTIAL_B,
    }
}

fn failover_config<'a>(
    candidates: &'a [RouteCandidate],
    requirements: &'a RouteRequirements,
    routes: &'a [RunnerFailoverRoute<'a>],
    policy: &'a BackoffPolicy,
) -> RunnerFailover<'a> {
    RunnerFailover {
        source_provider: ProviderKind::OpenAiCompatible,
        source_session: "session-a",
        target_session: "session-b",
        actor: "owner",
        decision_note: "quota failover",
        candidates,
        requirements,
        routes,
        breaker_failure_threshold: 3,
        breaker_open_duration_s: 600,
        wait_policy: policy,
        wait_attempt: 0,
        wait_limit_seconds: 3_600,
        wait_resume_policy: ResumePolicy::Auto,
        rotation_tokens_before: 400,
        rotation_tokens_after: 200,
        target_context_tokens: 100_000,
    }
}

fn request<'a>(
    root: &'a Path,
    base_url: &'a str,
    provider_auth: RunnerProviderAuth,
    failover: Option<RunnerFailover<'a>>,
) -> RunnerRequest<'a> {
    RunnerRequest {
        project_id: PROJECT,
        task_id: TASK,
        goal: GOAL,
        project_root: root,
        report: REPORT_NAME,
        owner: "runner-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
        route: RunnerRoute {
            base_url,
            model_id: MODEL_A,
            model_version: MODEL_VERSION,
            max_output_tokens: Some(256),
        },
        provider_auth,
        failover,
    }
}

fn events(orch: &Orchestrator) -> Vec<synapbench_core::event::EventEnvelope> {
    match orch
        .database()
        .replay(PROJECT, TASK, None)
        .expect("replay events")
    {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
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

#[test]
fn quota_error_switches_to_route_b_without_repeating_the_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        &base_url_a,
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");

    assert_eq!(outcome.contract_version, RUNNER_CONTRACT_VERSION);
    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.status.as_deref(), Some("completed"));
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.provider_turns, 3);
    assert_eq!(outcome.checkpoints, 3);
    assert!(outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(outcome.wait_reason, None);
    assert_eq!(outcome.lease_epoch, Some(2));
    assert_eq!(reads.load(Ordering::SeqCst), 1, "report read must run once");

    // Route A answered the tool turn and the failing continuation; route B
    // received exactly one continuation request with its own vault secret.
    assert_eq!(server_a.request_count(), 2);
    assert_eq!(server_b.request_count(), 1);
    let request_b = &server_b.requests()[0];
    let authorization = request_b
        .header("authorization")
        .expect("route B authorization header");
    assert!(
        authorization.contains(SECRET_B),
        "route B carries its secret"
    );
    assert!(!authorization.contains(SECRET_A));
    let body_b = request_b.body_json().expect("route B request body");
    assert_eq!(body_b["model"], MODEL_B);
    let rendered = body_b.to_string();
    assert!(rendered.contains("rejects_empty_name"));
    assert!(rendered.contains("Read the current project's report"));

    // Durable state: one confirmed read journal row, no second-attempt row,
    // one failover handover, two attempts and the expected events.
    let confirmed_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let entry = orch
        .database()
        .get_journal(&confirmed_key)
        .expect("journal");
    assert_eq!(entry.state, JournalState::Confirmed);
    let second_key = format!("{PROJECT}:{TASK}:attempt2:read_test_report");
    assert!(matches!(
        orch.database().get_journal(&second_key),
        Err(StorageError::JournalNotFound { .. })
    ));
    let handovers = orch.list_handovers(PROJECT, TASK).expect("handovers");
    assert_eq!(handovers.len(), 1);
    let handover = &handovers[0];
    assert_eq!(
        handover.kind,
        synapbench_orchestrator::HandoverKind::Failover
    );
    assert_eq!(handover.source_model, MODEL_A);
    assert_eq!(handover.target_provider, "openai_compatible");
    assert_eq!(handover.target_model, MODEL_B);
    assert_eq!(handover.checkpoint_version, 2);
    let attempts = orch
        .database()
        .list_attempts(PROJECT, TASK)
        .expect("attempts");
    assert_eq!(attempts.len(), 2);
    assert!(attempts[0].ended_at.is_some());
    assert_eq!(attempts[1].mode, synapbench_storage::AttemptMode::Handover);
    assert_eq!(attempts[1].handover_seq, Some(1));
    let kinds: Vec<EventType> = events(&orch).iter().map(|event| event.event_type).collect();
    for expected in [
        EventType::FailoverDecisionRecorded,
        EventType::ContextRotated,
        EventType::TaskHandoverRecorded,
    ] {
        assert!(kinds.contains(&expected), "missing event {expected:?}");
    }
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert_eq!(decisions.len(), 1);
    assert_eq!(
        decisions[0].failure_class,
        synapbench_core::quota::FailureClass::Quota
    );
    assert_eq!(decisions[0].selected_model.as_deref(), Some(MODEL_B));
    assert!(!decisions[0].paid_fallback_billed);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.attempt, 2);
    assert_eq!(outcome.task_version, Some(task.version));
    let rendered_outcome = serde_json::to_string(&outcome).expect("outcome json");
    let rendered_events = serde_json::to_string(&events(&orch)).expect("events json");
    for secret in [SECRET_A, SECRET_B] {
        assert!(!rendered_outcome.contains(secret));
        assert!(!rendered_events.contains(secret));
    }

    // No vault secret reaches the database bytes.
    assert_absent(&db_path, SECRET_A);
    assert_absent(&db_path, SECRET_B);
}

#[test]
fn paid_fallback_denial_waits_without_spend() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-wait.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, true)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        &base_url_a,
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");

    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.status.as_deref(), Some("waiting_for_quota"));
    assert_eq!(outcome.reason.as_deref(), Some("quota_exhausted"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(outcome.provider_turns, 2);
    assert!(outcome.tool_dispatched);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert_eq!(server_a.request_count(), 2);
    assert_eq!(
        server_b.request_count(),
        0,
        "no spend on the denied fallback"
    );

    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::WaitingForQuota);
    assert_eq!(task.wait_reason.as_deref(), Some("quota"));
    assert_eq!(task.resume_policy, ResumePolicy::Auto);
    let due = task.next_eligible_at.expect("due time");
    assert!(due > NOW && due <= NOW + 3_600, "due {due}");
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert_eq!(decisions.len(), 1);
    assert!(decisions[0].selected_provider.is_none());
    assert!(decisions[0].exclusions.iter().any(|exclusion| {
        exclusion.reason == "paid_fallback_not_authorized" && exclusion.model == MODEL_B
    }));
    assert_absent(&db_path, SECRET_A);
    assert_absent(&db_path, SECRET_B);
}

#[test]
fn policy_denied_route_waits_without_spend() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-policy.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements {
        policy: ProjectPolicy::ApprovedProviders,
        allowed_providers: Vec::new(),
        ..RouteRequirements::default()
    };
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        &base_url_a,
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");

    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.status.as_deref(), Some("waiting_for_quota"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(server_b.request_count(), 0);
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert!(
        decisions[0]
            .exclusions
            .iter()
            .any(|exclusion| { exclusion.reason == "provider_not_allowed" })
    );
}

fn seed_queued_handover_attempt(orch: &mut Orchestrator, clock: &dyn Clock, redactor: &Redactor) {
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
    let mut step2 = CheckpointDraft::minimal(2, GOAL, "answer from the verified report citation");
    step2.progress = vec!["report_read".into(), "citation_verified".into()];
    step2.verification = vec!["citation_verified".into()];
    step2.external_effects = vec!["read_test_report".into()];
    let checkpoint = orch
        .checkpoint(PROJECT, TASK, &step2, clock, redactor)
        .expect("step 2 checkpoint");
    let idem = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let payload = json!({"project": PROJECT, "report": REPORT_NAME});
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: TASK,
                idem_key: &idem,
                effect_id: &idem,
                payload: &payload,
            },
            clock,
            redactor,
        )
        .expect("prepare effect");
    assert!(
        orch.database_mut()
            .try_mark_dispatched(&idem, clock, redactor)
            .expect("dispatch")
            .is_some()
    );
    orch.database_mut()
        .confirm_effect(
            &idem,
            &json!({"report": {"test": "rejects_empty_name", "file": "src/validation.rs", "line": 27}}),
            clock,
            redactor,
        )
        .expect("confirm effect");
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
        checkpoint_version: checkpoint.version,
        context_version: 0,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: "quota failover",
        build: Some(build),
    };
    let breaker_key = route_breaker_key(ProviderKind::OpenAiCompatible, ACCOUNT_A, MODEL_A);
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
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
    assert_eq!(outcome.task.status, TaskStatus::Queued);
    assert_eq!(outcome.task.attempt, 2);
}

#[test]
fn queued_handover_attempt_resumes_on_route_b_in_a_fresh_invocation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-resume.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("resume on route B");

    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(outcome.checkpoints, 1);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(reads.load(Ordering::SeqCst), 0, "no second report read");
    assert_eq!(server_b.request_count(), 1);
    let resumed_request = &server_b.requests()[0];
    assert!(
        resumed_request
            .header("authorization")
            .expect("route B authorization")
            .contains(SECRET_B)
    );
    assert_eq!(
        resumed_request.body_json().expect("route B body")["model"],
        MODEL_B
    );
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.attempt, 2);
    let second_key = format!("{PROJECT}:{TASK}:attempt2:read_test_report");
    assert!(matches!(
        orch.database().get_journal(&second_key),
        Err(StorageError::JournalNotFound { .. })
    ));
}

#[test]
fn handover_attempt_without_failover_config_fails_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-missing.sqlite");
    let root = project_root(dir.path());
    let (_fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let before = orch.database().get_task(PROJECT, TASK).expect("task");
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        RunnerProviderAuth::LoopbackFixture,
        None,
    );
    let reads = Arc::new(AtomicU32::new(0));
    let error = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect_err("missing failover config must fail closed");
    assert_eq!(error.label(), "resume_route_missing");
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    let after = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(after.version, before.version);
    assert_eq!(after.status, TaskStatus::Queued);
}

#[test]
fn invalid_failover_inputs_fail_with_failover_config_before_writes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-validation.sqlite");
    let root = project_root(dir.path());
    let (_fixed, clock) = fixed_clock();
    let orch = open_orchestrator(&db_path, clock.as_ref());
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let policy = BackoffPolicy::default();
    let good_routes = [route_entry("http://127.0.0.1:8080")];
    let good = failover_config(&candidates, &requirements, &good_routes, &policy);
    let ok = request(
        &root,
        "http://127.0.0.1:8080",
        RunnerProviderAuth::LoopbackFixture,
        Some(good.clone()),
    );
    validate_request(&ok).expect("valid failover config");

    let mut bad_routes = good_routes.clone();
    bad_routes[0].base_url = "https://example.test";
    let mut bad_session = good.clone();
    bad_session.source_session = "bad session";
    let mut bad_rotation = good.clone();
    bad_rotation.rotation_tokens_after = 500;
    let mut bad_context = good.clone();
    bad_context.target_context_tokens = 0;
    let mut bad_account = good.clone();
    let bad_account_routes = [RunnerFailoverRoute {
        account_id: "bad account",
        ..route_entry("http://127.0.0.1:8080")
    }];
    bad_account.routes = &bad_account_routes;
    let bad_candidates: [RouteCandidate; 0] = [];
    let mut bad_empty_candidates = good.clone();
    bad_empty_candidates.candidates = &bad_candidates;
    let mut bad_wait_attempt = good.clone();
    bad_wait_attempt.wait_attempt = 1_000_001;
    let mut bad_rotation_bounds = good.clone();
    bad_rotation_bounds.rotation_tokens_before = 1_000_000_000_001;
    bad_rotation_bounds.rotation_tokens_after = 1_000_000_000_001;
    let duplicate_routes = [
        route_entry("http://127.0.0.1:8080"),
        route_entry("http://127.0.0.1:8081"),
    ];
    let wrong_version_routes = [RunnerFailoverRoute {
        model_version: "2",
        ..route_entry("http://127.0.0.1:8080")
    }];
    let wrong_provider_routes = [RunnerFailoverRoute {
        provider: ProviderKind::OpenAi,
        ..route_entry("http://127.0.0.1:8080")
    }];
    let mut bad_duplicates = good.clone();
    bad_duplicates.routes = &duplicate_routes;
    let mut bad_uncovered = good.clone();
    bad_uncovered.routes = &wrong_version_routes;
    let mut bad_provider = good.clone();
    bad_provider.routes = &wrong_provider_routes;
    let mut bad_source_provider = good.clone();
    bad_source_provider.source_provider = ProviderKind::Anthropic;
    let mut bad_context_floor = good.clone();
    bad_context_floor.target_context_tokens = (9 + GOAL.len() as u64).saturating_sub(1);
    let bad_model_candidates = [candidate(ACCOUNT_B, "vendor/model-x", false)];
    let bad_model_routes = [RunnerFailoverRoute {
        model: "vendor/model-x",
        ..route_entry("http://127.0.0.1:8080")
    }];
    let mut bad_model_token = good.clone();
    bad_model_token.candidates = &bad_model_candidates;
    bad_model_token.routes = &bad_model_routes;
    let cases: Vec<(RunnerFailover<'_>, &str)> = vec![
        (
            failover_config(&candidates, &requirements, &bad_routes, &policy),
            "base_url",
        ),
        (bad_session, "source_session"),
        (bad_rotation, "rotation"),
        (bad_context, "context"),
        (bad_account, "account"),
        (bad_empty_candidates, "candidates"),
        (bad_wait_attempt, "wait_attempt"),
        (bad_rotation_bounds, "rotation_bounds"),
        (bad_duplicates, "duplicate_routes"),
        (bad_uncovered, "uncovered_candidate"),
        (bad_provider, "route_provider"),
        (bad_source_provider, "source_provider"),
        (bad_context_floor, "context_floor"),
        (bad_model_token, "model_token"),
    ];
    for (failover, marker) in cases {
        let req = request(
            &root,
            "http://127.0.0.1:8080",
            RunnerProviderAuth::LoopbackFixture,
            Some(failover),
        );
        let error = validate_request(&req).expect_err(marker);
        assert_eq!(error.label(), "failover_config", "case {marker}");
    }
    assert!(matches!(
        orch.database().get_task(PROJECT, TASK),
        Err(StorageError::TaskNotFound { .. })
    ));
}

#[test]
fn exhausted_wait_plan_finishes_failed_and_records_only_the_decision() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-exhausted.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, true)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let mut failover = failover_config(&candidates, &requirements, &routes, &policy);
    failover.wait_attempt = policy.max_attempts;
    let req = request(
        &root,
        &base_url_a,
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("quota_wait_exhausted"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(outcome.provider_turns, 2);
    assert!(outcome.tool_dispatched);
    assert_eq!(server_b.request_count(), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Failed);
    assert_eq!(task.wait_reason, None);
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert_eq!(decisions.len(), 1);
    assert!(decisions[0].selected_provider.is_none());
}

#[test]
fn handover_attempt_after_step3_checkpoint_finalizes_after_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-finalize.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let claim = orch
        .claim_next(PROJECT, "seeder2", 60, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claimed handover attempt");
    assert_eq!(claim.attempt.attempt_number, 2);
    let mut step3 = CheckpointDraft::minimal(3, GOAL, "complete");
    step3.progress = vec!["report_read".into(), "citation_verified".into()];
    step3.verification = vec!["citation_verified".into()];
    step3.external_effects = vec!["read_test_report".into()];
    let completion = orch
        .checkpoint(PROJECT, TASK, &step3, clock.as_ref(), &redactor)
        .expect("step 3 checkpoint");
    assert!(completion.version > 2);
    // The worker died after the step-3 checkpoint and before finish; its lease
    // expires and the next invocation must finalize from the checkpoint.
    fixed.advance(120);
    let server_b = FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("finalize handover attempt");

    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.provider_turns, 0);
    assert_eq!(outcome.checkpoints, 0);
    assert_eq!(outcome.checkpoint_version, Some(completion.version));
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    assert_eq!(server_b.request_count(), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.attempt, 2);
}

#[test]
fn quota_failure_on_handover_target_does_not_switch_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-target-quota.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let server_b = FixtureServer::start(vec![quota_error_response()]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run handover attempt");

    // The one-switch guard keeps the pre-existing waiting behavior on the
    // handover target: no second failover decision, no new handover.
    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.status.as_deref(), Some("waiting"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(outcome.reason.as_deref(), Some("quota_exhausted"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(server_b.request_count(), 1);
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert_eq!(decisions.len(), 1);
    assert_eq!(
        orch.list_handovers(PROJECT, TASK).expect("handovers").len(),
        1
    );
}

#[test]
fn continuation_quota_failure_without_failover_keeps_waiting() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-none.sqlite");
    let root = project_root(dir.path());
    let (_fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let base_url = server_a.base_url();
    let req = request(&root, &base_url, RunnerProviderAuth::LoopbackFixture, None);
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");

    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.status.as_deref(), Some("waiting"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(outcome.reason.as_deref(), Some("quota_exhausted"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(server_a.request_count(), 2);
    assert_eq!(
        orch.list_failover_decisions(PROJECT, TASK)
            .expect("decisions")
            .len(),
        0
    );
}

#[test]
fn handover_attempt_with_other_configured_route_fails_resume_route_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-route-missing.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let before = orch.database().get_task(PROJECT, TASK).expect("task");
    let server_c = FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_c.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_c = server_c.base_url();
    let candidates = [candidate(ACCOUNT_B, "fixture-model-c", false)];
    let requirements = RouteRequirements::default();
    let routes = [RunnerFailoverRoute {
        model: "fixture-model-c",
        ..route_entry(&base_url_c)
    }];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    validate_request(&req).expect("config itself is valid");
    let reads = Arc::new(AtomicU32::new(0));
    let error = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect_err("handover target route is missing");
    assert_eq!(error.label(), "resume_route_missing");
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    let after = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(after.version, before.version);
    assert_eq!(after.status, TaskStatus::Queued);
}

#[test]
fn redacted_failover_note_fails_closed_before_any_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-redaction.sqlite");
    let root = project_root(dir.path());
    let (_fixed, clock) = fixed_clock();
    let canary = "fixture-runner-failover-canary-5b71";
    let redactor = Redactor::new([canary]).expect("redactor");
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let mut failover = failover_config(&candidates, &requirements, &routes, &policy);
    failover.decision_note = "quota failover fixture-runner-failover-canary-5b71";
    let req = request(
        &root,
        &base_url_a,
        RunnerProviderAuth::LoopbackFixture,
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));
    let error = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect_err("redacted failover note fails closed");
    assert_eq!(error.label(), "failover_config");
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    assert_eq!(server_a.request_count(), 0);
    assert_eq!(server_b.request_count(), 0);
    assert!(matches!(
        orch.database().get_task(PROJECT, TASK),
        Err(StorageError::TaskNotFound { .. })
    ));
}

#[test]
fn undersized_handover_capacity_fails_the_attempt_with_the_fixed_label() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-capacity.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let mut failover = failover_config(&candidates, &requirements, &routes, &policy);
    // Passes the declared objective-entry lower bound but is below the actual
    // canonical-snapshot protected floor with the builder's entries.
    failover.target_context_tokens = 9 + GOAL.len() as u64;
    let req = request(
        &root,
        &base_url_a,
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(
        outcome.reason.as_deref(),
        Some("handover_context_too_small")
    );
    assert_eq!(outcome.status.as_deref(), Some("failed"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert!(outcome.tool_dispatched);
    assert_eq!(server_b.request_count(), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Failed);
    assert_eq!(
        orch.list_handovers(PROJECT, TASK).expect("handovers").len(),
        0
    );
    assert_eq!(
        orch.list_failover_decisions(PROJECT, TASK)
            .expect("decisions")
            .len(),
        0
    );
}

#[test]
fn session_rotation_handover_attempt_fails_resume_route_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-kind.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let connection = rusqlite::Connection::open(&db_path).expect("open sqlite");
    connection
        .execute(
            "UPDATE task_handovers SET kind = 'session_rotation' WHERE project_id = ?1 AND task_id = ?2",
            params![PROJECT, TASK],
        )
        .expect("retype handover");
    let before = orch.database().get_task(PROJECT, TASK).expect("task");
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));
    let error = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect_err("non-failover handover attempt fails closed");
    assert_eq!(error.label(), "resume_route_missing");
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    let after = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(after.version, before.version);
    assert_eq!(after.status, TaskStatus::Queued);
}

#[test]
fn service_loop_forwards_failover_and_completes_through_route_b() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-service.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let request = ServeRequest {
        project_id: PROJECT,
        project_root: &root,
        report: REPORT_NAME,
        owner: "service-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
        route: RunnerRoute {
            base_url: &base_url_a,
            model_id: MODEL_A,
            model_version: MODEL_VERSION,
            max_output_tokens: Some(256),
        },
        provider_auth: broker_auth(&broker, dyn_gate(&registry)),
        failover: Some(failover),
        seed: Some(ServeSeed {
            task_id: TASK,
            goal: GOAL,
        }),
        poll_interval_millis: 0,
        max_ticks: Some(1),
        stop_file: None,
        waiting_revalidation: Some(TaskRevalidation::all_clear()),
    };
    let reads = Arc::new(AtomicU32::new(0));
    let summary = serve_loop(
        &mut orch,
        &request,
        &mut || counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
        &mut |_tick| {},
    )
    .expect("service loop");
    assert_eq!(summary.contract_version, RUNNER_CONTRACT_VERSION);
    assert_eq!(summary.completed, 1);
    assert_eq!(summary.failed, 0);
    assert_eq!(summary.stop_reason, "tick_limit");
    assert_eq!(server_b.request_count(), 1);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.attempt, 2);
}
