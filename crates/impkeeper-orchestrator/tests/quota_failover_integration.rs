use std::cell::Cell;
mod support;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use impkeeper_core::DB_SCHEMA_VERSION;
use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::event::{EventEnvelope, EventType};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::quota::{FailureClass, LimitScope, QuotaLabel, QuotaWindow};
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_orchestrator::{
    AuthorityStores, CheckpointDraft, ContextEntryDraft, ContextSnapshotDraft,
    FailoverHandoverFields, FailoverResolution, Orchestrator, OrchestratorError,
    ProviderFailureDraft, ProviderFailureInput, ProviderRequestDraft, QuotaResumeDraft,
    TaskAuthorityRefs, route_breaker_key,
};
use impkeeper_providers::backoff::BackoffPolicy;
use impkeeper_providers::contract::{Effort, ErrorKind, ProviderKind, RouteClass};
use impkeeper_providers::quota_failover::{QuotaState, RouteCandidate, RouteRequirements};
use impkeeper_security::approvals::{ApprovalScope, ApprovalStore};
use impkeeper_security::audit::AuditLog;
use impkeeper_security::broker::{Broker, Grant, TargetRule};
use impkeeper_security::policy::RiskTier;
use impkeeper_security::vault::{KdfParams, UnlockMode, Vault};
use impkeeper_storage::{
    ClaimedTask, Database, EffectReceiver, FailoverActionDraft, FailoverApplyDraft,
    FailoverDecisionDraft, FailoverHandoverDraft, HandoverOutcome, JournalState, LeaseProof,
    MIGRATIONS, NewEffect, QuotaLineDraft, QuotaSnapshotDraft, ReadBack, ReceiverError,
    ReplayOutcome, StorageError,
};
use rusqlite::Connection;
use serde_json::{Value, json};

const PROJECT: &str = "project";
const OTHER: &str = "other-project";
const NOW: i64 = 1_767_225_600;
const CANARY: &str = "fixture-failover-canary-wp06";

struct SharedClock(Arc<FixedClock>);
impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

struct AppliedReceiver {
    dispatch: Cell<usize>,
    read_back: Cell<usize>,
}

impl AppliedReceiver {
    fn new() -> Self {
        Self {
            dispatch: Cell::new(0),
            read_back: Cell::new(0),
        }
    }
}

impl EffectReceiver for AppliedReceiver {
    fn dispatch(
        &mut self,
        _idem_key: &str,
        _effect_id: &str,
        _payload_json: &str,
    ) -> Result<Value, ReceiverError> {
        self.dispatch.set(self.dispatch.get() + 1);
        Ok(json!({"ok": true}))
    }

    fn read_back(&self, _idem_key: &str) -> ReadBack {
        self.read_back.set(self.read_back.get() + 1);
        ReadBack::Applied {
            receipt: json!({"ok": true}),
        }
    }
}

struct FailingRedactor;

impl PayloadRedactor for FailingRedactor {
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Err(RedactionError::Failed)
    }
}

fn open_orch(path: &Path, clock: &FixedClock) -> Orchestrator {
    let mut orch = Orchestrator::open(path, clock, &mut DeterministicRandom::new(7))
        .expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn create_and_claim(orch: &mut Orchestrator, clock: &FixedClock, task: &str) -> ClaimedTask {
    let redactor = Redactor::empty();
    orch.database_mut()
        .create_task(PROJECT, task, clock, &redactor)
        .expect("create task");
    orch.claim_next(PROJECT, "worker", 600, clock, &redactor)
        .expect("claim")
        .expect("claimed task")
}

fn save_checkpoint(orch: &mut Orchestrator, clock: &FixedClock, task: &str) -> u32 {
    orch.checkpoint(
        PROJECT,
        task,
        &CheckpointDraft::minimal(1, "fixture goal", "next step"),
        clock,
        &Redactor::empty(),
    )
    .expect("checkpoint")
    .version
}

fn task_version(orch: &Orchestrator, task: &str) -> u32 {
    orch.database()
        .get_task(PROJECT, task)
        .expect("task")
        .version
}

fn record_snapshot(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    scope: LimitScope,
    scope_ref: &str,
    limit: u64,
    used: u64,
    reset_at: Option<i64>,
) {
    orch.record_quota_snapshot(
        QuotaSnapshotDraft {
            project_id: PROJECT,
            scope,
            scope_ref,
            window: QuotaWindow::Request,
            label: QuotaLabel::Reported,
            limit_value: Some(limit),
            used_value: Some(used),
            reset_at,
            window_label: None,
        },
        clock,
    )
    .expect("snapshot");
}

fn candidate(provider: ProviderKind, account: &str, model: &str) -> RouteCandidate {
    RouteCandidate {
        provider,
        account_id: account.to_string(),
        model: model.to_string(),
        model_version: "v1".into(),
        effort: Some(Effort::Medium),
        route_class: RouteClass::Official,
        experimental_opted_in: false,
        external: !provider.is_local(),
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

fn events(orch: &Orchestrator, task: &str) -> Vec<EventEnvelope> {
    match orch
        .database()
        .replay(PROJECT, task, None)
        .expect("replay events")
    {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

fn error_label<T>(result: Result<T, OrchestratorError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected refusal"),
        Err(error) => error.label(),
    }
}

fn storage_label<T>(result: Result<T, StorageError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected storage refusal"),
        Err(StorageError::InvalidInput(reason)) => {
            if reason == "quota_failover_schema" {
                "quota_failover_schema"
            } else {
                "invalid_input"
            }
        }
        Err(StorageError::Quota(reason))
        | Err(StorageError::Handover(reason))
        | Err(StorageError::Emergency(reason)) => reason,
        Err(_) => "other",
    }
}

fn build_stores(dir: &Path, clock: &Arc<FixedClock>) -> (Arc<ApprovalStore>, Broker) {
    let clock_dyn: Arc<dyn Clock> = Arc::new(SharedClock(clock.clone()));
    let audit = Arc::new(AuditLog::open(&dir.join("audit.sqlite"), clock_dyn.clone()).unwrap());
    let approvals = Arc::new(ApprovalStore::new(Box::new(SharedClock(clock.clone()))));
    let mut random = DeterministicRandom::new(11);
    let kdf = KdfParams::fixture(&mut random).unwrap();
    let mut vault = Vault::create(
        &dir.join("vault.syn"),
        b"fixture-passphrase",
        &mut random,
        clock_dyn.clone(),
        kdf,
        UnlockMode::Manual,
    )
    .unwrap();
    vault
        .put_secret(
            PROJECT,
            "cred-active",
            "api_key",
            "Fixture credential",
            b"fixture-secret",
        )
        .unwrap();
    let broker = Broker::new(
        vault,
        approvals.clone(),
        audit,
        clock_dyn,
        Redactor::empty(),
    );
    (approvals, broker)
}

fn grant(id: &str, task_id: Option<&str>, created_at: i64) -> Grant {
    Grant {
        id: id.to_string(),
        credential_ref: "cred-active".to_string(),
        project_id: PROJECT.to_string(),
        agent: "fixture-agent".to_string(),
        tool: "fixture".to_string(),
        operation: "fixture_op".to_string(),
        target: TargetRule {
            allowed_hosts: vec!["api.fixture.test".to_string()],
            allowed_ports: vec![443],
            allowed_path_prefix: Some("/v1".to_string()),
            allowed_resolved_ips: vec!["203.0.113.10".to_string()],
        },
        task_id: task_id.map(str::to_string),
        workflow: None,
        expires_at: None,
        one_time: false,
        approval_id: None,
        created_at,
        revoked: false,
        consumed: false,
    }
}

fn task_scope(task_id: &str) -> ApprovalScope {
    ApprovalScope {
        project_id: PROJECT.to_string(),
        task_id: task_id.to_string(),
        tool: "fixture".to_string(),
        operation: "fixture_op".to_string(),
        target: "fixture-target".to_string(),
        parameters: json!({}),
        credential_scope: vec![],
        risk: RiskTier::R2Modify,
    }
}

fn line<'a>(scope_ref: &'a str, amount: u64) -> QuotaLineDraft<'a> {
    QuotaLineDraft {
        scope: LimitScope::Provider,
        scope_ref,
        window: QuotaWindow::Request,
        amount,
    }
}

fn db_contains(path: &Path, needle: &str) -> bool {
    let bytes = needle.as_bytes();
    for suffix in ["", "-wal", "-shm"] {
        let candidate = PathBuf::from(format!("{}{}", path.display(), suffix));
        if let Ok(data) = std::fs::read(&candidate)
            && data.windows(bytes.len()).any(|window| window == bytes)
        {
            return true;
        }
    }
    false
}

fn decision_draft<'a>(
    project_id: &'a str,
    task_id: &'a str,
    provider: Option<&'a str>,
    model: Option<&'a str>,
    note: &'a str,
) -> FailoverDecisionDraft<'a> {
    FailoverDecisionDraft {
        project_id,
        task_id,
        failure_class: FailureClass::Quota,
        route_mode: impkeeper_orchestrator::RouteMode::Automatic,
        policy: impkeeper_orchestrator::ProjectPolicy::Standard,
        selected_provider: provider,
        selected_model: model,
        selected_effort: None,
        threshold_stage: impkeeper_orchestrator::ThresholdStage::Normal,
        paid_fallback_authorized: false,
        paid_fallback_billed: false,
        exclusions: &[],
        note,
    }
}

fn resume_draft<'a>(
    version: u32,
    refs: &'a TaskAuthorityRefs,
    stores: Option<&'a AuthorityStores<'a>>,
    candidates: &'a [RouteCandidate],
    requirements: &'a RouteRequirements,
) -> QuotaResumeDraft<'a> {
    QuotaResumeDraft {
        project_id: PROJECT,
        task_id: "task-1",
        expected_task_version: version,
        authority: stores,
        authority_refs: refs,
        candidates,
        requirements,
    }
}

#[test]
fn admission_gate_reserves_settles_and_never_overspends() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gate.sqlite");
    let clock = FixedClock::new(NOW);
    let clock_arc = Arc::new(FixedClock::new(NOW));
    let (approvals, broker) = build_stores(dir.path(), &clock_arc);
    let authority = AuthorityStores {
        approvals: approvals.as_ref(),
        broker: &broker,
    };
    let refs = TaskAuthorityRefs::default();
    let mut orch = open_orch(&path, &clock);
    let claimed = create_and_claim(&mut orch, &clock, "task-gate");
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "openai",
        100,
        10,
        None,
    );
    let candidates = [candidate(ProviderKind::OpenAi, "acct-a", "gpt")];
    let requirements = RouteRequirements::default();
    let lines = [line("openai", 20)];
    let events_before = events(&orch, "task-gate").len();
    let version_before = orch
        .database()
        .get_task(PROJECT, "task-gate")
        .unwrap()
        .version;

    let admission = orch
        .admit_provider_request(
            ProviderRequestDraft {
                project_id: PROJECT,
                task_id: "task-gate",
                expected_task_version: claimed.task.version,
                proof: LeaseProof {
                    owner: &claimed.lease.owner,
                    lease_epoch: claimed.lease.lease_epoch,
                },
                reservation_id: "res-1",
                lines: &lines,
                candidates: &candidates,
                requirements: &requirements,
            },
            Some(&authority),
            &refs,
            &clock,
        )
        .expect("admit");
    assert_eq!(admission.route.provider, ProviderKind::OpenAi);
    assert_eq!(
        admission.threshold_stage,
        impkeeper_orchestrator::ThresholdStage::Normal
    );
    assert_eq!(admission.reservation.len(), 1);
    assert_eq!(
        admission.reservation[0].state,
        impkeeper_orchestrator::ReservationState::Reserved
    );
    assert_eq!(admission.reservation[0].amount, 20);
    assert_eq!(events(&orch, "task-gate").len(), events_before);
    assert_eq!(
        orch.database()
            .get_task(PROJECT, "task-gate")
            .unwrap()
            .version,
        version_before
    );

    let settled = orch
        .complete_provider_request(PROJECT, "res-1", &[12], &clock)
        .expect("settle");
    assert_eq!(
        settled[0].state,
        impkeeper_orchestrator::ReservationState::Settled
    );
    assert_eq!(settled[0].actual_amount, Some(12));
    assert_eq!(
        storage_label(
            orch.database_mut()
                .settle_quota(PROJECT, "res-1", &[12], &clock)
        ),
        "quota_reservation_state"
    );

    // bracket = max(reported used 10, ledger committed 12) = 12; 12 + 89 > 100.
    let over = [line("openai", 89)];
    let refused = error_label(orch.admit_provider_request(
        ProviderRequestDraft {
            project_id: PROJECT,
            task_id: "task-gate",
            expected_task_version: claimed.task.version,
            proof: LeaseProof {
                owner: &claimed.lease.owner,
                lease_epoch: claimed.lease.lease_epoch,
            },
            reservation_id: "res-2",
            lines: &over,
            candidates: &candidates,
            requirements: &requirements,
        },
        Some(&authority),
        &refs,
        &clock,
    ));
    assert_eq!(refused, "quota_exceeded");
    assert_eq!(
        error_label(orch.quota_reservation_lines(PROJECT, "res-2")),
        "quota_reservation_missing"
    );

    let held = [line("openai", 50)];
    orch.admit_provider_request(
        ProviderRequestDraft {
            project_id: PROJECT,
            task_id: "task-gate",
            expected_task_version: claimed.task.version,
            proof: LeaseProof {
                owner: &claimed.lease.owner,
                lease_epoch: claimed.lease.lease_epoch,
            },
            reservation_id: "res-3",
            lines: &held,
            candidates: &candidates,
            requirements: &requirements,
        },
        Some(&authority),
        &refs,
        &clock,
    )
    .expect("reserve 50");
    let released = orch
        .release_quota(PROJECT, "res-3", &clock)
        .expect("release");
    assert_eq!(
        released[0].state,
        impkeeper_orchestrator::ReservationState::Released
    );
    assert_eq!(released[0].actual_amount, Some(0));
    // Released lines debit nothing: bracket 12 + 88 = 100 fits exactly.
    let fit = [line("openai", 88)];
    let admission = orch
        .admit_provider_request(
            ProviderRequestDraft {
                project_id: PROJECT,
                task_id: "task-gate",
                expected_task_version: claimed.task.version,
                proof: LeaseProof {
                    owner: &claimed.lease.owner,
                    lease_epoch: claimed.lease.lease_epoch,
                },
                reservation_id: "res-4",
                lines: &fit,
                candidates: &candidates,
                requirements: &requirements,
            },
            Some(&authority),
            &refs,
            &clock,
        )
        .expect("released reservation does not debit");
    assert_eq!(admission.reservation[0].amount, 88);
}

