use std::cell::Cell;
mod support;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Instant;

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::event::EventType;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_orchestrator::delegation::{
    Assignment, Budget as DelegationBudget, Claim, DelegationAuthority, DelegationPool,
    DurableAssignment, DurableError,
};
use impkeeper_orchestrator::{
    AuthorityStores, CheckpointDraft, ContextEntryDraft, ContextSnapshotDraft, FinishRequest,
    HandoverDraft, HandoverKind, LinkedCheckpointRequest, Orchestrator, RecoveryAuthority,
    StepKind, StepOutcomeInput, StrategyChangeRequest, TaskAuthorityRefs, TaskRevalidation,
};
use impkeeper_security::approvals::{ApprovalScope, ApprovalStatus, ApprovalStore};
use impkeeper_security::audit::AuditLog;
use impkeeper_security::broker::{Broker, Grant, TargetRule};
use impkeeper_security::policy::RiskTier;
use impkeeper_security::vault::{KdfParams, UnlockMode, Vault};
use impkeeper_storage::{
    Database, DelegationFence, EffectReceiver, FinishOutcome, LeaseProof, MIGRATIONS, NewEffect,
    ReadBack, ReceiverError, ReplayOutcome, StorageError, WaitRequest, protected_context_floor,
};
use rusqlite::Connection;
use serde_json::{Value, json};

const PROJECT: &str = "project";
const OTHER: &str = "other-project";
const NOW: i64 = 1_767_225_600;
const CANARY: &str = "fixture-handover-canary-wp05";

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

fn create_task(orch: &mut Orchestrator, clock: &FixedClock, task: &str) {
    orch.database_mut()
        .create_task(PROJECT, task, clock, &Redactor::empty())
        .expect("create task");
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

fn grant(
    id: &str,
    task_id: Option<&str>,
    created_at: i64,
    expires_at: Option<i64>,
    one_time: bool,
) -> Grant {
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
        expires_at,
        one_time,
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

fn base_draft<'a>(
    task_id: &'a str,
    expected_task_version: u32,
    checkpoint_version: u32,
    context_version: u32,
    capacity: Option<u64>,
) -> HandoverDraft<'a> {
    HandoverDraft {
        project_id: PROJECT,
        task_id,
        expected_task_version,
        kind: "provider_change",
        source_provider: "openai",
        source_model: "src-model",
        target_provider: "anthropic",
        target_model: "dst-model",
        source_session: "host-session-a",
        target_session: "host-session-b",
        checkpoint_version,
        context_version,
        target_context_tokens: capacity,
        actor: "owner",
        note: "rotate provider",
    }
}

fn record_default_snapshot(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    redactor: &dyn PayloadRedactor,
    task_id: &str,
) -> impkeeper_storage::TaskContextSnapshot {
    let entries = [
        ContextEntryDraft {
            kind: "goal",
            content: "continue the fixture task",
        },
        ContextEntryDraft {
            kind: "progress",
            content: "checkpoint retained",
        },
    ];
    let loss_notes = ["provider-native reasoning summary omitted"];
    orch.record_context_snapshot(
        ContextSnapshotDraft {
            project_id: PROJECT,
            task_id,
            entries: &entries,
            loss_notes: &loss_notes,
        },
        clock,
        redactor,
    )
    .expect("record context snapshot")
}

fn pause_with_checkpoint(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    redactor: &dyn PayloadRedactor,
    task_id: &str,
) -> u32 {
    let version = orch
        .database()
        .get_task(PROJECT, task_id)
        .expect("task")
        .version;
    orch.pause(
        PROJECT,
        task_id,
        version,
        &CheckpointDraft::minimal(1, "handover goal", "continue via target"),
        clock,
        redactor,
    )
    .expect("pause");
    orch.database()
        .latest_checkpoint_version(PROJECT, task_id)
        .expect("checkpoint")
        .expect("latest checkpoint")
        .version
}

fn replay_event_count(orch: &Orchestrator, task_id: &str) -> usize {
    match orch
        .database()
        .replay(PROJECT, task_id, None)
        .expect("replay")
    {
        ReplayOutcome::Events(page) => page.events.len(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

#[test]
fn handover_preserves_evidence_and_reconciles_single_effect() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("handover.sqlite");
    let clock = FixedClock::new(NOW);
    let clock_arc = Arc::new(FixedClock::new(NOW));
    let redactor = Redactor::empty();
    let canary_redactor = Redactor::new([CANARY]).expect("redactor");
    let (approvals, broker) = build_stores(dir.path(), &clock_arc);
    broker
        .store_grant(grant("g-live", None, NOW, None, false))
        .expect("store grant");
    let pending_scope = task_scope("task-1");
    let pending_id = approvals
        .submit(pending_scope.clone(), None, false)
        .expect("pending approval");

    let mut orch = open_orch(&path, &clock);
    create_task(&mut orch, &clock, "task-1");
    let claim = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    orch.database_mut()
        .start_delegation(fence, "slot-1", true, &clock)
        .expect("start delegation");
    orch.database_mut()
        .settle_verified_delegation(
            fence,
            "slot-1",
            &[NonZeroU32::new(41).expect("receipt")],
            &clock,
        )
        .expect("settle verified");
    let linked_draft = CheckpointDraft::minimal(1, "handover goal", "continue");
    let first_checkpoint = orch
        .checkpoint_with_evidence(
            LinkedCheckpointRequest {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: claim.task.version,
                draft: &linked_draft,
                slots: &["slot-1"],
            },
            &clock,
            &redactor,
        )
        .expect("checkpoint with evidence");
    assert_eq!(first_checkpoint.version, 1);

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
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-1",
                idem_key: "idem-unc",
                effect_id: "effect-unc",
                payload: &json!({"step": "uncertain"}),
            },
            &clock,
            &redactor,
        )
        .expect("prepare uncertain");
    orch.database_mut()
        .try_mark_dispatched("idem-unc", &clock, &redactor)
        .expect("dispatch uncertain");

    let entries = [
        ContextEntryDraft {
            kind: "goal",
            content: &format!("goal secret {CANARY}"),
        },
        ContextEntryDraft {
            kind: "progress",
            content: "step one done",
        },
    ];
    let loss_note = format!("provider cache canary {CANARY} dropped");
    let loss_notes = [loss_note.as_str()];
    let snapshot = orch
        .record_context_snapshot(
            ContextSnapshotDraft {
                project_id: PROJECT,
                task_id: "task-1",
                entries: &entries,
                loss_notes: &loss_notes,
            },
            &clock,
            &canary_redactor,
        )
        .expect("record snapshot");
    assert_eq!(snapshot.version, 1);
    assert!(!snapshot.entries[0].content.contains(CANARY));
    assert!(snapshot.entries[0].content.contains("[REDACTED]"));
    assert!(!snapshot.loss_notes[0].contains(CANARY));

    let latest_checkpoint = pause_with_checkpoint(&mut orch, &clock, &redactor, "task-1");
    assert_eq!(latest_checkpoint, 2);
    let task_before = orch.database().get_task(PROJECT, "task-1").expect("task");
    assert_eq!(task_before.status, TaskStatus::Paused);

    let checkpoints_before = orch
        .database()
        .list_checkpoint_history(PROJECT, "task-1")
        .expect("checkpoints");
    let attempts_before = orch
        .database()
        .list_attempts(PROJECT, "task-1")
        .expect("attempts");
    assert_eq!(attempts_before.len(), 1);
    assert!(attempts_before[0].ended_at.is_none());
    let linked_before = orch
        .read_checkpoint_with_evidence(PROJECT, "task-1", 1)
        .expect("linked")
        .expect("linked checkpoint");
    assert_eq!(linked_before.links.len(), 1);
    assert_eq!(linked_before.links[0].slot, "slot-1");
    let receipts_before = orch
        .list_delegation_receipts(PROJECT, "task-1", "slot-1")
        .expect("receipts");
    assert_eq!(receipts_before.len(), 1);
    let delegations_before = format!(
        "{:?}",
        orch.list_delegations(PROJECT, "task-1", &clock)
            .expect("delegations")
    );
    let journal_conf_before = orch.database().get_journal("idem-conf").expect("journal");
    let journal_unc_before = orch.database().get_journal("idem-unc").expect("journal");
    let events_before = replay_event_count(&orch, "task-1");

    let mut draft = base_draft(
        "task-1",
        task_before.version,
        latest_checkpoint,
        snapshot.version,
        Some(100_000),
    );
    let handover_note = format!("handover canary {CANARY} note");
    draft.note = &handover_note;
    let outcome = orch
        .handover_task(draft, &clock, &canary_redactor)
        .expect("handover");
    assert_eq!(outcome.handover.handover_seq, 1);
    assert_eq!(outcome.handover.kind, HandoverKind::ProviderChange);
    assert!(!outcome.handover.note.contains(CANARY));
    assert!(outcome.handover.note.contains("[REDACTED]"));
    assert_eq!(outcome.handover.checkpoint_version, latest_checkpoint);
    assert_eq!(outcome.handover.context_version, 1);
    assert_eq!(outcome.handover.actor, "owner");
    assert_eq!(outcome.task.status, TaskStatus::Queued);
    assert_eq!(outcome.task.attempt, 2);
    assert_eq!(outcome.attempt.attempt_number, 2);
    assert_eq!(
        outcome.attempt.mode,
        impkeeper_storage::AttemptMode::Handover
    );
    assert_eq!(outcome.attempt.handover_seq, Some(1));
    assert_eq!(
        outcome.attempt.settings,
        json!({"handover_seq": 1, "checkpoint_version": latest_checkpoint, "context_version": 1})
    );

    assert_eq!(
        orch.database()
            .list_checkpoint_history(PROJECT, "task-1")
            .expect("checkpoints"),
        checkpoints_before
    );
    let linked_after = orch
        .read_checkpoint_with_evidence(PROJECT, "task-1", 1)
        .expect("linked")
        .expect("linked checkpoint");
    assert_eq!(linked_after, linked_before);
    assert_eq!(
        orch.list_delegation_receipts(PROJECT, "task-1", "slot-1")
            .expect("receipts"),
        receipts_before
    );
    assert_eq!(
        format!(
            "{:?}",
            orch.list_delegations(PROJECT, "task-1", &clock)
                .expect("delegations")
        ),
        delegations_before
    );
    assert_eq!(
        orch.database().get_journal("idem-conf").expect("journal"),
        journal_conf_before
    );
    assert_eq!(
        orch.database().get_journal("idem-unc").expect("journal"),
        journal_unc_before
    );
    let pending_after = approvals.get(&pending_id).expect("approval");
    assert_eq!(pending_after.status, ApprovalStatus::Pending);
    assert_eq!(pending_after.scope, pending_scope);
    let attempts_after = orch
        .database()
        .list_attempts(PROJECT, "task-1")
        .expect("attempts");
    assert_eq!(attempts_after.len(), 2);
    assert!(attempts_after[0].ended_at.is_some());
    assert_eq!(attempts_after[0].handover_seq, None);
    assert_eq!(attempts_after[1].mode.as_str(), "handover");
    assert_eq!(attempts_after[1].handover_seq, Some(1));
    assert!(attempts_after[1].ended_at.is_none());
    assert_eq!(replay_event_count(&orch, "task-1"), events_before + 2);
    let events = match orch
        .database()
        .replay(PROJECT, "task-1", None)
        .expect("replay")
    {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    let handover_event = events
        .iter()
        .find(|event| event.event_type == EventType::TaskHandoverRecorded)
        .expect("handover event");
    assert_eq!(
        EventType::from_str("task_handover_recorded").expect("round trip"),
        EventType::TaskHandoverRecorded
    );
    let payload_text = handover_event.payload.to_string();
    assert!(!payload_text.contains(CANARY));
    for forbidden in [
        "provider_session_id",
        "session_id",
        "cache_key",
        "reasoning_handle",
        "hidden_reasoning",
    ] {
        assert!(!payload_text.contains(forbidden), "forbidden {forbidden}");
    }
    let status_event = events
        .iter()
        .rev()
        .find(|event| {
            event.event_type == EventType::TaskStatusChanged
                && event.payload["reason"] == "handover_scheduled"
        })
        .expect("handover status event");
    assert_eq!(status_event.payload["to"], "queued");
    assert_eq!(status_event.payload["attempt"], 2);
    let listed = orch.list_handovers(PROJECT, "task-1").expect("handovers");
    assert_eq!(listed, vec![outcome.handover.clone()]);
    assert_eq!(
        orch.context_snapshot(PROJECT, "task-1", 1)
            .expect("snapshot"),
        Some(snapshot.clone())
    );

    // Reopen: task identity, attempt history, evidence, pending approval,
    // uncertain effect and canonical context survive unchanged.
    drop(orch);
    let mut orch = open_orch(&path, &clock);
    assert_eq!(
        orch.list_handovers(PROJECT, "task-1").expect("handovers"),
        vec![outcome.handover.clone()]
    );
    assert_eq!(
        orch.context_snapshot(PROJECT, "task-1", 1)
            .expect("snapshot"),
        Some(snapshot.clone())
    );
    assert_eq!(
        orch.database()
            .list_attempts(PROJECT, "task-1")
            .expect("attempts")
            .len(),
        2
    );
    assert_eq!(
        orch.database()
            .get_journal("idem-unc")
            .expect("journal")
            .state,
        impkeeper_storage::JournalState::Dispatched
    );
    assert_eq!(
        approvals.get(&pending_id).expect("approval").status,
        ApprovalStatus::Pending
    );

    let mut checks = HashMap::new();
    checks.insert("task-1".to_string(), TaskRevalidation::all_clear());
    let mut refs = HashMap::new();
    refs.insert(
        "task-1".to_string(),
        TaskAuthorityRefs {
            approval_ids: vec![pending_id.clone()],
            grant_ids: vec!["g-live".to_string()],
            credential_id: Some("cred-active".to_string()),
        },
    );
    let mut receiver = AppliedReceiver::new();
    let authority = RecoveryAuthority {
        stores: AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        },
        refs: &refs,
    };
    let blocked = orch
        .recover(
            PROJECT,
            &mut receiver,
            &checks,
            Some(&authority),
            &clock,
            &redactor,
        )
        .expect("recover pending");
    assert!(blocked.resumed.is_empty());
    assert!(
        blocked
            .blocked
            .iter()
            .any(|entry| entry.task_id == "task-1" && entry.reason == "approval_pending")
    );
    assert_eq!((receiver.dispatch.get(), receiver.read_back.get()), (0, 0));
    assert_eq!(
        orch.database()
            .get_journal("idem-unc")
            .expect("journal")
            .state,
        impkeeper_storage::JournalState::Dispatched
    );

    approvals
        .approve(&pending_id, &pending_scope, "owner", None)
        .expect("approve");
    let blocked_version = orch
        .database()
        .get_task(PROJECT, "task-1")
        .expect("task")
        .version;
    orch.resume(PROJECT, "task-1", blocked_version, &clock, &redactor)
        .expect("resume after approval");
    let recovered = orch
        .recover(
            PROJECT,
            &mut receiver,
            &checks,
            Some(&authority),
            &clock,
            &redactor,
        )
        .expect("recover clear");
    assert!(recovered.blocked.is_empty());
    assert_eq!(recovered.resumed.len(), 1);
    assert_eq!(recovered.resumed[0].task_id, "task-1");
    assert_eq!(recovered.resumed[0].reason, "queued");
    assert_eq!((receiver.dispatch.get(), receiver.read_back.get()), (0, 1));
    assert_eq!(
        orch.database()
            .get_journal("idem-unc")
            .expect("journal")
            .state,
        impkeeper_storage::JournalState::Reconciled
    );
    assert_eq!(
        orch.database()
            .get_journal("idem-conf")
            .expect("journal")
            .state,
        impkeeper_storage::JournalState::Confirmed
    );
    let approved = approvals.get(&pending_id).expect("approval");
    assert!(matches!(approved.status, ApprovalStatus::Approved { .. }));
    assert_eq!(approved.scope, pending_scope);
}