#[test]
fn admission_gate_two_connection_race_allows_exactly_one_reservation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("race.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&path, &clock);
    let claimed = create_and_claim(&mut orch, &clock, "task-race");
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "openai",
        100,
        0,
        None,
    );
    let owner = claimed.lease.owner.clone();
    let epoch = claimed.lease.lease_epoch;
    let version = claimed.task.version;
    drop(orch);

    let barrier = Arc::new(std::sync::Barrier::new(2));
    let spawn = |reservation: &'static str, barrier: Arc<std::sync::Barrier>, path: PathBuf| {
        let owner = owner.clone();
        std::thread::spawn(move || {
            let clock = FixedClock::new(NOW);
            let mut orch = Orchestrator::open(&path, &clock, &mut DeterministicRandom::new(1))
                .expect("open race connection");
            let lines = [line("openai", 60)];
            let candidates = [candidate(ProviderKind::OpenAi, "acct-a", "gpt")];
            let requirements = RouteRequirements::default();
            let refs = TaskAuthorityRefs::default();
            barrier.wait();
            match orch.admit_provider_request(
                ProviderRequestDraft {
                    project_id: PROJECT,
                    task_id: "task-race",
                    expected_task_version: version,
                    proof: LeaseProof {
                        owner: &owner,
                        lease_epoch: epoch,
                    },
                    reservation_id: reservation,
                    lines: &lines,
                    candidates: &candidates,
                    requirements: &requirements,
                },
                None,
                &refs,
                &clock,
            ) {
                Ok(_) => "ok".to_string(),
                Err(error) => error.label().to_string(),
            }
        })
    };
    let handle_a = spawn("race-a", barrier.clone(), path.clone());
    let handle_b = spawn("race-b", barrier, path.clone());
    let labels = [handle_a.join().unwrap(), handle_b.join().unwrap()];
    assert_eq!(
        labels.iter().filter(|label| *label == "ok").count(),
        1,
        "{labels:?}"
    );
    assert_eq!(
        labels
            .iter()
            .filter(|label| *label == "quota_exceeded")
            .count(),
        1,
        "{labels:?}"
    );
    let check = open_orch(&path, &clock);
    let a_exists = check.quota_reservation_lines(PROJECT, "race-a").is_ok();
    let b_exists = check.quota_reservation_lines(PROJECT, "race-b").is_ok();
    assert_ne!(a_exists, b_exists);
}

#[test]
fn admission_gate_blocks_authority_lease_and_emergency_stop() {
    let scenarios = [
        "version_conflict",
        "stale_lease",
        "lease_expired",
        "task_not_executing",
        "grant_revoked",
        "approval_pending",
        "credential_locked",
        "authority_missing",
        "emergency_stop_active",
    ];
    for scenario in scenarios {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{scenario}.sqlite"));
        let clock = FixedClock::new(NOW);
        let clock_arc = Arc::new(FixedClock::new(NOW));
        let (approvals, broker) = build_stores(dir.path(), &clock_arc);
        if scenario == "grant_revoked" {
            broker
                .store_grant(grant("g-1", Some("task-1"), NOW))
                .unwrap();
            broker.revoke_grant("g-1").unwrap();
        }
        if scenario == "approval_pending" {
            approvals
                .submit(task_scope("task-1"), None, false)
                .expect("pending approval");
        }
        if scenario == "credential_locked" {
            broker.lock_vault();
        }
        let mut orch = open_orch(&path, &clock);
        let redactor = Redactor::empty();
        if scenario == "task_not_executing" {
            orch.database_mut()
                .create_task(PROJECT, "task-1", &clock, &redactor)
                .unwrap();
        }
        let claimed = if scenario == "task_not_executing" {
            None
        } else {
            Some(create_and_claim(&mut orch, &clock, "task-1"))
        };
        record_snapshot(
            &mut orch,
            &clock,
            LimitScope::Provider,
            "openai",
            100,
            0,
            None,
        );
        if scenario == "lease_expired" {
            clock.advance(601);
        }
        if scenario == "emergency_stop_active" {
            orch.activate_emergency_stop("owner", None, &clock).unwrap();
        }
        let refs = match scenario {
            "grant_revoked" => TaskAuthorityRefs {
                grant_ids: vec!["g-1".into()],
                ..TaskAuthorityRefs::default()
            },
            "approval_pending" => TaskAuthorityRefs {
                approval_ids: approvals
                    .list_pending()
                    .first()
                    .map(|approval| vec![approval.id.clone()])
                    .unwrap_or_default(),
                ..TaskAuthorityRefs::default()
            },
            "credential_locked" => TaskAuthorityRefs {
                credential_id: Some("cred-active".into()),
                ..TaskAuthorityRefs::default()
            },
            "authority_missing" => TaskAuthorityRefs {
                grant_ids: vec!["g-missing".into()],
                ..TaskAuthorityRefs::default()
            },
            _ => TaskAuthorityRefs::default(),
        };
        let authority = AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        };
        let authority_opt = if scenario == "authority_missing" {
            None
        } else {
            Some(&authority)
        };
        let candidates = [candidate(ProviderKind::OpenAi, "acct-a", "gpt")];
        let requirements = RouteRequirements::default();
        let lines = [line("openai", 1)];
        let version = orch.database().get_task(PROJECT, "task-1").unwrap().version;
        let expected_version = if scenario == "version_conflict" {
            version + 5
        } else {
            version
        };
        let proof = if let Some(claimed) = &claimed {
            LeaseProof {
                owner: &claimed.lease.owner,
                lease_epoch: if scenario == "stale_lease" {
                    claimed.lease.lease_epoch + 1
                } else {
                    claimed.lease.lease_epoch
                },
            }
        } else {
            LeaseProof {
                owner: "worker",
                lease_epoch: 1,
            }
        };
        let events_before = events(&orch, "task-1").len();
        let label = error_label(orch.admit_provider_request(
            ProviderRequestDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: expected_version,
                proof,
                reservation_id: "res-blocked",
                lines: &lines,
                candidates: &candidates,
                requirements: &requirements,
            },
            authority_opt,
            &refs,
            &clock,
        ));
        assert_eq!(label, scenario, "scenario {scenario}");
        assert_eq!(events(&orch, "task-1").len(), events_before);
        assert_eq!(
            error_label(orch.quota_reservation_lines(PROJECT, "res-blocked")),
            "quota_reservation_missing"
        );
        assert_eq!(
            orch.database().get_task(PROJECT, "task-1").unwrap().version,
            version
        );
    }
}

#[test]
fn admission_gate_thresholds_route_modes_breakers_and_policy() {
    // 64% normal, 65% alternatives (no checkpoint required).
    for (used, expected_stage, requires_checkpoint) in [
        (64u64, impkeeper_orchestrator::ThresholdStage::Normal, false),
        (
            65,
            impkeeper_orchestrator::ThresholdStage::PrepareAlternatives,
            false,
        ),
        (
            80,
            impkeeper_orchestrator::ThresholdStage::PrepareCheckpoint,
            true,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("threshold-{used}.sqlite"));
        let clock = FixedClock::new(NOW);
        let clock_arc = Arc::new(FixedClock::new(NOW));
        let (approvals, broker) = build_stores(dir.path(), &clock_arc);
        let authority = AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        };
        let mut orch = open_orch(&path, &clock);
        let claimed = create_and_claim(&mut orch, &clock, "task-1");
        record_snapshot(
            &mut orch,
            &clock,
            LimitScope::Provider,
            "openai",
            100,
            used,
            None,
        );
        let candidates = [candidate(ProviderKind::OpenAi, "acct-a", "gpt")];
        let requirements = RouteRequirements::default();
        let lines = [line("openai", 1)];

        if requires_checkpoint {
            let label = error_label(orch.admit_provider_request(
                ProviderRequestDraft {
                    project_id: PROJECT,
                    task_id: "task-1",
                    expected_task_version: claimed.task.version,
                    proof: LeaseProof {
                        owner: &claimed.lease.owner,
                        lease_epoch: claimed.lease.lease_epoch,
                    },
                    reservation_id: "res-x",
                    lines: &lines,
                    candidates: &candidates,
                    requirements: &requirements,
                },
                Some(&authority),
                &TaskAuthorityRefs::default(),
                &clock,
            ));
            assert_eq!(label, "missing_checkpoint");
            assert_eq!(
                error_label(orch.quota_reservation_lines(PROJECT, "res-x")),
                "quota_reservation_missing"
            );
            assert_eq!(
                orch.database().get_task(PROJECT, "task-1").unwrap().status,
                TaskStatus::Running
            );
            save_checkpoint(&mut orch, &clock, "task-1");
        }
        let version = task_version(&orch, "task-1");
        let admission = orch
            .admit_provider_request(
                ProviderRequestDraft {
                    project_id: PROJECT,
                    task_id: "task-1",
                    expected_task_version: version,
                    proof: LeaseProof {
                        owner: &claimed.lease.owner,
                        lease_epoch: claimed.lease.lease_epoch,
                    },
                    reservation_id: "res-ok",
                    lines: &lines,
                    candidates: &candidates,
                    requirements: &requirements,
                },
                Some(&authority),
                &TaskAuthorityRefs::default(),
                &clock,
            )
            .expect("admit");
        assert_eq!(admission.threshold_stage, expected_stage);
        assert_eq!(
            orch.database().get_task(PROJECT, "task-1").unwrap().status,
            TaskStatus::Running
        );
    }

    // 90% excludes the route for new work even in quality mode; automatic picks
    // the lower-stage alternative instead.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("move-new-work.sqlite");
    let clock = FixedClock::new(NOW);
    let clock_arc = Arc::new(FixedClock::new(NOW));
    let (approvals, broker) = build_stores(dir.path(), &clock_arc);
    let authority = AuthorityStores {
        approvals: approvals.as_ref(),
        broker: &broker,
    };
    let mut orch = open_orch(&path, &clock);
    let claimed = create_and_claim(&mut orch, &clock, "task-1");
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "openai",
        100,
        90,
        None,
    );
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "anthropic",
        100,
        10,
        None,
    );
    let mut expensive = candidate(ProviderKind::OpenAi, "acct-a", "gpt");
    expensive.quality_tier = 5;
    expensive.cost_micros = 10;
    let mut cheap = candidate(ProviderKind::Anthropic, "acct-b", "claude");
    cheap.quality_tier = 2;
    cheap.cost_micros = 200;
    let candidates = [expensive.clone(), cheap.clone()];
    let requirements = RouteRequirements {
        route_mode: impkeeper_orchestrator::RouteMode::Quality,
        ..RouteRequirements::default()
    };
    let lines = [line("openai", 1)];
    save_checkpoint(&mut orch, &clock, "task-1");
    let version = task_version(&orch, "task-1");
    let label = error_label(orch.admit_provider_request(
        ProviderRequestDraft {
            project_id: PROJECT,
            task_id: "task-1",
            expected_task_version: version,
            proof: LeaseProof {
                owner: &claimed.lease.owner,
                lease_epoch: claimed.lease.lease_epoch,
            },
            reservation_id: "res-quality",
            lines: &lines,
            candidates: &candidates,
            requirements: &requirements,
        },
        Some(&authority),
        &TaskAuthorityRefs::default(),
        &clock,
    ));
    assert_eq!(label, "new_work_moved");
    let automatic = RouteRequirements::default();
    let admission = orch
        .admit_provider_request(
            ProviderRequestDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: version,
                proof: LeaseProof {
                    owner: &claimed.lease.owner,
                    lease_epoch: claimed.lease.lease_epoch,
                },
                reservation_id: "res-auto",
                lines: &lines,
                candidates: &candidates,
                requirements: &automatic,
            },
            Some(&authority),
            &TaskAuthorityRefs::default(),
            &clock,
        )
        .expect("automatic avoids 90% route");
    assert_eq!(admission.route.provider, ProviderKind::Anthropic);

    // Exhausted (100%) candidate is excluded by the evaluator.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("exhausted.sqlite");
    let clock = FixedClock::new(NOW);
    let clock_arc = Arc::new(FixedClock::new(NOW));
    let (approvals, broker) = build_stores(dir.path(), &clock_arc);
    let authority = AuthorityStores {
        approvals: approvals.as_ref(),
        broker: &broker,
    };
    let mut orch = open_orch(&path, &clock);
    let claimed = create_and_claim(&mut orch, &clock, "task-1");
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "openai",
        100,
        100,
        None,
    );
    let candidates = [candidate(ProviderKind::OpenAi, "acct-a", "gpt")];
    let lines = [line("openai", 1)];
    let label = error_label(orch.admit_provider_request(
        ProviderRequestDraft {
            project_id: PROJECT,
            task_id: "task-1",
            expected_task_version: claimed.task.version,
            proof: LeaseProof {
                owner: &claimed.lease.owner,
                lease_epoch: claimed.lease.lease_epoch,
            },
            reservation_id: "res-exhausted",
            lines: &lines,
            candidates: &candidates,
            requirements: &RouteRequirements::default(),
        },
        Some(&authority),
        &TaskAuthorityRefs::default(),
        &clock,
    ));
    assert_eq!(label, "no_eligible_route");

    // Open breaker excludes; closed alternative selected. Policy and paid
    // fallback rules come from the durable overlay and requirements.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("breaker-policy.sqlite");
    let clock = FixedClock::new(NOW);
    let clock_arc = Arc::new(FixedClock::new(NOW));
    let (approvals, broker) = build_stores(dir.path(), &clock_arc);
    let authority = AuthorityStores {
        approvals: approvals.as_ref(),
        broker: &broker,
    };
    let mut orch = open_orch(&path, &clock);
    let claimed = create_and_claim(&mut orch, &clock, "task-1");
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "openai",
        100,
        0,
        None,
    );
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "anthropic",
        100,
        0,
        None,
    );
    let openai_candidate = candidate(ProviderKind::OpenAi, "acct-a", "gpt");
    let openai_key = route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt");
    orch.record_breaker_failure(PROJECT, &openai_key, FailureClass::Outage, 1, 600, &clock)
        .unwrap();
    let candidates = [
        openai_candidate.clone(),
        candidate(ProviderKind::Anthropic, "acct-b", "claude"),
    ];
    let lines = [line("anthropic", 1)];
    let admission = orch
        .admit_provider_request(
            ProviderRequestDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: claimed.task.version,
                proof: LeaseProof {
                    owner: &claimed.lease.owner,
                    lease_epoch: claimed.lease.lease_epoch,
                },
                reservation_id: "res-breaker",
                lines: &lines,
                candidates: &candidates,
                requirements: &RouteRequirements::default(),
            },
            Some(&authority),
            &TaskAuthorityRefs::default(),
            &clock,
        )
        .expect("breaker fallback route");
    assert_eq!(admission.route.provider, ProviderKind::Anthropic);
    assert_eq!(admission.route.quota_percent_used, Some(0));
    let breaker_excluded = admission
        .decision
        .evaluations
        .iter()
        .find(|evaluation| evaluation.provider == ProviderKind::OpenAi)
        .expect("openai evaluation");
    assert!(
        breaker_excluded
            .reasons
            .contains(&"breaker_open".to_string())
    );

    // Local-only excludes external routes; paid fallback requires explicit
    // authorization and only bills when authorized.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("policy.sqlite");
    let clock = FixedClock::new(NOW);
    let clock_arc = Arc::new(FixedClock::new(NOW));
    let (approvals, broker) = build_stores(dir.path(), &clock_arc);
    let authority = AuthorityStores {
        approvals: approvals.as_ref(),
        broker: &broker,
    };
    let mut orch = open_orch(&path, &clock);
    let claimed = create_and_claim(&mut orch, &clock, "task-1");
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "ollama_local",
        100,
        0,
        None,
    );
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "openai",
        100,
        0,
        None,
    );
    let mut local = candidate(ProviderKind::OllamaLocal, "acct-local", "local");
    local.external = false;
    let external = candidate(ProviderKind::OpenAi, "acct-a", "gpt");
    let local_candidates = [external.clone(), local.clone()];
    let lines = [line("ollama_local", 1)];
    let local_only = RouteRequirements {
        local_only: true,
        ..RouteRequirements::default()
    };
    let admission = orch
        .admit_provider_request(
            ProviderRequestDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: claimed.task.version,
                proof: LeaseProof {
                    owner: &claimed.lease.owner,
                    lease_epoch: claimed.lease.lease_epoch,
                },
                reservation_id: "res-local",
                lines: &lines,
                candidates: &local_candidates,
                requirements: &local_only,
            },
            Some(&authority),
            &TaskAuthorityRefs::default(),
            &clock,
        )
        .expect("local route");
    assert_eq!(admission.route.provider, ProviderKind::OllamaLocal);
    let label = error_label(orch.admit_provider_request(
        ProviderRequestDraft {
            project_id: PROJECT,
            task_id: "task-1",
            expected_task_version: claimed.task.version,
            proof: LeaseProof {
                owner: &claimed.lease.owner,
                lease_epoch: claimed.lease.lease_epoch,
            },
            reservation_id: "res-local-blocked",
            lines: &lines,
            candidates: &[candidate(ProviderKind::OpenAi, "acct-a", "gpt")],
            requirements: &local_only,
        },
        Some(&authority),
        &TaskAuthorityRefs::default(),
        &clock,
    ));
    assert_eq!(label, "no_eligible_route");

    let mut fallback = candidate(ProviderKind::Kimi, "acct-f", "kimi");
    fallback.fallback_billed = true;
    fallback.cost_micros = 10;
    let normal = candidate(ProviderKind::Anthropic, "acct-b", "claude");
    let fallback_candidates = [fallback.clone(), normal.clone()];
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "kimi",
        100,
        0,
        None,
    );
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "anthropic",
        100,
        0,
        None,
    );
    let lines = [line("anthropic", 1)];
    let denied = orch
        .admit_provider_request(
            ProviderRequestDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: claimed.task.version,
                proof: LeaseProof {
                    owner: &claimed.lease.owner,
                    lease_epoch: claimed.lease.lease_epoch,
                },
                reservation_id: "res-fallback-denied",
                lines: &lines,
                candidates: &fallback_candidates,
                requirements: &RouteRequirements {
                    route_mode: impkeeper_orchestrator::RouteMode::Economy,
                    ..RouteRequirements::default()
                },
            },
            Some(&authority),
            &TaskAuthorityRefs::default(),
            &clock,
        )
        .expect("fallback denied keeps normal route");
    assert_eq!(denied.route.provider, ProviderKind::Anthropic);
    assert!(!denied.decision.paid_fallback_billed);
    let authorized = RouteRequirements {
        route_mode: impkeeper_orchestrator::RouteMode::Economy,
        paid_fallback_authorized: true,
        ..RouteRequirements::default()
    };
    let lines = [line("kimi", 1)];
    let allowed = orch
        .admit_provider_request(
            ProviderRequestDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: claimed.task.version,
                proof: LeaseProof {
                    owner: &claimed.lease.owner,
                    lease_epoch: claimed.lease.lease_epoch,
                },
                reservation_id: "res-fallback-allowed",
                lines: &lines,
                candidates: &fallback_candidates,
                requirements: &authorized,
            },
            Some(&authority),
            &TaskAuthorityRefs::default(),
            &clock,
        )
        .expect("authorized fallback");
    assert_eq!(allowed.route.provider, ProviderKind::Kimi);
    assert!(allowed.decision.paid_fallback_billed);
}