#[test]
fn ineligible_emergency_and_unreleased_tasks_refuse_handover_without_mutation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("eligibility.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);

    // Loop-escalated task: two recorded loop stops need checkpoint for resume.
    create_task(&mut orch, &clock, "loop-task");
    orch.checkpoint(
        PROJECT,
        "loop-task",
        &CheckpointDraft::minimal(1, "loop goal", "next"),
        &clock,
        &redactor,
    )
    .expect("loop checkpoint");
    let claim = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("loop claimed");
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    for (step, fingerprint) in [(1, "same-failure"), (2, "same-failure")] {
        orch.record_step_outcome(
            StepOutcomeInput {
                fence,
                kind: StepKind::Failure,
                fingerprint,
                step,
            },
            &clock,
            &redactor,
        )
        .expect("record outcome");
    }
    let blocked_version = orch
        .database()
        .get_task(PROJECT, "loop-task")
        .expect("task")
        .version;
    orch.record_strategy_change(
        StrategyChangeRequest {
            project_id: PROJECT,
            task_id: "loop-task",
            expected_task_version: blocked_version,
            attempt: 1,
            strategy: "alternative",
            note: "change strategy",
        },
        &clock,
        &redactor,
    )
    .expect("strategy change");
    let version = orch
        .database()
        .get_task(PROJECT, "loop-task")
        .expect("task")
        .version;
    orch.resume(PROJECT, "loop-task", version, &clock, &redactor)
        .expect("resume loop");
    let claim = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("loop reclaimed");
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    orch.record_step_outcome(
        StepOutcomeInput {
            fence,
            kind: StepKind::Failure,
            fingerprint: "same-failure",
            step: 3,
        },
        &clock,
        &redactor,
    )
    .expect("record outcome");
    assert_eq!(
        orch.database()
            .get_task(PROJECT, "loop-task")
            .expect("task")
            .status,
        TaskStatus::Blocked
    );
    assert_eq!(
        orch.list_loop_stops(PROJECT, "loop-task")
            .expect("stops")
            .len(),
        2
    );

    // Running, terminal and ordinary queued/blocked/waiting/retrying/reconciling.
    create_task(&mut orch, &clock, "running");
    let claimed_running = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("running claimed");
    assert_eq!(claimed_running.task.task_id, "running");
    create_task(&mut orch, &clock, "completed");
    let claimed_done = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("completed claimed");
    orch.finish(
        &FinishRequest {
            project_id: PROJECT,
            task_id: "completed",
            expected_version: claimed_done.task.version,
            proof: LeaseProof {
                owner: "worker",
                lease_epoch: claimed_done.lease.lease_epoch,
            },
            outcome: FinishOutcome::Completed,
        },
        &clock,
        &redactor,
    )
    .expect("finish completed");
    create_task(&mut orch, &clock, "queued");
    create_task(&mut orch, &clock, "blocked");
    orch.block(PROJECT, "blocked", 1, "fixture_block", &clock, &redactor)
        .expect("block");
    create_task(&mut orch, &clock, "waiting");
    orch.database_mut()
        .mark_waiting(
            &WaitRequest {
                project_id: PROJECT,
                task_id: "waiting",
                expected_version: 1,
                reason: WaitReason::Input,
                resume_policy: ResumePolicy::Auto,
                next_eligible_at: None,
            },
            &clock,
            &redactor,
        )
        .expect("waiting");
    create_task(&mut orch, &clock, "retrying");
    orch.retry_later(PROJECT, "retrying", 1, None, &clock, &redactor)
        .expect("retrying");
    create_task(&mut orch, &clock, "reconciling");
    orch.database_mut()
        .require_reconciliation(
            PROJECT,
            "reconciling",
            1,
            "reconciliation_required",
            &clock,
            &redactor,
        )
        .expect("reconciling");

    // Eligible paused task prepared for emergency-stop refusals.
    create_task(&mut orch, &clock, "eligible");
    record_default_snapshot(&mut orch, &clock, &redactor, "eligible");
    pause_with_checkpoint(&mut orch, &clock, &redactor, "eligible");

    let snapshot_state = |orch: &Orchestrator| -> String {
        let tasks = orch.database().list_tasks(PROJECT).expect("tasks");
        let mut attempts = Vec::new();
        let mut events = Vec::new();
        for task in &tasks {
            attempts.push(
                orch.database()
                    .list_attempts(PROJECT, &task.task_id)
                    .expect("attempts"),
            );
            events.push(replay_event_count(orch, &task.task_id));
        }
        format!("{tasks:?}|{attempts:?}|{events:?}")
    };
    let before = snapshot_state(&orch);

    for task_id in [
        "loop-task",
        "running",
        "completed",
        "queued",
        "blocked",
        "waiting",
        "retrying",
        "reconciling",
    ] {
        let version = orch
            .database()
            .get_task(PROJECT, task_id)
            .expect("task")
            .version;
        let draft = base_draft(task_id, version, 1, 1, Some(100_000));
        let error = orch
            .handover_task(draft, &clock, &redactor)
            .expect_err("ineligible task must refuse");
        assert_eq!(error.label(), "handover_task_state", "task {task_id}");
    }
    assert_eq!(snapshot_state(&orch), before);
    assert!(
        orch.list_handovers(PROJECT, "queued")
            .expect("list")
            .is_empty()
    );

    // Emergency stop active wins over stale version and everything else.
    orch.activate_emergency_stop("owner", None, &clock)
        .expect("activate");
    let eligible = orch.database().get_task(PROJECT, "eligible").expect("task");
    let stale = base_draft(
        "eligible",
        eligible.version.saturating_sub(1),
        1,
        1,
        Some(100_000),
    );
    assert_eq!(
        orch.handover_task(stale, &clock, &redactor)
            .expect_err("stop active")
            .label(),
        "emergency_stop_active"
    );
    assert_eq!(snapshot_state(&orch), before);
    // Release with empty selection: task stays halted and unreleased.
    orch.release_emergency_stop("owner", 1, &[], None, &clock)
        .expect("release");
    let stale = base_draft(
        "eligible",
        eligible.version.saturating_sub(1),
        1,
        1,
        Some(100_000),
    );
    assert_eq!(
        orch.handover_task(stale, &clock, &redactor)
            .expect_err("stale version before halt gate")
            .label(),
        "version_conflict"
    );
    let halted = base_draft("eligible", eligible.version, 1, 1, Some(100_000));
    assert_eq!(
        orch.handover_task(halted, &clock, &redactor)
            .expect_err("unreleased halt")
            .label(),
        "emergency_stop_not_released"
    );
    assert_eq!(snapshot_state(&orch), before);
    assert!(
        orch.list_handovers(PROJECT, "eligible")
            .expect("list")
            .is_empty()
    );
}

#[test]
fn context_snapshots_capacity_boundaries_and_redaction() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("context.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let canary_redactor = Redactor::new([CANARY]).expect("redactor");
    let mut orch = open_orch(&path, &clock);
    create_task(&mut orch, &clock, "task-ctx");

    let bad_cases: Vec<(Vec<ContextEntryDraft<'_>>, Vec<&str>, &str)> = vec![
        (vec![], vec![], "handover_context"),
        (
            vec![ContextEntryDraft {
                kind: "bad kind!",
                content: "text",
            }],
            vec![],
            "handover_context",
        ),
        (
            vec![ContextEntryDraft {
                kind: "goal",
                content: "",
            }],
            vec![],
            "handover_context",
        ),
        (
            vec![ContextEntryDraft {
                kind: "goal",
                content: "text",
            }],
            vec!["loss note\ncontrol"],
            "handover_context",
        ),
    ];
    for (entries, loss_notes, label) in bad_cases {
        let error = orch
            .record_context_snapshot(
                ContextSnapshotDraft {
                    project_id: PROJECT,
                    task_id: "task-ctx",
                    entries: &entries,
                    loss_notes: &loss_notes,
                },
                &clock,
                &redactor,
            )
            .expect_err("invalid snapshot");
        assert_eq!(error.label(), label);
    }
    let good_entries = [ContextEntryDraft {
        kind: "goal",
        content: "text",
    }];
    assert_eq!(
        orch.record_context_snapshot(
            ContextSnapshotDraft {
                project_id: PROJECT,
                task_id: "task-ctx",
                entries: &good_entries,
                loss_notes: &[],
            },
            &clock,
            &FailingRedactor,
        )
        .expect_err("redaction failure")
        .label(),
        "handover_redaction"
    );
    let sink = orch.context_snapshot(PROJECT, "task-ctx", 1).expect("read");
    assert!(sink.is_none());

    let entries = [
        ContextEntryDraft {
            kind: "goal",
            content: &format!("secret {CANARY} goal"),
        },
        ContextEntryDraft {
            kind: "evidence",
            content: "verified report read",
        },
    ];
    let loss_note = format!("lossy provider cache {CANARY} omitted");
    let loss_notes = [loss_note.as_str()];
    let snapshot = orch
        .record_context_snapshot(
            ContextSnapshotDraft {
                project_id: PROJECT,
                task_id: "task-ctx",
                entries: &entries,
                loss_notes: &loss_notes,
            },
            &clock,
            &canary_redactor,
        )
        .expect("snapshot");
    assert_eq!(snapshot.version, 1);
    assert!(!snapshot.entries[0].content.contains(CANARY));
    assert!(snapshot.entries[0].content.contains("[REDACTED]"));
    assert!(!snapshot.loss_notes[0].contains(CANARY));
    assert_eq!(
        orch.context_snapshot(PROJECT, "task-ctx", 1).expect("read"),
        Some(snapshot.clone())
    );
    let serialized = serde_json::to_string(&snapshot).expect("json");
    for forbidden in [
        "provider_session_id",
        "session_id",
        "cache_key",
        "reasoning_handle",
    ] {
        assert!(!serialized.contains(forbidden));
    }

    let checkpoint_version = pause_with_checkpoint(&mut orch, &clock, &redactor, "task-ctx");
    let task = orch.database().get_task(PROJECT, "task-ctx").expect("task");
    let floor = protected_context_floor(&snapshot.entries);
    assert!(floor > 0);
    for capacity in [None, Some(floor - 1)] {
        let mut draft = base_draft("task-ctx", task.version, checkpoint_version, 1, capacity);
        draft.note = "rotation";
        assert_eq!(
            orch.handover_task(draft, &clock, &canary_redactor)
                .expect_err("too small")
                .label(),
            "handover_context_too_small"
        );
    }
    assert!(
        orch.list_handovers(PROJECT, "task-ctx")
            .expect("handovers")
            .is_empty()
    );
    assert_eq!(
        orch.database()
            .get_task(PROJECT, "task-ctx")
            .expect("task")
            .version,
        task.version
    );
    assert_eq!(
        orch.context_snapshot(PROJECT, "task-ctx", 1).expect("read"),
        Some(snapshot.clone())
    );

    // A failing redactor after all earlier checks fails closed with no write.
    let draft = base_draft("task-ctx", task.version, checkpoint_version, 1, Some(floor));
    assert_eq!(
        orch.handover_task(draft, &clock, &FailingRedactor)
            .expect_err("redaction")
            .label(),
        "handover_redaction"
    );
    assert!(
        orch.list_handovers(PROJECT, "task-ctx")
            .expect("handovers")
            .is_empty()
    );

    // Boundary capacity equal to the floor succeeds.
    let draft = base_draft("task-ctx", task.version, checkpoint_version, 1, Some(floor));
    let outcome = orch
        .handover_task(draft, &clock, &canary_redactor)
        .expect("handover at floor");
    assert_eq!(outcome.handover.handover_seq, 1);
    assert_eq!(
        outcome.attempt.settings,
        json!({"handover_seq": 1, "checkpoint_version": checkpoint_version, "context_version": 1})
    );
    assert_eq!(
        orch.context_snapshot(PROJECT, "task-ctx", 1).expect("read"),
        Some(snapshot)
    );

    // A snapshot stored with an unregistered secret fails closed at handover
    // when the redactor knows it later; loss notes are never fabricated into
    // entries or reconstructed.
    let dir2 = tempfile::tempdir().expect("tempdir 2");
    let path2 = dir2.path().join("late-redaction.sqlite");
    let mut orch2 = open_orch(&path2, &clock);
    create_task(&mut orch2, &clock, "task-late");
    let late_entries = [ContextEntryDraft {
        kind: "goal",
        content: &format!("late secret {CANARY}"),
    }];
    orch2
        .record_context_snapshot(
            ContextSnapshotDraft {
                project_id: PROJECT,
                task_id: "task-late",
                entries: &late_entries,
                loss_notes: &[],
            },
            &clock,
            &redactor,
        )
        .expect("snapshot raw");
    let cp = pause_with_checkpoint(&mut orch2, &clock, &redactor, "task-late");
    let late_task = orch2
        .database()
        .get_task(PROJECT, "task-late")
        .expect("task");
    let draft = base_draft("task-late", late_task.version, cp, 1, Some(100_000));
    assert_eq!(
        orch2
            .handover_task(draft, &clock, &canary_redactor)
            .expect_err("late redaction")
            .label(),
        "handover_redaction"
    );
    assert!(
        orch2
            .list_handovers(PROJECT, "task-late")
            .expect("handovers")
            .is_empty()
    );
}