#[test]
fn failure_handler_waits_on_quota_known_and_unknown_resets_and_exhausted_backoff() {
    let policy = BackoffPolicy::default();
    for (mode, reset_at, attempt) in [("known", Some(NOW + 30), 0u32), ("unknown", None, 0u32)] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("wait-{mode}.sqlite"));
        let clock = FixedClock::new(NOW);
        let clock_arc = Arc::new(FixedClock::new(NOW));
        let (approvals, broker) = build_stores(dir.path(), &clock_arc);
        let authority = AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        };
        let mut orch = open_orch(&path, &clock);
        create_and_claim(&mut orch, &clock, "task-1");
        save_checkpoint(&mut orch, &clock, "task-1");
        let version = task_version(&orch, "task-1");
        record_snapshot(
            &mut orch,
            &clock,
            LimitScope::Provider,
            "openai",
            100,
            100,
            Some(NOW + 30),
        );
        let candidates = [candidate(ProviderKind::OpenAi, "acct-a", "gpt")];
        let requirements = RouteRequirements::default();
        let mut random = DeterministicRandom::new(9);
        let resolution = orch
            .handle_provider_failure(
                ProviderFailureDraft {
                    project_id: PROJECT,
                    task_id: "task-1",
                    expected_task_version: version,
                    failure: ProviderFailureInput::Normalized(ErrorKind::QuotaExhausted),
                    breaker_key: &route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt"),
                    breaker_failure_threshold: 2,
                    breaker_open_duration_s: 600,
                    quota_reset_at: reset_at,
                    wait_attempt: attempt,
                    wait_policy: &policy,
                    wait_limit_seconds: 3_600,
                    wait_resume_policy: ResumePolicy::Auto,
                    candidates: &candidates,
                    requirements: &requirements,
                    handover: None,
                    decision_note: "provider quota exhausted",
                    authority: Some(&authority),
                    authority_refs: &TaskAuthorityRefs::default(),
                },
                &clock,
                &mut random,
                &Redactor::empty(),
            )
            .expect("quota wait");
        let (decision, task) = match resolution {
            FailoverResolution::Waiting { decision, task } => (decision, task),
            other => panic!("expected waiting, got {other:?}"),
        };
        assert_eq!(decision.failure_class, FailureClass::Quota);
        assert!(decision.selected_provider.is_none());
        assert!(decision.exclusions.iter().any(|entry| {
            entry.provider == "openai" && entry.model == "gpt" && entry.reason == "quota_exhausted"
        }));
        assert_eq!(
            decision.threshold_stage,
            impkeeper_orchestrator::ThresholdStage::Exhausted
        );
        assert_eq!(task.status, TaskStatus::WaitingForQuota);
        assert_eq!(task.wait_reason.as_deref(), Some("quota"));
        if mode == "known" {
            assert_eq!(task.next_eligible_at, Some(NOW + 30));
        } else {
            let next = task.next_eligible_at.expect("future backoff");
            assert!(next > NOW && next <= NOW + 3_600);
        }
        assert!(
            orch.database()
                .get_lease(PROJECT, "task-1")
                .unwrap()
                .is_none()
        );
        let recorded = orch.list_failover_decisions(PROJECT, "task-1").unwrap();
        assert_eq!(recorded.len(), 1);
        let event_list = events(&orch, "task-1");
        assert!(
            event_list
                .iter()
                .any(|event| event.event_type == EventType::FailoverDecisionRecorded)
        );
        let wait_event = event_list
            .iter()
            .find(|event| {
                event.event_type == EventType::TaskStatusChanged
                    && event.payload["to"] == json!("waiting_for_quota")
            })
            .expect("waiting event");
        if mode == "known" {
            assert_eq!(wait_event.payload["wait_source"], json!("reported_reset"));
        } else {
            let source = wait_event.payload["wait_source"].as_str().unwrap();
            assert!(
                source == "backoff_jitter" || source == "backoff_wait_limit",
                "{source}"
            );
        }
        // Persistent quota failures never change or open the breaker.
        assert!(orch.list_breaker_records(PROJECT).unwrap().is_empty());
    }

    // Exhausted unknown-reset backoff records the decision only and stores no
    // wait state.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wait-exhausted.sqlite");
    let clock = FixedClock::new(NOW);
    let clock_arc = Arc::new(FixedClock::new(NOW));
    let (approvals, broker) = build_stores(dir.path(), &clock_arc);
    let authority = AuthorityStores {
        approvals: approvals.as_ref(),
        broker: &broker,
    };
    let mut orch = open_orch(&path, &clock);
    create_and_claim(&mut orch, &clock, "task-1");
    save_checkpoint(&mut orch, &clock, "task-1");
    let requirements = RouteRequirements::default();
    let mut random = DeterministicRandom::new(3);
    let version_before = orch.database().get_task(PROJECT, "task-1").unwrap().version;
    let resolution = orch
        .handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: version_before,
                failure: ProviderFailureInput::Normalized(ErrorKind::QuotaExhausted),
                breaker_key: &route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt"),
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
                decision_note: "quota wait exhausted",
                authority: Some(&authority),
                authority_refs: &TaskAuthorityRefs::default(),
            },
            &clock,
            &mut random,
            &Redactor::empty(),
        )
        .expect("exhausted backoff records decision");
    assert!(matches!(resolution, FailoverResolution::WaitExhausted(_)));
    let task = orch.database().get_task(PROJECT, "task-1").unwrap();
    assert_eq!(task.status, TaskStatus::Running);
    assert_eq!(task.version, version_before);
    assert_eq!(
        orch.list_failover_decisions(PROJECT, "task-1")
            .unwrap()
            .len(),
        1
    );

    // Cancelled is not a failure; persistent classes leave the breaker alone.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("class-matrix.sqlite");
    let clock = FixedClock::new(NOW);
    let clock_arc = Arc::new(FixedClock::new(NOW));
    let (approvals, broker) = build_stores(dir.path(), &clock_arc);
    let authority = AuthorityStores {
        approvals: approvals.as_ref(),
        broker: &broker,
    };
    let mut orch = open_orch(&path, &clock);
    let claimed = create_and_claim(&mut orch, &clock, "task-1");
    let key = route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt");
    let mut random = DeterministicRandom::new(5);
    let label = error_label(orch.handle_provider_failure(
        ProviderFailureDraft {
            project_id: PROJECT,
            task_id: "task-1",
            expected_task_version: claimed.task.version,
            failure: ProviderFailureInput::Normalized(ErrorKind::Cancelled),
            breaker_key: &key,
            breaker_failure_threshold: 2,
            breaker_open_duration_s: 600,
            quota_reset_at: None,
            wait_attempt: 0,
            wait_policy: &policy,
            wait_limit_seconds: 3_600,
            wait_resume_policy: ResumePolicy::Auto,
            candidates: &[],
            requirements: &RouteRequirements::default(),
            handover: None,
            decision_note: "cancelled",
            authority: Some(&authority),
            authority_refs: &TaskAuthorityRefs::default(),
        },
        &clock,
        &mut random,
        &Redactor::empty(),
    ));
    assert_eq!(label, "not_a_failure");
    assert!(orch.list_breaker_records(PROJECT).unwrap().is_empty());
    assert!(
        orch.list_failover_decisions(PROJECT, "task-1")
            .unwrap()
            .is_empty()
    );

    // Persistent auth failure records a decision and changes no breaker row.
    let resolution = orch
        .handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: claimed.task.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::AuthExpired),
                breaker_key: &key,
                breaker_failure_threshold: 2,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &[],
                requirements: &RouteRequirements::default(),
                handover: None,
                decision_note: "auth expired",
                authority: Some(&authority),
                authority_refs: &TaskAuthorityRefs::default(),
            },
            &clock,
            &mut random,
            &Redactor::empty(),
        )
        .expect("persistent failure records");
    assert!(matches!(resolution, FailoverResolution::Recorded(_)));
    assert!(orch.list_breaker_records(PROJECT).unwrap().is_empty());

    // Transient failure counts toward opening the durable breaker.
    for expected_failures in [1u32, 2u32] {
        orch.handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: claimed.task.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::ServerError),
                breaker_key: &key,
                breaker_failure_threshold: 2,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &[],
                requirements: &RouteRequirements::default(),
                handover: None,
                decision_note: "transient outage",
                authority: Some(&authority),
                authority_refs: &TaskAuthorityRefs::default(),
            },
            &clock,
            &mut random,
            &Redactor::empty(),
        )
        .expect("transient failure");
        let record = &orch.list_breaker_records(PROJECT).unwrap()[0];
        assert_eq!(record.consecutive_failures, expected_failures);
        if expected_failures == 2 {
            assert_eq!(record.state, impkeeper_orchestrator::BreakerState::Open);
            assert_eq!(record.open_until, Some(NOW + 600));
        }
    }
}

#[test]
fn failure_handler_blocks_authority_and_emergency_stop_without_partial_writes() {
    let policy = BackoffPolicy::default();
    for scenario in [
        "grant_revoked",
        "approval_pending",
        "credential_locked",
        "authority_missing",
        "emergency_stop_active",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{scenario}.sqlite"));
        let clock = FixedClock::new(NOW);
        let clock_arc = Arc::new(FixedClock::new(NOW));
        let (approvals, broker) = build_stores(dir.path(), &clock_arc);
        if scenario == "grant_revoked" {
            broker
                .store_grant(grant("g-1", Some("task-1"), NOW))
                .unwrap();
            broker.revoke_grant("g-1").unwrap();
        }
        if scenario == "approval_pending" {
            approvals
                .submit(task_scope("task-1"), None, false)
                .expect("pending");
        }
        if scenario == "credential_locked" {
            broker.lock_vault();
        }
        let authority = AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        };
        let mut orch = open_orch(&path, &clock);
        create_and_claim(&mut orch, &clock, "task-1");
        save_checkpoint(&mut orch, &clock, "task-1");
        if scenario == "emergency_stop_active" {
            orch.activate_emergency_stop("owner", None, &clock).unwrap();
        }
        let refs = match scenario {
            "grant_revoked" => TaskAuthorityRefs {
                grant_ids: vec!["g-1".into()],
                ..TaskAuthorityRefs::default()
            },
            "approval_pending" => TaskAuthorityRefs {
                approval_ids: approvals
                    .list_pending()
                    .first()
                    .map(|approval| vec![approval.id.clone()])
                    .unwrap_or_default(),
                ..TaskAuthorityRefs::default()
            },
            "credential_locked" => TaskAuthorityRefs {
                credential_id: Some("cred-active".into()),
                ..TaskAuthorityRefs::default()
            },
            "authority_missing" => TaskAuthorityRefs {
                grant_ids: vec!["g-missing".into()],
                ..TaskAuthorityRefs::default()
            },
            _ => TaskAuthorityRefs::default(),
        };
        let authority_opt = if scenario == "authority_missing" {
            None
        } else {
            Some(&authority)
        };
        let candidates = [candidate(ProviderKind::Anthropic, "acct-b", "claude")];
        let requirements = RouteRequirements::default();
        let mut random = DeterministicRandom::new(4);
        let events_before = events(&orch, "task-1").len();
        let version_before = orch.database().get_task(PROJECT, "task-1").unwrap().version;
        let label = error_label(orch.handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: version_before,
                failure: ProviderFailureInput::Normalized(ErrorKind::AuthRevoked),
                breaker_key: &route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt"),
                breaker_failure_threshold: 2,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &candidates,
                requirements: &requirements,
                handover: None,
                decision_note: "blocked failover",
                authority: authority_opt,
                authority_refs: &refs,
            },
            &clock,
            &mut random,
            &Redactor::empty(),
        ));
        assert_eq!(label, scenario, "scenario {scenario}");
        assert!(
            orch.list_failover_decisions(PROJECT, "task-1")
                .unwrap()
                .is_empty()
        );
        assert_eq!(events(&orch, "task-1").len(), events_before);
        assert_eq!(
            orch.database().get_task(PROJECT, "task-1").unwrap().version,
            version_before
        );
        assert!(
            orch.list_handovers(PROJECT, "task-1")
                .expect("handovers")
                .is_empty()
        );
        assert_eq!(
            orch.database()
                .list_attempts(PROJECT, "task-1")
                .unwrap()
                .len(),
            1
        );
    }
}