#[test]
fn validation_order_ordered_listing_and_late_rollback() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("validation.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let canary_redactor = Redactor::new([CANARY]).expect("redactor");
    let mut orch = open_orch(&path, &clock);
    create_task(&mut orch, &clock, "task-val");
    let snapshot = record_default_snapshot(&mut orch, &clock, &canary_redactor, "task-val");
    let cp = pause_with_checkpoint(&mut orch, &clock, &canary_redactor, "task-val");
    let task = orch.database().get_task(PROJECT, "task-val").expect("task");
    let capacity = Some(protected_context_floor(&snapshot.entries) + 100);

    let before = format!(
        "{}|{:?}|{}|{:?}",
        serde_json::to_string(&orch.database().list_tasks(PROJECT).expect("tasks")).unwrap(),
        orch.database()
            .list_attempts(PROJECT, "task-val")
            .expect("attempts"),
        replay_event_count(&orch, "task-val"),
        orch.list_handovers(PROJECT, "task-val").expect("handovers")
    );
    let cases: Vec<(HandoverDraft<'_>, &str)> = {
        let mut cases: Vec<(HandoverDraft<'_>, &str)> = Vec::new();
        let mut stale = base_draft("task-val", task.version - 1, cp, 1, capacity);
        stale.actor = "bad actor!";
        cases.push((stale, "version_conflict"));
        let mut actor = base_draft("task-val", task.version, cp, 1, capacity);
        actor.actor = "bad actor!";
        actor.kind = "bogus";
        cases.push((actor, "handover_actor"));
        let mut kind = base_draft("task-val", task.version, cp, 1, capacity);
        kind.kind = "bogus";
        kind.source_provider = "bad route";
        cases.push((kind, "handover_kind"));
        let mut route = base_draft("task-val", task.version, cp, 1, capacity);
        route.target_provider = "bad route";
        cases.push((route, "handover_route"));
        let mut session = base_draft("task-val", task.version, cp, 1, capacity);
        session.target_session = "bad session";
        cases.push((session, "handover_session"));
        let mut unchanged = base_draft("task-val", task.version, cp, 1, capacity);
        unchanged.target_provider = "openai";
        unchanged.target_model = "src-model";
        cases.push((unchanged, "handover_unchanged"));
        let mut rotation_same = base_draft("task-val", task.version, cp, 1, capacity);
        rotation_same.kind = "session_rotation";
        rotation_same.target_provider = "openai";
        rotation_same.target_model = "src-model";
        rotation_same.target_session = "host-session-a";
        cases.push((rotation_same, "handover_unchanged"));
        let mut rotation_route = base_draft("task-val", task.version, cp, 1, capacity);
        rotation_route.kind = "session_rotation";
        cases.push((rotation_route, "handover_kind"));
        let mut failover_same = base_draft("task-val", task.version, cp, 1, capacity);
        failover_same.kind = "failover";
        failover_same.target_provider = "openai";
        failover_same.target_model = "src-model";
        failover_same.target_session = "host-session-a";
        cases.push((failover_same, "handover_unchanged"));
        let mut cp_missing = base_draft("task-val", task.version, 99, 99, capacity);
        cp_missing.kind = "failover";
        cp_missing.target_session = "host-session-a";
        cases.push((cp_missing, "handover_checkpoint_missing"));
        let mut cp_ctx_missing = base_draft("task-val", task.version, cp, 99, capacity);
        cp_ctx_missing.kind = "failover";
        cp_ctx_missing.target_session = "host-session-a";
        cases.push((cp_ctx_missing, "handover_context_missing"));
        let mut ctx_small = base_draft("task-val", task.version, cp, 1, Some(1));
        ctx_small.kind = "failover";
        ctx_small.target_session = "host-session-a";
        cases.push((ctx_small, "handover_context_too_small"));
        let mut note = base_draft("task-val", task.version, cp, 1, capacity);
        note.note = "invalid\nnote";
        cases.push((note, "handover_note"));
        let mut other = base_draft("task-val", task.version, cp, 1, capacity);
        other.project_id = OTHER;
        cases.push((other, "project_mismatch"));
        let mut missing = base_draft("missing-task", 1, cp, 1, capacity);
        missing.kind = "failover";
        missing.target_session = "host-session-a";
        cases.push((missing, "task_not_found"));
        cases
    };
    for (draft, expected) in cases {
        let error = orch
            .handover_task(draft, &clock, &redactor)
            .expect_err("rejection");
        assert_eq!(error.label(), expected);
    }
    // Fixed order checks with intentionally combined failures.
    let mut actor_kind = base_draft("task-val", task.version, cp, 1, capacity);
    actor_kind.actor = "bad actor!";
    actor_kind.kind = "bogus";
    assert_eq!(
        orch.handover_task(actor_kind, &clock, &redactor)
            .expect_err("actor before kind")
            .label(),
        "handover_actor"
    );
    let mut missing_cp_small = base_draft("task-val", task.version, 99, 99, Some(1));
    missing_cp_small.kind = "failover";
    missing_cp_small.target_session = "host-session-a";
    assert_eq!(
        orch.handover_task(missing_cp_small, &clock, &redactor)
            .expect_err("checkpoint before context")
            .label(),
        "handover_checkpoint_missing"
    );
    let mut small_bad_redactor = base_draft("task-val", task.version, cp, 1, Some(1));
    small_bad_redactor.kind = "failover";
    small_bad_redactor.target_session = "host-session-a";
    assert_eq!(
        orch.handover_task(small_bad_redactor, &clock, &FailingRedactor)
            .expect_err("capacity before redaction")
            .label(),
        "handover_context_too_small"
    );
    let mut redaction = base_draft("task-val", task.version, cp, 1, capacity);
    redaction.kind = "failover";
    redaction.target_session = "host-session-a";
    assert_eq!(
        orch.handover_task(redaction, &clock, &FailingRedactor)
            .expect_err("redaction failure")
            .label(),
        "handover_redaction"
    );
    let after = format!(
        "{}|{:?}|{}|{:?}",
        serde_json::to_string(&orch.database().list_tasks(PROJECT).expect("tasks")).unwrap(),
        orch.database()
            .list_attempts(PROJECT, "task-val")
            .expect("attempts"),
        replay_event_count(&orch, "task-val"),
        orch.list_handovers(PROJECT, "task-val").expect("handovers")
    );
    assert_eq!(before, after);

    // Two ordered handovers: provider change then session rotation with a new
    // context snapshot version and checkpoint.
    let first = orch
        .handover_task(
            base_draft("task-val", task.version, cp, 1, capacity),
            &clock,
            &redactor,
        )
        .expect("first handover");
    assert_eq!(first.handover.handover_seq, 1);
    let snapshot2 = record_default_snapshot(&mut orch, &clock, &redactor, "task-val");
    assert_eq!(snapshot2.version, 2);
    let paused_version = orch
        .database()
        .get_task(PROJECT, "task-val")
        .expect("task")
        .version;
    orch.pause(
        PROJECT,
        "task-val",
        paused_version,
        &CheckpointDraft::minimal(2, "handover goal", "continue again"),
        &clock,
        &redactor,
    )
    .expect("pause again");
    let latest_cp = orch
        .database()
        .latest_checkpoint_version(PROJECT, "task-val")
        .expect("checkpoint")
        .expect("latest")
        .version;
    let task = orch.database().get_task(PROJECT, "task-val").expect("task");
    let mut rotation = base_draft("task-val", task.version, latest_cp, 2, capacity);
    rotation.kind = "session_rotation";
    rotation.source_provider = "anthropic";
    rotation.source_model = "dst-model";
    rotation.target_provider = "anthropic";
    rotation.target_model = "dst-model";
    rotation.source_session = "host-session-b";
    rotation.target_session = "host-session-c";
    let second = orch
        .handover_task(rotation, &clock, &redactor)
        .expect("second handover");
    assert_eq!(second.handover.handover_seq, 2);
    assert_eq!(second.handover.kind, HandoverKind::SessionRotation);
    let listed = orch.list_handovers(PROJECT, "task-val").expect("handovers");
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].handover_seq, 1);
    assert_eq!(listed[1].handover_seq, 2);
    assert_eq!(listed[0].kind, HandoverKind::ProviderChange);
    assert_eq!(listed[1].kind, HandoverKind::SessionRotation);
    assert_eq!(
        orch.context_snapshot(PROJECT, "task-val", 1)
            .expect("read")
            .expect("snapshot 1"),
        snapshot
    );
    assert_eq!(
        orch.context_snapshot(PROJECT, "task-val", 2)
            .expect("read")
            .expect("snapshot 2"),
        snapshot2
    );
    assert!(
        orch.context_snapshot(PROJECT, "task-val", 3)
            .expect("read")
            .is_none()
    );

    // Late SQLite failure rolls back handover row, attempt closure/creation,
    // task version and events while prior checkpoints, journal, evidence and
    // delegations stay unchanged.
    let dir2 = tempfile::tempdir().expect("tempdir 2");
    let path2 = dir2.path().join("rollback.sqlite");
    let mut orch2 = open_orch(&path2, &clock);
    create_task(&mut orch2, &clock, "task-rb");
    let claim = orch2
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    orch2
        .database_mut()
        .start_delegation(fence, "slot-rb", true, &clock)
        .expect("start");
    orch2
        .database_mut()
        .settle_verified_delegation(
            fence,
            "slot-rb",
            &[NonZeroU32::new(7).expect("receipt")],
            &clock,
        )
        .expect("settle");
    let linked_draft = CheckpointDraft::minimal(1, "rollback goal", "next");
    orch2
        .checkpoint_with_evidence(
            LinkedCheckpointRequest {
                project_id: PROJECT,
                task_id: "task-rb",
                expected_task_version: claim.task.version,
                draft: &linked_draft,
                slots: &["slot-rb"],
            },
            &clock,
            &redactor,
        )
        .expect("linked checkpoint");
    orch2
        .database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-rb",
                idem_key: "idem-rb",
                effect_id: "effect-rb",
                payload: &json!({"step": "rb"}),
            },
            &clock,
            &redactor,
        )
        .expect("prepare");
    orch2
        .database_mut()
        .try_mark_dispatched("idem-rb", &clock, &redactor)
        .expect("dispatch");
    orch2
        .database_mut()
        .confirm_effect("idem-rb", &json!({"ok": true}), &clock, &redactor)
        .expect("confirm");
    record_default_snapshot(&mut orch2, &clock, &redactor, "task-rb");
    let cp_rb = pause_with_checkpoint(&mut orch2, &clock, &redactor, "task-rb");
    let task_rb = orch2.database().get_task(PROJECT, "task-rb").expect("task");
    let state_rb = |orch: &Orchestrator| -> String {
        format!(
            "{}|{:?}|{:?}|{:?}|{}|{:?}|{:?}",
            serde_json::to_string(&orch.database().get_task(PROJECT, "task-rb").unwrap()).unwrap(),
            orch.database().list_attempts(PROJECT, "task-rb").unwrap(),
            orch.database()
                .list_checkpoint_history(PROJECT, "task-rb")
                .unwrap(),
            orch.database().get_journal("idem-rb").unwrap(),
            replay_event_count(orch, "task-rb"),
            orch.list_delegations(PROJECT, "task-rb", &clock).unwrap(),
            orch.list_handovers(PROJECT, "task-rb").unwrap()
        )
    };
    let before_fail = state_rb(&orch2);
    {
        let raw = Connection::open(&path2).expect("raw sqlite");
        raw.execute_batch(
            "CREATE TRIGGER fail_handover_event BEFORE INSERT ON events
             WHEN NEW.type = 'task_handover_recorded'
             BEGIN SELECT RAISE(ABORT, 'injected_handover_failure'); END;",
        )
        .expect("trigger");
    }
    let failed = orch2
        .handover_task(
            base_draft("task-rb", task_rb.version, cp_rb, 1, Some(100_000)),
            &clock,
            &redactor,
        )
        .expect_err("injected failure");
    assert_eq!(failed.label(), "storage_error");
    assert_eq!(state_rb(&orch2), before_fail);
    {
        let raw = Connection::open(&path2).expect("raw sqlite");
        raw.execute_batch("DROP TRIGGER fail_handover_event;")
            .expect("drop trigger");
    }
    let succeeded = orch2
        .handover_task(
            base_draft("task-rb", task_rb.version, cp_rb, 1, Some(100_000)),
            &clock,
            &redactor,
        )
        .expect("handover after rollback");
    assert_eq!(succeeded.handover.handover_seq, 1);
}