#[test]
fn failover_handover_is_atomic_provider_neutral_and_reconciles_effects() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("failover.sqlite");
    let clock = FixedClock::new(NOW);
    let clock_arc = Arc::new(FixedClock::new(NOW));
    let (approvals, broker) = build_stores(dir.path(), &clock_arc);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);
    create_and_claim(&mut orch, &clock, "task-1");
    let checkpoint_version = save_checkpoint(&mut orch, &clock, "task-1");
    let entries = [
        ContextEntryDraft {
            kind: "goal",
            content: "fail over to another authorized provider",
        },
        ContextEntryDraft {
            kind: "progress",
            content: "checkpoint retained",
        },
    ];
    let loss_notes = ["provider-native reasoning summary omitted"];
    let snapshot = orch
        .record_context_snapshot(
            ContextSnapshotDraft {
                project_id: PROJECT,
                task_id: "task-1",
                entries: &entries,
                loss_notes: &loss_notes,
            },
            &clock,
            &redactor,
        )
        .expect("snapshot");

    // One confirmed effect must stay single-effect across the failover.
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-1",
                idem_key: "idem-conf",
                effect_id: "effect-conf",
                payload: &json!({"step": "confirmed"}),
            },
            &clock,
            &redactor,
        )
        .expect("prepare confirmed");
    orch.database_mut()
        .try_mark_dispatched("idem-conf", &clock, &redactor)
        .expect("dispatch confirmed");
    orch.database_mut()
        .confirm_effect("idem-conf", &json!({"ok": true}), &clock, &redactor)
        .expect("confirm confirmed");
    // One pending call must reconcile by read-back before failover is allowed.
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-1",
                idem_key: "idem-unc",
                effect_id: "effect-unc",
                payload: &json!({"step": "pending"}),
            },
            &clock,
            &redactor,
        )
        .expect("prepare pending");
    orch.database_mut()
        .try_mark_dispatched("idem-unc", &clock, &redactor)
        .expect("dispatch pending");

    let provider_openai = candidate(ProviderKind::OpenAi, "acct-a", "gpt");
    let provider_anthropic = candidate(ProviderKind::Anthropic, "acct-b", "claude");
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "openai",
        100,
        100,
        None,
    );
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "anthropic",
        100,
        0,
        None,
    );
    let stop_version = task_version(&orch, "task-1");
    let stopped = orch
        .stop(
            PROJECT,
            "task-1",
            stop_version,
            Some(&CheckpointDraft::minimal(
                2,
                "failover",
                "continue on target",
            )),
            &clock,
            &redactor,
        )
        .expect("stop with checkpoint");
    assert_eq!(stopped.status, TaskStatus::Stopped);
    let handover_fields = FailoverHandoverFields {
        source_provider: "openai",
        source_model: "gpt",
        source_session: "host-session-a",
        target_session: "host-session-b",
        checkpoint_version,
        context_version: snapshot.version,
        target_context_tokens: Some(10_000),
        actor: "owner",
        note: "failover to anthropic claude",
        build: None,
    };
    let authority = AuthorityStores {
        approvals: approvals.as_ref(),
        broker: &broker,
    };
    let candidates = [provider_openai.clone(), provider_anthropic.clone()];
    let requirements = RouteRequirements::default();
    let policy = BackoffPolicy::default();
    let mut random = DeterministicRandom::new(5);
    let blocked = error_label(orch.handle_provider_failure(
        ProviderFailureDraft {
            project_id: PROJECT,
            task_id: "task-1",
            expected_task_version: stopped.version,
            failure: ProviderFailureInput::Normalized(ErrorKind::QuotaExhausted),
            breaker_key: &route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt"),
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
            decision_note: "route failover",
            authority: Some(&authority),
            authority_refs: &TaskAuthorityRefs::default(),
        },
        &clock,
        &mut random,
        &redactor,
    ));
    assert_eq!(blocked, "reconciliation_required");
    assert!(
        orch.list_failover_decisions(PROJECT, "task-1")
            .unwrap()
            .is_empty()
    );
    assert!(
        orch.list_handovers(PROJECT, "task-1")
            .expect("handovers")
            .is_empty()
    );
    assert_eq!(
        orch.database().get_task(PROJECT, "task-1").unwrap().status,
        TaskStatus::Stopped
    );
    assert_eq!(
        orch.database().get_journal("idem-unc").unwrap().state,
        JournalState::Dispatched
    );

    // Read-back reconciliation resolves the pending effect with zero duplicate
    // dispatch; the confirmed effect stays untouched.
    let mut receiver = AppliedReceiver::new();
    orch.database_mut()
        .recover_task(PROJECT, "task-1", &mut receiver, &clock, &redactor)
        .expect("recover task");
    assert_eq!((receiver.dispatch.get(), receiver.read_back.get()), (0, 1));
    assert_eq!(
        orch.database().get_journal("idem-unc").unwrap().state,
        JournalState::Reconciled
    );
    assert_eq!(
        orch.database().get_journal("idem-conf").unwrap().state,
        JournalState::Confirmed
    );

    let resolution = orch
        .handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: stopped.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::QuotaExhausted),
                breaker_key: &route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt"),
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
                decision_note: "route failover",
                authority: Some(&authority),
                authority_refs: &TaskAuthorityRefs::default(),
            },
            &clock,
            &mut random,
            &redactor,
        )
        .expect("failover handover");
    let (decision, outcome): (_, Box<HandoverOutcome>) = match resolution {
        FailoverResolution::Handover { decision, outcome } => (decision, outcome),
        other => panic!("expected handover, got {other:?}"),
    };
    assert_eq!(decision.failure_class, FailureClass::Quota);
    assert_eq!(decision.selected_provider.as_deref(), Some("anthropic"));
    assert_eq!(decision.selected_model.as_deref(), Some("claude"));
    assert!(!decision.paid_fallback_billed);
    assert!(
        decision
            .exclusions
            .iter()
            .any(|entry| { entry.provider == "openai" && entry.reason == "quota_exhausted" })
    );
    assert_eq!(
        outcome.handover.kind,
        impkeeper_orchestrator::HandoverKind::Failover
    );
    assert_eq!(outcome.handover.source_provider, "openai");
    assert_eq!(outcome.handover.target_provider, "anthropic");
    assert_eq!(outcome.handover.target_model, "claude");
    assert_eq!(outcome.handover.source_session, "host-session-a");
    assert_eq!(outcome.handover.target_session, "host-session-b");
    assert_eq!(outcome.task.status, TaskStatus::Queued);
    assert_eq!(outcome.task.attempt, 2);
    let attempts = orch.database().list_attempts(PROJECT, "task-1").unwrap();
    assert_eq!(attempts.len(), 2);
    let settings = attempts[1].settings.as_object().expect("settings object");
    assert_eq!(settings.len(), 3);
    assert!(settings.contains_key("handover_seq"));
    assert!(settings.contains_key("checkpoint_version"));
    assert!(settings.contains_key("context_version"));
    for forbidden in [
        "grant",
        "approval",
        "credential",
        "provider_session",
        "cache",
        "reasoning",
    ] {
        assert!(
            !settings.keys().any(|key| key.contains(forbidden)),
            "unexpected reference {forbidden}"
        );
    }
    let event_list = events(&orch, "task-1");
    assert!(event_list.iter().any(|event| {
        event.event_type == EventType::TaskHandoverRecorded
            && event.payload["kind"] == json!("failover")
            && event.payload["handover_seq"] == json!(1)
    }));
    assert!(event_list.iter().any(|event| {
        event.event_type == EventType::TaskStatusChanged
            && event.payload["reason"] == json!("handover_scheduled")
    }));
    assert!(event_list.iter().any(|event| {
        event.event_type == EventType::FailoverDecisionRecorded && event.payload["seq"] == json!(1)
    }));
    assert_eq!(
        orch.database().get_journal("idem-conf").unwrap().state,
        JournalState::Confirmed
    );
    assert_eq!(
        orch.database().get_journal("idem-unc").unwrap().state,
        JournalState::Reconciled
    );
    assert_eq!((receiver.dispatch.get(), receiver.read_back.get()), (0, 1));

    // Reopen: decision, handover and attempts persist; the pending read-back
    // effect is not repeated by the replacement attempt.
    drop(orch);
    let reopened = open_orch(&path, &clock);
    let decisions = reopened.list_failover_decisions(PROJECT, "task-1").unwrap();
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].seq, 1);
    assert_eq!(reopened.list_handovers(PROJECT, "task-1").unwrap().len(), 1);
    assert_eq!(
        reopened
            .database()
            .list_attempts(PROJECT, "task-1")
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        reopened.database().get_journal("idem-conf").unwrap().state,
        JournalState::Confirmed
    );
}

#[test]
fn failover_handover_rolls_back_on_late_failure_redaction_and_ineligible_inputs() {
    let policy = BackoffPolicy::default();
    // Late SQLite failure after the decision row insert rolls everything back.
    {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("late-rollback.sqlite");
        let clock = FixedClock::new(NOW);
        let clock_arc = Arc::new(FixedClock::new(NOW));
        let (approvals, broker) = build_stores(dir.path(), &clock_arc);
        let redactor = Redactor::empty();
        let mut orch = open_orch(&path, &clock);
        create_and_claim(&mut orch, &clock, "task-1");
        let checkpoint_version = save_checkpoint(&mut orch, &clock, "task-1");
        let entries = [ContextEntryDraft {
            kind: "goal",
            content: "fail over",
        }];
        let snapshot = orch
            .record_context_snapshot(
                ContextSnapshotDraft {
                    project_id: PROJECT,
                    task_id: "task-1",
                    entries: &entries,
                    loss_notes: &[],
                },
                &clock,
                &redactor,
            )
            .unwrap();
        let stop_version = task_version(&orch, "task-1");
        let stopped = orch
            .stop(
                PROJECT,
                "task-1",
                stop_version,
                Some(&CheckpointDraft::minimal(2, "failover", "continue")),
                &clock,
                &redactor,
            )
            .unwrap();
        record_snapshot(
            &mut orch,
            &clock,
            LimitScope::Provider,
            "anthropic",
            100,
            0,
            None,
        );
        let raw = Connection::open(&path).unwrap();
        raw.execute_batch(
            "CREATE TRIGGER fail_handover_insert BEFORE INSERT ON task_handovers
             BEGIN SELECT RAISE(ABORT, 'late failure'); END;",
        )
        .unwrap();
        let authority = AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        };
        let candidates = [candidate(ProviderKind::Anthropic, "acct-b", "claude")];
        let requirements = RouteRequirements::default();
        let handover_fields = FailoverHandoverFields {
            source_provider: "openai",
            source_model: "gpt",
            source_session: "session-a",
            target_session: "session-b",
            checkpoint_version,
            context_version: snapshot.version,
            target_context_tokens: Some(10_000),
            actor: "owner",
            note: "failover",
            build: None,
        };
        let mut random = DeterministicRandom::new(5);
        let events_before = events(&orch, "task-1").len();
        let error = orch
            .handle_provider_failure(
                ProviderFailureDraft {
                    project_id: PROJECT,
                    task_id: "task-1",
                    expected_task_version: stopped.version,
                    failure: ProviderFailureInput::Normalized(ErrorKind::ServerError),
                    breaker_key: &route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt"),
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
                    decision_note: "route failover",
                    authority: Some(&authority),
                    authority_refs: &TaskAuthorityRefs::default(),
                },
                &clock,
                &mut random,
                &redactor,
            )
            .expect_err("trigger abort");
        assert!(matches!(error, OrchestratorError::Storage(_)));
        assert!(
            orch.list_failover_decisions(PROJECT, "task-1")
                .unwrap()
                .is_empty()
        );
        assert!(
            orch.list_handovers(PROJECT, "task-1")
                .expect("handovers")
                .is_empty()
        );
        assert_eq!(events(&orch, "task-1").len(), events_before);
        let task = orch.database().get_task(PROJECT, "task-1").unwrap();
        assert_eq!(task.status, TaskStatus::Stopped);
        assert_eq!(task.version, stopped.version);
        assert_eq!(
            orch.database()
                .list_attempts(PROJECT, "task-1")
                .unwrap()
                .len(),
            1
        );
    }

    // Redactor failure and redacted canary fail closed with no rows.
    {
        let redactor_case = "failing";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("redact-{redactor_case}.sqlite"));
        let clock = FixedClock::new(NOW);
        let clock_arc = Arc::new(FixedClock::new(NOW));
        let (approvals, broker) = build_stores(dir.path(), &clock_arc);
        let clear = Redactor::empty();
        let mut orch = open_orch(&path, &clock);
        create_and_claim(&mut orch, &clock, "task-1");
        let checkpoint_version = save_checkpoint(&mut orch, &clock, "task-1");
        let entries = [ContextEntryDraft {
            kind: "goal",
            content: "fail over",
        }];
        let snapshot = orch
            .record_context_snapshot(
                ContextSnapshotDraft {
                    project_id: PROJECT,
                    task_id: "task-1",
                    entries: &entries,
                    loss_notes: &[],
                },
                &clock,
                &clear,
            )
            .unwrap();
        let stop_version = task_version(&orch, "task-1");
        let stopped = orch
            .stop(
                PROJECT,
                "task-1",
                stop_version,
                Some(&CheckpointDraft::minimal(2, "failover", "continue")),
                &clock,
                &clear,
            )
            .unwrap();
        record_snapshot(
            &mut orch,
            &clock,
            LimitScope::Provider,
            "anthropic",
            100,
            0,
            None,
        );
        let authority = AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        };
        let candidates = [candidate(ProviderKind::Anthropic, "acct-b", "claude")];
        let requirements = RouteRequirements::default();
        let note = if redactor_case == "canary" {
            format!("route failover {CANARY}")
        } else {
            "route failover".to_string()
        };
        let handover_fields = FailoverHandoverFields {
            source_provider: "openai",
            source_model: "gpt",
            source_session: "session-a",
            target_session: "session-b",
            checkpoint_version,
            context_version: snapshot.version,
            target_context_tokens: Some(10_000),
            actor: "owner",
            note: &note,
            build: None,
        };
        let redactor_failing = FailingRedactor;
        let canary_redactor = Redactor::new([CANARY]).unwrap();
        let active_redactor: &dyn PayloadRedactor = match redactor_case {
            "failing" => &redactor_failing,
            _ => &canary_redactor,
        };
        let mut random = DeterministicRandom::new(5);
        let events_before = events(&orch, "task-1").len();
        let label = error_label(orch.handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: stopped.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::ServerError),
                breaker_key: &route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt"),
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
                decision_note: &note,
                authority: Some(&authority),
                authority_refs: &TaskAuthorityRefs::default(),
            },
            &clock,
            &mut random,
            active_redactor,
        ));
        if redactor_case == "failing" {
            assert_eq!(label, "failover_redaction");
        } else {
            assert_eq!(label, "failover_redaction");
            assert!(!db_contains(&path, CANARY));
        }
        assert!(
            orch.list_failover_decisions(PROJECT, "task-1")
                .unwrap()
                .is_empty()
        );
        assert!(
            orch.list_handovers(PROJECT, "task-1")
                .expect("handovers")
                .is_empty()
        );
        assert_eq!(events(&orch, "task-1").len(), events_before);
        assert_eq!(
            orch.database().get_task(PROJECT, "task-1").unwrap().status,
            TaskStatus::Stopped
        );
    }

    // Canary that is redacted rather than unchanged persists no raw canary.
    {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("canary-redacted.sqlite");
        let clock = FixedClock::new(NOW);
        let clock_arc = Arc::new(FixedClock::new(NOW));
        let (approvals, broker) = build_stores(dir.path(), &clock_arc);
        let clear = Redactor::empty();
        let mut orch = open_orch(&path, &clock);
        create_and_claim(&mut orch, &clock, "task-1");
        let checkpoint_version = save_checkpoint(&mut orch, &clock, "task-1");
        let entries = [ContextEntryDraft {
            kind: "goal",
            content: "fail over",
        }];
        let snapshot = orch
            .record_context_snapshot(
                ContextSnapshotDraft {
                    project_id: PROJECT,
                    task_id: "task-1",
                    entries: &entries,
                    loss_notes: &[],
                },
                &clock,
                &clear,
            )
            .unwrap();
        let stop_version = task_version(&orch, "task-1");
        let stopped = orch
            .stop(
                PROJECT,
                "task-1",
                stop_version,
                Some(&CheckpointDraft::minimal(2, "failover", "continue")),
                &clock,
                &clear,
            )
            .unwrap();
        record_snapshot(
            &mut orch,
            &clock,
            LimitScope::Provider,
            "anthropic",
            100,
            0,
            None,
        );
        let authority = AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        };
        let candidates = [candidate(ProviderKind::Anthropic, "acct-b", "claude")];
        let requirements = RouteRequirements::default();
        let note = format!("route failover {CANARY}");
        let handover_fields = FailoverHandoverFields {
            source_provider: "openai",
            source_model: "gpt",
            source_session: "session-a",
            target_session: "session-b",
            checkpoint_version,
            context_version: snapshot.version,
            target_context_tokens: Some(10_000),
            actor: "owner",
            note: &note,
            build: None,
        };
        let canary_redactor = Redactor::new([CANARY]).unwrap();
        let mut random = DeterministicRandom::new(5);
        orch.handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: stopped.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::ServerError),
                breaker_key: &route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt"),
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
                decision_note: &note,
                authority: Some(&authority),
                authority_refs: &TaskAuthorityRefs::default(),
            },
            &clock,
            &mut random,
            &canary_redactor,
        )
        .expect("canary redacted");
        assert!(!db_contains(&path, CANARY));
        let decisions = orch.list_failover_decisions(PROJECT, "task-1").unwrap();
        assert_eq!(decisions.len(), 1);
        assert!(!decisions[0].note.contains(CANARY));
        let handovers = orch.list_handovers(PROJECT, "task-1").unwrap();
        assert_eq!(handovers.len(), 1);
        assert!(!handovers[0].note.contains(CANARY));
    }

    // Ineligible status, stale version and cross-project refusals write nothing.
    {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("refusals.sqlite");
        let clock = FixedClock::new(NOW);
        let clock_arc = Arc::new(FixedClock::new(NOW));
        let (approvals, broker) = build_stores(dir.path(), &clock_arc);
        let clear = Redactor::empty();
        let mut orch = open_orch(&path, &clock);
        create_and_claim(&mut orch, &clock, "task-1");
        let checkpoint_version = save_checkpoint(&mut orch, &clock, "task-1");
        let entries = [ContextEntryDraft {
            kind: "goal",
            content: "fail over",
        }];
        let snapshot = orch
            .record_context_snapshot(
                ContextSnapshotDraft {
                    project_id: PROJECT,
                    task_id: "task-1",
                    entries: &entries,
                    loss_notes: &[],
                },
                &clock,
                &clear,
            )
            .unwrap();
        record_snapshot(
            &mut orch,
            &clock,
            LimitScope::Provider,
            "anthropic",
            100,
            0,
            None,
        );
        orch.database_mut()
            .create_task(OTHER, "task-other", &clock, &clear)
            .unwrap();
        let authority = AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        };
        let requirements = RouteRequirements::default();
        let handover_fields = FailoverHandoverFields {
            source_provider: "openai",
            source_model: "gpt",
            source_session: "session-a",
            target_session: "session-b",
            checkpoint_version,
            context_version: snapshot.version,
            target_context_tokens: Some(10_000),
            actor: "owner",
            note: "failover",
            build: None,
        };
        let run = |orch: &mut Orchestrator,
                   task_id: &str,
                   version: u32,
                   random: &mut DeterministicRandom| {
            let candidates = [candidate(ProviderKind::Anthropic, "acct-b", "claude")];
            orch.handle_provider_failure(
                ProviderFailureDraft {
                    project_id: PROJECT,
                    task_id,
                    expected_task_version: version,
                    failure: ProviderFailureInput::Normalized(ErrorKind::ServerError),
                    breaker_key: &route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt"),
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
                    decision_note: "route failover",
                    authority: Some(&authority),
                    authority_refs: &TaskAuthorityRefs::default(),
                },
                &clock,
                random,
                &clear,
            )
        };
        let mut random = DeterministicRandom::new(5);
        let running_version = task_version(&orch, "task-1");
        assert_eq!(
            error_label(run(&mut orch, "task-1", running_version, &mut random)),
            "handover_task_state"
        );
        let stop_version = task_version(&orch, "task-1");
        let stopped = orch
            .stop(
                PROJECT,
                "task-1",
                stop_version,
                Some(&CheckpointDraft::minimal(2, "failover", "continue")),
                &clock,
                &clear,
            )
            .unwrap();
        assert_eq!(
            error_label(run(&mut orch, "task-1", stopped.version + 3, &mut random)),
            "version_conflict"
        );
        assert_eq!(
            error_label(run(&mut orch, "task-other", 1, &mut random)),
            "project_mismatch"
        );
        assert!(
            orch.list_failover_decisions(PROJECT, "task-1")
                .unwrap()
                .is_empty()
        );
        assert!(
            orch.list_handovers(PROJECT, "task-1")
                .expect("handovers")
                .is_empty()
        );
        assert_eq!(
            orch.database().get_task(PROJECT, "task-1").unwrap().status,
            TaskStatus::Stopped
        );
    }
}

#[test]
fn quota_wait_resume_revalidates_and_recovery_preserves_wait_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("resume.sqlite");
    let clock = FixedClock::new(NOW);
    let clock_arc = Arc::new(FixedClock::new(NOW));
    let (approvals, broker) = build_stores(dir.path(), &clock_arc);
    broker
        .store_grant(grant("g-1", Some("task-1"), NOW))
        .unwrap();
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);
    create_and_claim(&mut orch, &clock, "task-1");
    save_checkpoint(&mut orch, &clock, "task-1");
    let wait_version_before = task_version(&orch, "task-1");
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "openai",
        100,
        100,
        Some(NOW + 30),
    );
    let candidates = [candidate(ProviderKind::OpenAi, "acct-a", "gpt")];
    let requirements = RouteRequirements::default();
    let policy = BackoffPolicy::default();
    let mut random = DeterministicRandom::new(5);
    let waiting = match orch
        .handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: wait_version_before,
                failure: ProviderFailureInput::Normalized(ErrorKind::QuotaExhausted),
                breaker_key: &route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt"),
                breaker_failure_threshold: 3,
                breaker_open_duration_s: 600,
                quota_reset_at: Some(NOW + 30),
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &candidates,
                requirements: &requirements,
                handover: None,
                decision_note: "quota exhausted",
                authority: Some(&AuthorityStores {
                    approvals: approvals.as_ref(),
                    broker: &broker,
                }),
                authority_refs: &TaskAuthorityRefs::default(),
            },
            &clock,
            &mut random,
            &redactor,
        )
        .expect("waiting")
    {
        FailoverResolution::Waiting { task, .. } => task,
        other => panic!("expected waiting, got {other:?}"),
    };
    assert_eq!(waiting.status, TaskStatus::WaitingForQuota);
    let wait_version = waiting.version;

    // Reopen: recovery preserves waiting_for_quota with reason/reset/version.
    drop(orch);
    let mut orch = open_orch(&path, &clock);
    let mut receiver = AppliedReceiver::new();
    let report = orch
        .recover(
            PROJECT,
            &mut receiver,
            &std::collections::HashMap::new(),
            None,
            &clock,
            &redactor,
        )
        .expect("recover waiting");
    assert!(report.resumed.is_empty());
    assert!(report.blocked.iter().any(|entry| {
        entry.task_id == "task-1"
            && entry.status == TaskStatus::WaitingForQuota
            && entry.reason == "waiting_quota"
    }));
    let preserved = orch.database().get_task(PROJECT, "task-1").unwrap();
    assert_eq!(preserved.version, wait_version);
    assert_eq!(preserved.next_eligible_at, Some(NOW + 30));
    assert_eq!(preserved.wait_reason.as_deref(), Some("quota"));

    // Early resume is refused without mutation.
    let authority = AuthorityStores {
        approvals: approvals.as_ref(),
        broker: &broker,
    };
    let clear_refs = TaskAuthorityRefs::default();

    assert_eq!(
        error_label(orch.resume_quota_wait(
            resume_draft(
                wait_version,
                &clear_refs,
                Some(&authority),
                &candidates,
                &requirements
            ),
            &clock,
            &redactor,
        )),
        "quota_wait_not_due"
    );
    assert_eq!(
        orch.database().get_task(PROJECT, "task-1").unwrap().status,
        TaskStatus::WaitingForQuota
    );

    // Due but quota still exhausted: refused and still waiting.
    clock.advance(30);
    assert_eq!(
        error_label(orch.resume_quota_wait(
            resume_draft(
                wait_version,
                &clear_refs,
                Some(&authority),
                &candidates,
                &requirements
            ),
            &clock,
            &redactor,
        )),
        "quota_still_exhausted"
    );
    let still = orch.database().get_task(PROJECT, "task-1").unwrap();
    assert_eq!(still.status, TaskStatus::WaitingForQuota);
    assert_eq!(still.version, wait_version);

    // Fresh quota makes the route eligible, but revoked authority still blocks.
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "openai",
        100,
        10,
        None,
    );
    let revoked_refs = TaskAuthorityRefs {
        grant_ids: vec!["g-1".into()],
        ..TaskAuthorityRefs::default()
    };
    broker.revoke_grant("g-1").unwrap();
    assert_eq!(
        error_label(orch.resume_quota_wait(
            resume_draft(
                wait_version,
                &revoked_refs,
                Some(&authority),
                &candidates,
                &requirements
            ),
            &clock,
            &redactor,
        )),
        "grant_revoked"
    );
    let missing_store = TaskAuthorityRefs {
        grant_ids: vec!["g-1".into()],
        ..TaskAuthorityRefs::default()
    };
    assert_eq!(
        error_label(orch.resume_quota_wait(
            resume_draft(
                wait_version,
                &missing_store,
                None,
                &candidates,
                &requirements
            ),
            &clock,
            &redactor,
        )),
        "authority_missing"
    );
    broker.lock_vault();
    let credential_refs = TaskAuthorityRefs {
        credential_id: Some("cred-active".into()),
        ..TaskAuthorityRefs::default()
    };
    assert_eq!(
        error_label(orch.resume_quota_wait(
            resume_draft(
                wait_version,
                &credential_refs,
                Some(&authority),
                &candidates,
                &requirements
            ),
            &clock,
            &redactor,
        )),
        "credential_locked"
    );
    let still = orch.database().get_task(PROJECT, "task-1").unwrap();
    assert_eq!(still.status, TaskStatus::WaitingForQuota);
    assert_eq!(still.version, wait_version);

    // Active stop blocks resume; explicit resume after release clears the halt.
    orch.activate_emergency_stop("owner", None, &clock)
        .expect("activate stop");
    assert_eq!(
        error_label(orch.resume_quota_wait(
            resume_draft(
                wait_version,
                &clear_refs,
                Some(&authority),
                &candidates,
                &requirements
            ),
            &clock,
            &redactor,
        )),
        "emergency_stop_active"
    );
    assert_eq!(
        orch.database().get_task(PROJECT, "task-1").unwrap().status,
        TaskStatus::WaitingForQuota
    );
    let stop_state = orch.emergency_stop_state().unwrap();
    orch.release_emergency_stop("owner", stop_state.version, &[], None, &clock)
        .expect("release stop");
    assert_eq!(
        orch.emergency_stop_task_gate(PROJECT, "task-1").unwrap(),
        Some("emergency_stop_not_released")
    );

    // Clear authority and fresh quota resume to queued.
    let resumed = orch
        .resume_quota_wait(
            resume_draft(
                wait_version,
                &clear_refs,
                Some(&authority),
                &candidates,
                &requirements,
            ),
            &clock,
            &redactor,
        )
        .expect("resume");
    assert_eq!(resumed.status, TaskStatus::Queued);
    assert_eq!(resumed.wait_reason, None);
    assert_eq!(resumed.next_eligible_at, None);
    assert_eq!(resumed.version, wait_version + 1);
    assert!(
        orch.database()
            .get_lease(PROJECT, "task-1")
            .unwrap()
            .is_none()
    );
    assert!(
        orch.emergency_stop_task_gate(PROJECT, "task-1")
            .unwrap()
            .is_none()
    );
    let queued_version = resumed.version;
    assert_eq!(
        error_label(orch.resume_quota_wait(
            resume_draft(
                queued_version,
                &clear_refs,
                Some(&authority),
                &candidates,
                &requirements
            ),
            &clock,
            &redactor,
        )),
        "quota_wait_state"
    );
    assert_eq!(
        orch.database().get_task(PROJECT, "task-1").unwrap().version,
        queued_version
    );

    // A waiting_for_quota task without a retained checkpoint fails closed.
    let dir2 = tempfile::tempdir().unwrap();
    let path2 = dir2.path().join("no-checkpoint.sqlite");
    let clock2 = FixedClock::new(NOW);
    let mut orch2 = open_orch(&path2, &clock2);
    let claimed2 = create_and_claim(&mut orch2, &clock2, "task-no-checkpoint");
    let waiting_no_checkpoint = orch2
        .wait_for_quota(
            impkeeper_orchestrator::QuotaWaitDraft {
                project_id: PROJECT,
                task_id: "task-no-checkpoint",
                expected_version: claimed2.task.version,
                reason: WaitReason::Quota,
                resume_policy: ResumePolicy::Manual,
                next_eligible_at: None,
                wait_source: "manual",
            },
            &clock2,
            &redactor,
        )
        .expect("manual wait without checkpoint");
    let label = error_label(orch2.resume_quota_wait(
        QuotaResumeDraft {
            project_id: PROJECT,
            task_id: "task-no-checkpoint",
            expected_task_version: waiting_no_checkpoint.version,
            authority: None,
            authority_refs: &TaskAuthorityRefs::default(),
            candidates: &[],
            requirements: &requirements,
        },
        &clock2,
        &redactor,
    ));
    assert_eq!(label, "missing_checkpoint");
    assert_eq!(
        orch2
            .database()
            .get_task(PROJECT, "task-no-checkpoint")
            .unwrap()
            .status,
        TaskStatus::WaitingForQuota
    );
}