#[test]
fn schema_twelve_fails_closed_then_upgrades_without_backfill() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("legacy.sqlite");
    let raw = Connection::open(&path).expect("raw sqlite");
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .expect("schema table");
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 12) {
        raw.execute_batch(migration.sql).expect("migration");
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .expect("migration row");
    }
    raw.execute_batch(
        "INSERT INTO tasks (task_id, project_id, status, step, version, wait_reason, updated_at, resume_policy, attempt, lease_epoch)
         VALUES ('legacy-task', 'project', 'queued', 0, 1, NULL, 100, 'auto', 1, 0);
         INSERT INTO task_attempts (attempt_id, project_id, task_id, attempt_number, mode, settings_json, created_at, ended_at)
         VALUES ('legacy-task-a1', 'project', 'legacy-task', 1, 'initial', '{}', 100, NULL);
         INSERT INTO task_delegations
            (task_id, slot, project_id, attempt, task_version, lease_epoch, lease_owner, required, state, started_at, finished_at)
         VALUES ('legacy-task', 'legacy-slot', 'project', 1, 3, 1, 'worker', 1, 'verified', 100, 101);",
    )
    .expect("legacy rows");
    drop(raw);

    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut legacy = Database::open(&path).expect("open legacy");
    assert_eq!(legacy.schema_version().expect("schema"), 12);

    let entries = [ContextEntryDraft {
        kind: "goal",
        content: "text",
    }];
    let schema_errors = [
        legacy
            .context_snapshot(PROJECT, "legacy-task", 1)
            .unwrap_err(),
        legacy.list_handovers(PROJECT, "legacy-task").unwrap_err(),
        legacy
            .record_context_snapshot(
                ContextSnapshotDraft {
                    project_id: PROJECT,
                    task_id: "legacy-task",
                    entries: &entries,
                    loss_notes: &[],
                },
                &clock,
                &redactor,
            )
            .unwrap_err(),
        legacy
            .handover_task(
                base_draft("legacy-task", 1, 1, 1, Some(100)),
                &clock,
                &redactor,
            )
            .unwrap_err(),
    ];
    for error in schema_errors {
        assert!(
            matches!(&error, StorageError::InvalidInput(reason) if reason == "session_handover_schema"),
            "unexpected schema refusal: {error:?}"
        );
    }
    // Pre-migration claim/finish paths stay guarded and keep working.
    let claim = support::legacy_claim(
        &mut legacy,
        &path,
        (PROJECT, "legacy-task"),
        "worker",
        30,
        &clock,
        &redactor,
    );
    assert_eq!(claim.task.task_id, "legacy-task");
    assert_eq!(claim.attempt.handover_seq, None);
    let finished = legacy
        .finish_task(
            PROJECT,
            "legacy-task",
            claim.task.version,
            LeaseProof {
                owner: "worker",
                lease_epoch: claim.lease.lease_epoch,
            },
            FinishOutcome::Completed,
            &clock,
            &redactor,
        )
        .expect("finish legacy");
    assert_eq!(finished.status, TaskStatus::Completed);

    let applied = legacy.migrate(&clock).expect("migrate");
    assert_eq!(applied.len(), 39);
    assert_eq!(applied[0].name, "0013_session_handover");
    assert_eq!(applied[1].name, "0014_eta");
    assert_eq!(applied[2].name, "0015_quota_failover");
    assert_eq!(applied[3].name, "0016_route_scope_policy");
    assert_eq!(applied[4].name, "0017_route_health_clock");
    assert_eq!(applied[5].name, "0018_context_engine");
    assert_eq!(applied[6].name, "0019_context_profiles");
    assert_eq!(applied[7].name, "0020_context_inspector_cache");
    assert_eq!(applied[8].name, "0021_project_knowledge");
    assert_eq!(applied[9].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[10].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[11].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[12].name, "0025_knowledge_telemetry");
    assert_eq!(applied[13].name, "0026_extensions");
    assert_eq!(applied[15].name, "0028_extension_workers");
    assert_eq!(applied[16].version, 29);
    assert_eq!(applied[16].name, "0029_extension_hooks_workflows");
    assert_eq!(legacy.schema_version().expect("schema"), 51);
    let attempts = legacy
        .list_attempts(PROJECT, "legacy-task")
        .expect("attempts");
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].handover_seq, None);
    let delegations = legacy
        .list_delegations(PROJECT, "legacy-task", &clock)
        .expect("delegations");
    assert_eq!(delegations.len(), 1);
    assert_eq!(delegations[0].slot, "legacy-slot");
    assert!(
        legacy
            .list_handovers(PROJECT, "legacy-task")
            .unwrap()
            .is_empty()
    );
    assert!(
        legacy
            .context_snapshot(PROJECT, "legacy-task", 1)
            .unwrap()
            .is_none()
    );
    drop(legacy);
    let raw = Connection::open(&path).expect("raw sqlite");
    let violations: Vec<(String, i64, String, i64)> = {
        let mut stmt = raw.prepare("PRAGMA foreign_key_check").expect("fk check");
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .expect("rows");
        rows.collect::<Result<Vec<_>, _>>().expect("collect")
    };
    assert!(
        violations.is_empty(),
        "foreign key violations: {violations:?}"
    );
}