#[test]
fn new_failover_gates_fail_closed_on_schema_fourteen_then_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let path: PathBuf = dir.path().join("legacy.sqlite");
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 14) {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    raw.execute_batch(
        "INSERT INTO tasks (task_id, project_id, status, step, version, wait_reason, updated_at, resume_policy, attempt, lease_epoch)
         VALUES ('legacy-task', 'project', 'queued', 0, 1, NULL, 100, 'auto', 1, 0);
         INSERT INTO task_attempts (attempt_id, project_id, task_id, attempt_number, mode, settings_json, created_at, ended_at)
         VALUES ('legacy-task-a1', 'project', 'legacy-task', 1, 'initial', '{}', 100, NULL);",
    )
    .unwrap();
    drop(raw);

    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let legacy_db = Database::open(&path).unwrap();
    assert_eq!(legacy_db.schema_version().unwrap(), 14);
    let candidates = [candidate(ProviderKind::OpenAi, "acct-a", "gpt")];
    let requirements = RouteRequirements::default();
    let lines = [line("openai", 1)];
    let decision = impkeeper_orchestrator::FailoverDecisionDraft {
        project_id: PROJECT,
        task_id: "legacy-task",
        failure_class: FailureClass::Quota,
        route_mode: impkeeper_orchestrator::RouteMode::Automatic,
        policy: impkeeper_orchestrator::ProjectPolicy::Standard,
        selected_provider: None,
        selected_model: None,
        selected_effort: None,
        threshold_stage: impkeeper_orchestrator::ThresholdStage::Normal,
        paid_fallback_authorized: false,
        paid_fallback_billed: false,
        exclusions: &[],
        note: "legacy refusal",
    };
    let mut legacy = Orchestrator::from_database(legacy_db);
    let label = error_label(legacy.admit_provider_request(
        ProviderRequestDraft {
            project_id: PROJECT,
            task_id: "legacy-task",
            expected_task_version: 1,
            proof: LeaseProof {
                owner: "worker",
                lease_epoch: 1,
            },
            reservation_id: "legacy-res",
            lines: &lines,
            candidates: &candidates,
            requirements: &requirements,
        },
        None,
        &TaskAuthorityRefs::default(),
        &clock,
    ));
    assert_eq!(label, "invalid_input");
    assert_eq!(
        error_label(legacy.handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "legacy-task",
                expected_task_version: 1,
                failure: ProviderFailureInput::Normalized(ErrorKind::ServerError),
                breaker_key: "breaker",
                breaker_failure_threshold: 2,
                breaker_open_duration_s: 60,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &BackoffPolicy::default(),
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &candidates,
                requirements: &requirements,
                handover: None,
                decision_note: "legacy refusal",
                authority: None,
                authority_refs: &TaskAuthorityRefs::default(),
            },
            &clock,
            &mut DeterministicRandom::new(1),
            &redactor,
        )),
        "invalid_input"
    );
    assert_eq!(
        error_label(legacy.resume_quota_wait(
            QuotaResumeDraft {
                project_id: PROJECT,
                task_id: "legacy-task",
                expected_task_version: 1,
                authority: None,
                authority_refs: &TaskAuthorityRefs::default(),
                candidates: &candidates,
                requirements: &requirements,
            },
            &clock,
            &redactor,
        )),
        "invalid_input"
    );
    assert_eq!(
        storage_label(legacy.database_mut().apply_failover(
            FailoverApplyDraft {
                project_id: PROJECT,
                task_id: "legacy-task",
                expected_task_version: 1,
                decision,
                action: FailoverActionDraft::RecordOnly,
            },
            &clock,
            &redactor,
        )),
        "quota_failover_schema"
    );
    assert_eq!(
        error_label(legacy.complete_provider_request(PROJECT, "legacy-res", &[1], &clock)),
        "invalid_input"
    );
    assert_eq!(
        storage_label(legacy.database().ensure_quota_failover_schema()),
        "quota_failover_schema"
    );
    assert_eq!(
        storage_label(legacy.database().read_breaker_state(PROJECT, "breaker")),
        "quota_failover_schema"
    );
    assert_eq!(
        storage_label(
            legacy
                .database()
                .has_unreconciled_journal(PROJECT, "legacy-task")
        ),
        "quota_failover_schema"
    );
    drop(legacy);

    // Upgrade appends migration 15 without backfilling quota/failover rows.
    let mut upgraded = open_orch(&path, &clock);
    assert_eq!(
        upgraded.database().schema_version().unwrap(),
        i64::from(DB_SCHEMA_VERSION)
    );
    assert!(
        upgraded
            .list_failover_decisions(PROJECT, "legacy-task")
            .is_ok()
    );
    assert!(upgraded.list_breaker_records(PROJECT).unwrap().is_empty());
    let claimed = upgraded
        .claim_next(PROJECT, "worker", 600, &clock, &redactor)
        .expect("claim legacy task")
        .expect("claimed");
    let label = error_label(upgraded.admit_provider_request(
        ProviderRequestDraft {
            project_id: PROJECT,
            task_id: "legacy-task",
            expected_task_version: claimed.task.version,
            proof: LeaseProof {
                owner: &claimed.lease.owner,
                lease_epoch: claimed.lease.lease_epoch,
            },
            reservation_id: "post-upgrade-res",
            lines: &lines,
            candidates: &candidates,
            requirements: &requirements,
        },
        None,
        &TaskAuthorityRefs::default(),
        &clock,
    ));
    assert_eq!(label, "quota_limit_missing");
}

#[test]
fn failover_application_rejects_identity_selection_and_canary_selection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("apply-validation.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);
    create_and_claim(&mut orch, &clock, "task-1");
    let entries = [ContextEntryDraft {
        kind: "goal",
        content: "fail over",
    }];
    let snapshot = orch
        .record_context_snapshot(
            ContextSnapshotDraft {
                project_id: PROJECT,
                task_id: "task-1",
                entries: &entries,
                loss_notes: &[],
            },
            &clock,
            &redactor,
        )
        .unwrap();
    let stop_version = task_version(&orch, "task-1");
    let stopped = orch
        .stop(
            PROJECT,
            "task-1",
            stop_version,
            Some(&CheckpointDraft::minimal(2, "failover", "continue")),
            &clock,
            &redactor,
        )
        .unwrap();
    let checkpoint_version = orch
        .database()
        .latest_checkpoint_version(PROJECT, "task-1")
        .unwrap()
        .unwrap()
        .version;
    let baseline_events = events(&orch, "task-1").len();
    let baseline_attempts = orch
        .database()
        .list_attempts(PROJECT, "task-1")
        .unwrap()
        .len();
    let assert_unchanged = |orch: &Orchestrator| {
        assert_eq!(
            orch.database().get_task(PROJECT, "task-1").unwrap().status,
            TaskStatus::Stopped
        );
        assert_eq!(
            orch.database().get_task(PROJECT, "task-1").unwrap().version,
            stopped.version
        );
        assert_eq!(events(orch, "task-1").len(), baseline_events);
        assert_eq!(
            orch.database()
                .list_attempts(PROJECT, "task-1")
                .unwrap()
                .len(),
            baseline_attempts
        );
        assert!(
            orch.list_failover_decisions(PROJECT, "task-1")
                .unwrap()
                .is_empty()
        );
        assert!(orch.list_handovers(PROJECT, "task-1").unwrap().is_empty());
    };

    let identity = storage_label(orch.database_mut().apply_failover(
        FailoverApplyDraft {
            project_id: PROJECT,
            task_id: "task-1",
            expected_task_version: stopped.version,
            decision: decision_draft(
                OTHER,
                "other-task",
                Some("anthropic"),
                Some("claude"),
                "wrong identity",
            ),
            action: FailoverActionDraft::RecordOnly,
        },
        &clock,
        &redactor,
    ));
    assert_eq!(identity, "failover_identity");
    assert_unchanged(&orch);

    let handover_bad_target = FailoverHandoverDraft {
        source_provider: "openai",
        source_model: "gpt",
        target_provider: "openai",
        target_model: "gpt",
        source_session: "session-a",
        target_session: "session-b",
        checkpoint_version,
        context_version: snapshot.version,
        target_context_tokens: Some(10_000),
        actor: "owner",
        note: "route failover",
        build: None,
    };
    let mismatch = storage_label(orch.database_mut().apply_failover(
        FailoverApplyDraft {
            project_id: PROJECT,
            task_id: "task-1",
            expected_task_version: stopped.version,
            decision: decision_draft(
                PROJECT,
                "task-1",
                Some("anthropic"),
                Some("claude"),
                "route failover",
            ),
            action: FailoverActionDraft::Handover(FailoverHandoverDraft {
                target_provider: "openai",
                target_model: "gpt",
                ..handover_bad_target.clone()
            }),
        },
        &clock,
        &redactor,
    ));
    assert_eq!(mismatch, "failover_handover_mismatch");
    assert_unchanged(&orch);

    let no_selection = storage_label(orch.database_mut().apply_failover(
        FailoverApplyDraft {
            project_id: PROJECT,
            task_id: "task-1",
            expected_task_version: stopped.version,
            decision: decision_draft(PROJECT, "task-1", None, None, "no route"),
            action: FailoverActionDraft::Handover(FailoverHandoverDraft {
                target_provider: "anthropic",
                target_model: "claude",
                ..handover_bad_target
            }),
        },
        &clock,
        &redactor,
    ));
    assert_eq!(no_selection, "failover_handover_mismatch");
    assert_unchanged(&orch);

    let canary_redactor = Redactor::new([CANARY]).unwrap();
    let canary_selection = storage_label(orch.database_mut().apply_failover(
        FailoverApplyDraft {
            project_id: PROJECT,
            task_id: "task-1",
            expected_task_version: stopped.version,
            decision: decision_draft(
                PROJECT,
                "task-1",
                Some(CANARY),
                Some("claude"),
                "route failover",
            ),
            action: FailoverActionDraft::RecordOnly,
        },
        &clock,
        &canary_redactor,
    ));
    assert_eq!(canary_selection, "failover_redaction");
    assert_unchanged(&orch);
    assert!(!db_contains(&path, CANARY));
}