#[test]
fn authority_revalidation_after_handover_fails_closed_and_reprobes_credentials() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("authority.sqlite");
    let clock = FixedClock::new(NOW);
    let clock_arc = Arc::new(FixedClock::new(NOW));
    let redactor = Redactor::empty();
    let (approvals, broker) = build_stores(dir.path(), &clock_arc);
    broker
        .store_grant(grant("g-revoked", None, NOW, Some(NOW + 3600), false))
        .expect("store revoked");
    broker.revoke_grant("g-revoked").expect("revoke");
    let mut consumed = grant("g-consumed", None, NOW, None, true);
    consumed.consumed = true;
    broker.store_grant(consumed).expect("store consumed");
    broker
        .store_grant(grant("g-expired", None, NOW, Some(NOW + 10), true))
        .expect("store expired");
    broker
        .store_grant(grant("g-active", None, NOW, None, false))
        .expect("store active");

    let pending_scope = task_scope("auth-pending");
    let pending_id = approvals
        .submit(pending_scope.clone(), None, false)
        .expect("pending");
    let approved_scope = task_scope("auth-clear");
    let approved_id = approvals
        .submit(approved_scope.clone(), None, false)
        .expect("approval");
    approvals
        .approve(&approved_id, &approved_scope, "owner", None)
        .expect("approve");

    let mut orch = open_orch(&path, &clock);
    let authorities = [
        ("auth-revoked", "g-revoked", Vec::new()),
        ("auth-consumed", "g-consumed", Vec::new()),
        ("auth-expired", "g-expired", Vec::new()),
        ("auth-pending", "g-active", vec![pending_id.clone()]),
        ("auth-clear", "g-active", vec![approved_id.clone()]),
    ];
    for (task, grant_id, approval_ids) in &authorities {
        create_task(&mut orch, &clock, task);
        record_default_snapshot(&mut orch, &clock, &redactor, task);
        let cp = pause_with_checkpoint(&mut orch, &clock, &redactor, task);
        let version = orch
            .database()
            .get_task(PROJECT, task)
            .expect("task")
            .version;
        orch.handover_task(
            base_draft(task, version, cp, 1, Some(100_000)),
            &clock,
            &redactor,
        )
        .expect("handover");
        let _ = (grant_id, approval_ids);
    }
    assert_eq!(
        approvals.get(&pending_id).expect("pending").status,
        ApprovalStatus::Pending
    );
    assert!(matches!(
        approvals.get(&approved_id).expect("approved").status,
        ApprovalStatus::Approved { .. }
    ));

    drop(orch);
    let clock2 = FixedClock::new(NOW + 20);
    let mut orch = open_orch(&path, &clock2);
    let mut checks = HashMap::new();
    for (task, _, _) in &authorities {
        checks.insert((*task).to_string(), TaskRevalidation::all_clear());
    }
    let mut refs = HashMap::new();
    for (task, grant_id, approval_ids) in &authorities {
        refs.insert(
            (*task).to_string(),
            TaskAuthorityRefs {
                approval_ids: approval_ids.clone(),
                grant_ids: vec![(*grant_id).to_string()],
                credential_id: if *task == "auth-clear" {
                    Some("cred-active".to_string())
                } else {
                    None
                },
            },
        );
    }
    let authority = RecoveryAuthority {
        stores: AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        },
        refs: &refs,
    };
    let mut receiver = AppliedReceiver::new();
    let report = orch
        .recover(
            PROJECT,
            &mut receiver,
            &checks,
            Some(&authority),
            &clock2,
            &redactor,
        )
        .expect("recover authorities");
    let function = report
        .blocked
        .iter()
        .map(|entry| (entry.task_id.as_str(), entry.reason.as_str()))
        .collect::<Vec<_>>();
    assert!(function.contains(&("auth-revoked", "grant_revoked")));
    assert!(function.contains(&("auth-consumed", "grant_consumed")));
    assert!(function.contains(&("auth-expired", "grant_expired")));
    assert!(function.contains(&("auth-pending", "approval_pending")));
    assert_eq!(report.resumed.len(), 1);
    assert_eq!(report.resumed[0].task_id, "auth-clear");
    assert_eq!(
        approvals.get(&pending_id).expect("pending").status,
        ApprovalStatus::Pending
    );
    assert!(matches!(
        approvals.get(&approved_id).expect("approved").status,
        ApprovalStatus::Approved { .. }
    ));
    let grants = broker.list_grants().expect("list grants");
    assert!(
        grants
            .iter()
            .find(|grant| grant.id == "g-revoked")
            .expect("grant")
            .revoked
    );
    assert!(
        grants
            .iter()
            .find(|grant| grant.id == "g-consumed")
            .expect("grant")
            .consumed
    );

    // Fresh live authority after the handover allows the replacement attempt
    // to be claimed; a missing WP02 store with non-empty refs fails closed.
    let claimed = orch
        .claim_next(PROJECT, "worker-2", 30, &clock2, &redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claimed.task.task_id, "auth-clear");
    assert_eq!(
        claimed.attempt.mode,
        impkeeper_storage::AttemptMode::Handover
    );
    assert_eq!(claimed.attempt.handover_seq, Some(1));
    let fence = DelegationFence::from_claim(&claimed).expect("fence");
    let assignment = Assignment {
        specialist: "reviewer".into(),
        objective: "fixture-review".into(),
        scope: "test-scope".into(),
        model_policy: "fixture-model".into(),
        tool_policy: "read-only".into(),
        inputs: vec![],
        dependencies: vec![],
        criteria: vec!["tests".into()],
        required: true,
        expensive: false,
        risk: RiskTier::R2Modify,
        budget: DelegationBudget {
            tokens: 10,
            micros_eur: 0,
            seconds: 5,
        },
    };
    let missing_authority = DelegationAuthority {
        stores: None,
        refs: TaskAuthorityRefs {
            grant_ids: vec!["g-active".to_string()],
            ..TaskAuthorityRefs::default()
        },
    };
    let pool = DelegationPool::new(&Instant::now);
    let scope = pool
        .root(DelegationBudget {
            tokens: 100,
            micros_eur: 100,
            seconds: 30,
        })
        .expect("scope");
    let mut dispatched = 0usize;
    let outcome = scope.dispatch_durable(
        orch.database_mut(),
        DurableAssignment {
            fence,
            slot: "missing-store-slot",
            assignment: &assignment,
            authority: &missing_authority,
        },
        &clock2,
        &redactor,
        |_, _, _, _| {
            dispatched += 1;
            Claim::Failed
        },
        |_, _, _| None,
    );
    assert_eq!(dispatched, 0);
    assert!(
        matches!(outcome, Err(DurableError::Authority("authority_missing"))),
        "unexpected outcome: {outcome:?}"
    );
    assert!(
        orch.database()
            .get_delegation(PROJECT, "auth-clear", "missing-store-slot")
            .expect("delegations")
            .is_none()
    );

    // Old-session credential fails closed while locked and continues after a
    // fresh probe once the vault is unlocked.
    create_task(&mut orch, &clock2, "auth-locked");
    record_default_snapshot(&mut orch, &clock2, &redactor, "auth-locked");
    let cp = pause_with_checkpoint(&mut orch, &clock2, &redactor, "auth-locked");
    let locked_scope = task_scope("auth-locked");
    let locked_approval_id = approvals
        .submit(locked_scope.clone(), None, false)
        .expect("locked approval");
    approvals
        .approve(&locked_approval_id, &locked_scope, "owner", None)
        .expect("approve locked");
    let version = orch
        .database()
        .get_task(PROJECT, "auth-locked")
        .expect("task")
        .version;
    orch.handover_task(
        base_draft("auth-locked", version, cp, 1, Some(100_000)),
        &clock2,
        &redactor,
    )
    .expect("handover locked");
    broker.lock_vault();
    checks.insert("auth-locked".to_string(), TaskRevalidation::all_clear());
    refs.insert(
        "auth-locked".to_string(),
        TaskAuthorityRefs {
            approval_ids: vec![locked_approval_id.clone()],
            grant_ids: vec!["g-active".to_string()],
            credential_id: Some("cred-active".to_string()),
        },
    );
    let locked_authority = RecoveryAuthority {
        stores: AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        },
        refs: &refs,
    };
    let locked_report = orch
        .recover(
            PROJECT,
            &mut receiver,
            &checks,
            Some(&locked_authority),
            &clock2,
            &redactor,
        )
        .expect("recover locked");
    assert!(
        locked_report
            .blocked
            .iter()
            .any(|entry| { entry.task_id == "auth-locked" && entry.reason == "credential_locked" }),
        "locked report: {locked_report:?}"
    );
    broker
        .unlock_vault(b"fixture-passphrase")
        .expect("unlock vault");
    let locked_version = orch
        .database()
        .get_task(PROJECT, "auth-locked")
        .expect("task")
        .version;
    orch.resume(PROJECT, "auth-locked", locked_version, &clock2, &redactor)
        .expect("resume locked");
    let resumed = orch
        .recover(
            PROJECT,
            &mut receiver,
            &checks,
            Some(&locked_authority),
            &clock2,
            &redactor,
        )
        .expect("recover unlocked");
    assert!(
        resumed
            .resumed
            .iter()
            .any(|entry| entry.task_id == "auth-locked")
    );
}