#[test]
fn failover_handler_covers_unreleased_halt_journal_states_and_wait_rollback() {
    let requirements = RouteRequirements::default();
    let policy = BackoffPolicy::default();
    let redactor = Redactor::empty();

    // An unreleased halt blocks admission, failure handling and direct apply.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("halt.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&path, &clock);
    let claimed = create_and_claim(&mut orch, &clock, "task-1");
    orch.activate_emergency_stop("owner", None, &clock)
        .expect("activate stop");
    let stop_state = orch.emergency_stop_state().unwrap();
    orch.release_emergency_stop("owner", stop_state.version, &[], None, &clock)
        .expect("release stop with empty selection");
    let baseline_events = events(&orch, "task-1").len();
    let candidates = [candidate(ProviderKind::OpenAi, "acct-a", "gpt")];
    let lines = [line("openai", 1)];
    assert_eq!(
        error_label(orch.admit_provider_request(
            ProviderRequestDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: claimed.task.version,
                proof: LeaseProof {
                    owner: &claimed.lease.owner,
                    lease_epoch: claimed.lease.lease_epoch,
                },
                reservation_id: "halt-res",
                lines: &lines,
                candidates: &candidates,
                requirements: &requirements,
            },
            None,
            &TaskAuthorityRefs::default(),
            &clock,
        )),
        "emergency_stop_not_released"
    );
    let mut random = DeterministicRandom::new(3);
    assert_eq!(
        error_label(orch.handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: claimed.task.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::ServerError),
                breaker_key: &route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt"),
                breaker_failure_threshold: 3,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &candidates,
                requirements: &requirements,
                handover: None,
                decision_note: "halted failover",
                authority: None,
                authority_refs: &TaskAuthorityRefs::default(),
            },
            &clock,
            &mut random,
            &redactor,
        )),
        "emergency_stop_not_released"
    );
    let apply_label = storage_label(orch.database_mut().apply_failover(
        FailoverApplyDraft {
            project_id: PROJECT,
            task_id: "task-1",
            expected_task_version: claimed.task.version,
            decision: decision_draft(PROJECT, "task-1", None, None, "halted failover"),
            action: FailoverActionDraft::RecordOnly,
        },
        &clock,
        &redactor,
    ));
    assert_eq!(apply_label, "emergency_stop_not_released");
    assert_eq!(events(&orch, "task-1").len(), baseline_events);
    assert!(
        orch.list_failover_decisions(PROJECT, "task-1")
            .unwrap()
            .is_empty()
    );
    let halted = orch.database().get_task(PROJECT, "task-1").unwrap();
    assert_eq!(halted.status, TaskStatus::Running);
    assert_eq!(halted.version, claimed.task.version);

    // Prepared, dispatched and uncertain journal effects block; rejected and
    // compensated effects pass through without replay.
    let dir2 = tempfile::tempdir().unwrap();
    let path2 = dir2.path().join("journal.sqlite");
    let clock2 = FixedClock::new(NOW);
    let mut orch = open_orch(&path2, &clock2);

    let claimed = create_and_claim(&mut orch, &clock2, "task-prepared");
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-prepared",
                idem_key: "idem-prep",
                effect_id: "effect-prep",
                payload: &json!({"step": "prepared"}),
            },
            &clock2,
            &redactor,
        )
        .unwrap();
    let prep_events = events(&orch, "task-prepared").len();
    let mut random = DeterministicRandom::new(4);
    assert_eq!(
        error_label(orch.handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "task-prepared",
                expected_task_version: claimed.task.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::AuthRevoked),
                breaker_key: "breaker-journal",
                breaker_failure_threshold: 3,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &[],
                requirements: &requirements,
                handover: None,
                decision_note: "prepared blocked",
                authority: None,
                authority_refs: &TaskAuthorityRefs::default(),
            },
            &clock2,
            &mut random,
            &redactor,
        )),
        "reconciliation_required"
    );
    assert_eq!(events(&orch, "task-prepared").len(), prep_events);
    assert!(
        orch.list_failover_decisions(PROJECT, "task-prepared")
            .unwrap()
            .is_empty()
    );

    let claimed = create_and_claim(&mut orch, &clock2, "task-uncertain");
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-uncertain",
                idem_key: "idem-unc",
                effect_id: "effect-unc",
                payload: &json!({"step": "uncertain"}),
            },
            &clock2,
            &redactor,
        )
        .unwrap();
    orch.database_mut()
        .try_mark_dispatched("idem-unc", &clock2, &redactor)
        .unwrap();
    orch.database_mut()
        .mark_effect_uncertain("idem-unc", "readback pending", &clock2, &redactor)
        .unwrap();
    let uncertain_task_version = task_version(&orch, "task-uncertain");
    assert_eq!(
        error_label(orch.handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "task-uncertain",
                expected_task_version: uncertain_task_version,
                failure: ProviderFailureInput::Normalized(ErrorKind::AuthRevoked),
                breaker_key: "breaker-journal",
                breaker_failure_threshold: 3,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &[],
                requirements: &requirements,
                handover: None,
                decision_note: "uncertain blocked",
                authority: None,
                authority_refs: &TaskAuthorityRefs::default(),
            },
            &clock2,
            &mut random,
            &redactor,
        )),
        "reconciliation_required"
    );
    let _ = claimed;

    let claimed = create_and_claim(&mut orch, &clock2, "task-rejected");
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-rejected",
                idem_key: "idem-rej",
                effect_id: "effect-rej",
                payload: &json!({"step": "rejected"}),
            },
            &clock2,
            &redactor,
        )
        .unwrap();
    orch.database_mut()
        .reject_effect("idem-rej", "not dispatched", &clock2, &redactor)
        .unwrap();
    let rejected_resolution = orch
        .handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "task-rejected",
                expected_task_version: claimed.task.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::AuthRevoked),
                breaker_key: "breaker-journal",
                breaker_failure_threshold: 3,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &[],
                requirements: &requirements,
                handover: None,
                decision_note: "rejected passes",
                authority: None,
                authority_refs: &TaskAuthorityRefs::default(),
            },
            &clock2,
            &mut random,
            &redactor,
        )
        .expect("rejected journal does not block");
    assert!(matches!(
        rejected_resolution,
        FailoverResolution::Recorded(_)
    ));
    assert_eq!(
        orch.list_failover_decisions(PROJECT, "task-rejected")
            .unwrap()
            .len(),
        1
    );

    let claimed = create_and_claim(&mut orch, &clock2, "task-compensated");
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-compensated",
                idem_key: "idem-comp",
                effect_id: "effect-comp",
                payload: &json!({"step": "compensated"}),
            },
            &clock2,
            &redactor,
        )
        .unwrap();
    let raw = Connection::open(&path2).unwrap();
    raw.execute(
        "UPDATE journal SET state = 'compensated'
         WHERE project_id = ?1 AND task_id = 'task-compensated' AND idem_key = 'idem-comp'",
        rusqlite::params![PROJECT],
    )
    .unwrap();
    drop(raw);
    let compensated_resolution = orch
        .handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "task-compensated",
                expected_task_version: claimed.task.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::AuthRevoked),
                breaker_key: "breaker-journal",
                breaker_failure_threshold: 3,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &[],
                requirements: &requirements,
                handover: None,
                decision_note: "compensated passes",
                authority: None,
                authority_refs: &TaskAuthorityRefs::default(),
            },
            &clock2,
            &mut random,
            &redactor,
        )
        .expect("compensated journal does not block");
    assert!(matches!(
        compensated_resolution,
        FailoverResolution::Recorded(_)
    ));

    // A late SQLite failure rolls the decision, wait, lease and events back.
    let dir3 = tempfile::tempdir().unwrap();
    let path3 = dir3.path().join("wait-rollback.sqlite");
    let clock3 = FixedClock::new(NOW);
    let mut orch = open_orch(&path3, &clock3);
    create_and_claim(&mut orch, &clock3, "task-wait");
    orch.checkpoint(
        PROJECT,
        "task-wait",
        &CheckpointDraft::minimal(1, "goal", "next"),
        &clock3,
        &redactor,
    )
    .unwrap();
    record_snapshot(
        &mut orch,
        &clock3,
        LimitScope::Provider,
        "openai",
        100,
        100,
        Some(NOW + 30),
    );
    let wait_version_before = task_version(&orch, "task-wait");
    let events_before = events(&orch, "task-wait").len();
    let raw = Connection::open(&path3).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER fail_wait_update BEFORE UPDATE ON tasks
         WHEN NEW.status = 'waiting_for_quota'
         BEGIN SELECT RAISE(ABORT, 'late wait failure'); END;",
    )
    .unwrap();
    drop(raw);
    let candidates = [candidate(ProviderKind::OpenAi, "acct-a", "gpt")];
    let rollback_result = orch.handle_provider_failure(
        ProviderFailureDraft {
            project_id: PROJECT,
            task_id: "task-wait",
            expected_task_version: wait_version_before,
            failure: ProviderFailureInput::Normalized(ErrorKind::QuotaExhausted),
            breaker_key: &route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt"),
            breaker_failure_threshold: 3,
            breaker_open_duration_s: 600,
            quota_reset_at: Some(NOW + 30),
            wait_attempt: 0,
            wait_policy: &policy,
            wait_limit_seconds: 3_600,
            wait_resume_policy: ResumePolicy::Auto,
            candidates: &candidates,
            requirements: &requirements,
            handover: None,
            decision_note: "wait rollback",
            authority: None,
            authority_refs: &TaskAuthorityRefs::default(),
        },
        &clock3,
        &mut random,
        &redactor,
    );
    assert!(rollback_result.is_err());
    let task = orch.database().get_task(PROJECT, "task-wait").unwrap();
    assert_eq!(task.status, TaskStatus::Running);
    assert_eq!(task.version, wait_version_before);
    assert_eq!(events(&orch, "task-wait").len(), events_before);
    assert!(
        orch.list_failover_decisions(PROJECT, "task-wait")
            .unwrap()
            .is_empty()
    );
    assert!(
        orch.database()
            .get_lease(PROJECT, "task-wait")
            .unwrap()
            .is_some()
    );
}

#[test]
fn durable_overlay_reads_latest_snapshot_and_breaker_beyond_capped_listing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("overlay.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&path, &clock);
    let claimed = create_and_claim(&mut orch, &clock, "task-1");
    for _ in 0..259 {
        record_snapshot(
            &mut orch,
            &clock,
            LimitScope::Provider,
            "openai",
            100,
            0,
            None,
        );
    }
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "openai",
        100,
        90,
        None,
    );
    let candidates = [candidate(ProviderKind::OpenAi, "acct-a", "gpt")];
    let requirements = RouteRequirements::default();
    let lines = [line("openai", 1)];
    let label = error_label(orch.admit_provider_request(
        ProviderRequestDraft {
            project_id: PROJECT,
            task_id: "task-1",
            expected_task_version: claimed.task.version,
            proof: LeaseProof {
                owner: &claimed.lease.owner,
                lease_epoch: claimed.lease.lease_epoch,
            },
            reservation_id: "latest-res",
            lines: &lines,
            candidates: &candidates,
            requirements: &requirements,
        },
        None,
        &TaskAuthorityRefs::default(),
        &clock,
    ));
    assert_eq!(label, "new_work_moved");
    let capped = orch.database().list_quota_snapshots(PROJECT).unwrap();
    assert_eq!(capped.len(), 256);
    assert!(capped.iter().all(|snapshot| snapshot.used_value == Some(0)));

    let claimed2 = create_and_claim(&mut orch, &clock, "task-2");
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "openai",
        100,
        0,
        None,
    );
    record_snapshot(
        &mut orch,
        &clock,
        LimitScope::Provider,
        "anthropic",
        100,
        0,
        None,
    );
    for index in 0..260 {
        let key = format!("aaa-{index:03}");
        orch.database_mut()
            .record_breaker_failure(PROJECT, &key, FailureClass::Outage, 1, 600, &clock)
            .unwrap();
    }
    let target_key = route_breaker_key(ProviderKind::OpenAi, "acct-z", "gpt");
    orch.database_mut()
        .record_breaker_failure(PROJECT, &target_key, FailureClass::Outage, 1, 600, &clock)
        .unwrap();
    let listed = orch.database().list_breaker_records(PROJECT).unwrap();
    assert_eq!(listed.len(), 256);
    assert!(!listed.iter().any(|record| record.breaker_key == target_key));

    let candidates = [
        candidate(ProviderKind::OpenAi, "acct-z", "gpt"),
        candidate(ProviderKind::Anthropic, "acct-b", "claude"),
    ];
    let lines = [line("anthropic", 1)];
    let admission = orch
        .admit_provider_request(
            ProviderRequestDraft {
                project_id: PROJECT,
                task_id: "task-2",
                expected_task_version: claimed2.task.version,
                proof: LeaseProof {
                    owner: &claimed2.lease.owner,
                    lease_epoch: claimed2.lease.lease_epoch,
                },
                reservation_id: "breaker-res",
                lines: &lines,
                candidates: &candidates,
                requirements: &requirements,
            },
            None,
            &TaskAuthorityRefs::default(),
            &clock,
        )
        .expect("anthropic selected");
    assert_eq!(admission.route.provider, ProviderKind::Anthropic);
    let openai_evaluation = admission
        .decision
        .evaluations
        .iter()
        .find(|evaluation| evaluation.provider == ProviderKind::OpenAi)
        .unwrap();
    assert!(!openai_evaluation.eligible);
    assert!(
        openai_evaluation
            .reasons
            .iter()
            .any(|reason| reason == "breaker_open")
    );
}