#[test]
fn stopped_failed_and_cancelled_tasks_are_eligible_handover_states() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("eligible.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);

    // stopped: pause with checkpoint then stop explicitly.
    create_task(&mut orch, &clock, "stopped-task");
    record_default_snapshot(&mut orch, &clock, &redactor, "stopped-task");
    pause_with_checkpoint(&mut orch, &clock, &redactor, "stopped-task");
    let version = orch
        .database()
        .get_task(PROJECT, "stopped-task")
        .expect("task")
        .version;
    orch.stop(PROJECT, "stopped-task", version, None, &clock, &redactor)
        .expect("stop");

    // failed: retain a checkpoint on the queued task, claim and fail it.
    create_task(&mut orch, &clock, "failed-task");
    record_default_snapshot(&mut orch, &clock, &redactor, "failed-task");
    orch.checkpoint(
        PROJECT,
        "failed-task",
        &CheckpointDraft::minimal(1, "failed goal", "next"),
        &clock,
        &redactor,
    )
    .expect("failed checkpoint");
    let claimed = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("failed claim");
    assert_eq!(claimed.task.task_id, "failed-task");
    orch.finish(
        &FinishRequest {
            project_id: PROJECT,
            task_id: "failed-task",
            expected_version: claimed.task.version,
            proof: LeaseProof {
                owner: "worker",
                lease_epoch: claimed.lease.lease_epoch,
            },
            outcome: FinishOutcome::Failed {
                reason: "fixture_failure",
            },
        },
        &clock,
        &redactor,
    )
    .expect("fail");
    create_task(&mut orch, &clock, "cancelled-task");
    record_default_snapshot(&mut orch, &clock, &redactor, "cancelled-task");
    pause_with_checkpoint(&mut orch, &clock, &redactor, "cancelled-task");
    let version = orch
        .database()
        .get_task(PROJECT, "cancelled-task")
        .expect("task")
        .version;
    orch.cancel(PROJECT, "cancelled-task", version, &clock, &redactor)
        .expect("cancel");

    for task in ["stopped-task", "failed-task", "cancelled-task"] {
        let version = orch
            .database()
            .get_task(PROJECT, task)
            .expect("task")
            .version;
        let cp = orch
            .database()
            .latest_checkpoint_version(PROJECT, task)
            .expect("checkpoint")
            .expect("latest checkpoint")
            .version;
        let outcome = orch
            .handover_task(
                base_draft(task, version, cp, 1, Some(100_000)),
                &clock,
                &redactor,
            )
            .expect("eligible handover");
        assert_eq!(outcome.task.status, TaskStatus::Queued);
        assert_eq!(
            outcome.attempt.mode,
            impkeeper_storage::AttemptMode::Handover
        );
        assert_eq!(outcome.handover.handover_seq, 1);
    }
}
