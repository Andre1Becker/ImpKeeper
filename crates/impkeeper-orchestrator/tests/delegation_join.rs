use std::cell::Cell;
mod support;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_orchestrator::{
    DelegationJoin, Orchestrator, OrchestratorError, SteerUpdate, TaskRevalidation,
};
use impkeeper_storage::{
    ClaimedTask, DelegationFence, DelegationState, EffectReceiver, FinishOutcome, JournalState,
    LeaseProof, NewEffect, ReadBack, ReceiverError, StorageError, WaitRequest,
};
use serde_json::{Value, json};

struct NoopReceiver;

impl EffectReceiver for NoopReceiver {
    fn dispatch(
        &mut self,
        _idem_key: &str,
        _effect_id: &str,
        _payload_json: &str,
    ) -> Result<Value, ReceiverError> {
        Ok(Value::Null)
    }

    fn read_back(&self, _idem_key: &str) -> ReadBack {
        ReadBack::NotApplied
    }
}

#[derive(Default)]
struct CountingReceiver {
    dispatch_calls: Cell<usize>,
    read_back_calls: Cell<usize>,
}

impl EffectReceiver for CountingReceiver {
    fn dispatch(
        &mut self,
        _idem_key: &str,
        _effect_id: &str,
        _payload_json: &str,
    ) -> Result<Value, ReceiverError> {
        self.dispatch_calls.set(self.dispatch_calls.get() + 1);
        Ok(Value::Null)
    }

    fn read_back(&self, _idem_key: &str) -> ReadBack {
        self.read_back_calls.set(self.read_back_calls.get() + 1);
        ReadBack::Applied {
            receipt: Value::Null,
        }
    }
}

fn open(path: &Path, clock: &FixedClock) -> Orchestrator {
    let mut random = DeterministicRandom::new(4);
    let mut orch = Orchestrator::open(path, clock, &mut random).unwrap();
    support::activate_orchestrator(&mut orch);
    orch
}

fn fixture() -> (
    tempfile::TempDir,
    PathBuf,
    Orchestrator,
    FixedClock,
    ClaimedTask,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let clock = FixedClock::new(100);
    let mut orch = open(&path, &clock);
    let redactor = Redactor::empty();
    orch.database_mut()
        .create_task("project", "task", &clock, &redactor)
        .unwrap();
    let claim = orch
        .claim_next("project", "worker", 10, &clock, &redactor)
        .unwrap()
        .unwrap();
    (dir, path, orch, clock, claim)
}

fn fence(claim: &ClaimedTask) -> DelegationFence<'_> {
    DelegationFence::from_claim(claim).unwrap()
}

fn proof(claim: &ClaimedTask) -> LeaseProof<'_> {
    LeaseProof {
        owner: &claim.lease.owner,
        lease_epoch: claim.lease.lease_epoch,
    }
}

fn event_count(orch: &Orchestrator, project: &str, task: &str) -> usize {
    match orch.database().replay(project, task, None).unwrap() {
        impkeeper_storage::ReplayOutcome::Events(page) => page.events.len(),
        impkeeper_storage::ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

fn clear_checks(task: &str) -> HashMap<String, TaskRevalidation> {
    let mut checks = HashMap::new();
    checks.insert(task.to_string(), TaskRevalidation::all_clear());
    checks
}

#[test]
fn interrupted_required_slot_blocks_recovery_claim_and_never_auto_settles() {
    let (_dir, _path, mut orch, clock, claim) = fixture();
    let redactor = Redactor::empty();
    orch.database_mut()
        .start_delegation(fence(&claim), "req", true, &clock)
        .unwrap();
    orch.database_mut()
        .start_delegation(fence(&claim), "opt", false, &clock)
        .unwrap();
    orch.database_mut()
        .settle_delegation(
            fence(&claim),
            "opt",
            DelegationState::OptionalFailed,
            &clock,
        )
        .unwrap();

    clock.advance(10);
    assert_eq!(
        orch.delegation_join("project", "task", &clock).unwrap(),
        DelegationJoin::InterruptedRequired
    );
    let mut receiver = NoopReceiver;
    let report = orch
        .recover(
            "project",
            &mut receiver,
            &clear_checks("task"),
            None,
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(report.resumed.is_empty());
    assert_eq!(report.blocked.len(), 1);
    assert_eq!(report.blocked[0].task_id, "task");
    assert_eq!(report.blocked[0].status, TaskStatus::Blocked);
    assert_eq!(report.blocked[0].reason, "delegation_interrupted_required");

    let slots = orch.list_delegations("project", "task", &clock).unwrap();
    assert_eq!(slots.len(), 2);
    let req = slots.iter().find(|slot| slot.slot == "req").unwrap();
    assert_eq!(req.state, DelegationState::Started);
    assert!(req.interrupted);
    assert_eq!(req.finished_at, None);
    let opt = slots.iter().find(|slot| slot.slot == "opt").unwrap();
    assert_eq!(opt.state, DelegationState::OptionalFailed);

    let blocked = orch.database().get_task("project", "task").unwrap();
    assert_eq!(blocked.status, TaskStatus::Blocked);
    assert_eq!(
        blocked.wait_reason.as_deref(),
        Some("delegation_interrupted_required")
    );
    assert_eq!(orch.database().get_lease("project", "task").unwrap(), None);
    assert!(
        orch.claim_next("project", "replacement", 10, &clock, &redactor)
            .unwrap()
            .is_none()
    );

    let events_before = event_count(&orch, "project", "task");
    let task_before = blocked.clone();
    let reconciled = orch
        .reconcile_delegation("project", "task", "req", DelegationState::Verified, &clock)
        .unwrap();
    assert_eq!(reconciled.state, DelegationState::Verified);
    assert_eq!(reconciled.finished_at, Some(110));
    assert_eq!(
        orch.database().get_task("project", "task").unwrap(),
        task_before
    );
    assert_eq!(event_count(&orch, "project", "task"), events_before);
    assert_eq!(
        orch.delegation_join("project", "task", &clock).unwrap(),
        DelegationJoin::Clear
    );
    assert!(
        orch.claim_next("project", "replacement", 10, &clock, &redactor)
            .unwrap()
            .is_none(),
        "blocked work stays blocked until an explicit host control"
    );

    let queued = orch
        .database_mut()
        .retry_task(
            "project",
            "task",
            task_before.version,
            None,
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(queued.status, TaskStatus::Queued);
    let next = orch
        .claim_next("project", "replacement", 10, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(next.attempt.attempt_number, 2);
    assert_eq!(next.lease.lease_epoch, 2);
    assert!(matches!(
        orch.database_mut()
            .start_delegation(fence(&next), "req", true, &clock),
        Err(StorageError::DelegationConflict)
    ));
    orch.database_mut()
        .start_delegation(fence(&next), "new-work", true, &clock)
        .unwrap();
}

#[test]
fn interrupted_optional_slot_does_not_block_and_stays_explicitly_reconcilable() {
    let (_dir, _path, mut orch, clock, claim) = fixture();
    let redactor = Redactor::empty();
    orch.database_mut()
        .start_delegation(fence(&claim), "opt", false, &clock)
        .unwrap();
    clock.advance(10);
    assert_eq!(
        orch.delegation_join("project", "task", &clock).unwrap(),
        DelegationJoin::Clear
    );

    let mut receiver = NoopReceiver;
    let report = orch
        .recover(
            "project",
            &mut receiver,
            &clear_checks("task"),
            None,
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(report.blocked, Vec::new());
    assert_eq!(report.resumed.len(), 1);
    assert_eq!(report.resumed[0].reason, "stale_lease_reclaimed");
    assert_eq!(report.resumed[0].status, TaskStatus::Queued);

    let slots = orch.list_delegations("project", "task", &clock).unwrap();
    assert_eq!(slots.len(), 1);
    assert_eq!(slots[0].state, DelegationState::Started);
    assert!(slots[0].interrupted);
    assert_eq!(slots[0].finished_at, None);

    let next = orch
        .claim_next("project", "replacement", 10, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(next.lease.lease_epoch, 2);
    assert!(matches!(
        orch.database_mut()
            .start_delegation(fence(&next), "opt", false, &clock),
        Err(StorageError::DelegationConflict)
    ));

    let events_before = event_count(&orch, "project", "task");
    let task_before = orch.database().get_task("project", "task").unwrap();
    let reconciled = orch
        .reconcile_delegation(
            "project",
            "task",
            "opt",
            DelegationState::OptionalFailed,
            &clock,
        )
        .unwrap();
    assert_eq!(reconciled.state, DelegationState::OptionalFailed);
    assert_eq!(
        orch.database().get_task("project", "task").unwrap(),
        task_before
    );
    assert_eq!(event_count(&orch, "project", "task"), events_before);

    let finished = orch
        .database_mut()
        .finish_task(
            "project",
            "task",
            task_before.version,
            proof(&next),
            FinishOutcome::Completed,
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(finished.status, TaskStatus::Completed);
}

#[test]
fn required_failure_propagates_across_retry_and_takes_precedence_over_interruption() {
    let (_dir, _path, mut orch, clock, claim) = fixture();
    let redactor = Redactor::empty();
    orch.database_mut()
        .start_delegation(fence(&claim), "req-failed", true, &clock)
        .unwrap();
    orch.database_mut()
        .start_delegation(fence(&claim), "req-open", true, &clock)
        .unwrap();
    clock.advance(10);
    orch.reconcile_delegation(
        "project",
        "task",
        "req-failed",
        DelegationState::RequiredFailed,
        &clock,
    )
    .unwrap();
    assert_eq!(
        orch.delegation_join("project", "task", &clock).unwrap(),
        DelegationJoin::RequiredFailed
    );

    let mut receiver = NoopReceiver;
    let report = orch
        .recover(
            "project",
            &mut receiver,
            &clear_checks("task"),
            None,
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(report.resumed.is_empty());
    assert_eq!(report.blocked[0].status, TaskStatus::Blocked);
    assert_eq!(report.blocked[0].reason, "delegation_required_failed");
    let blocked = orch.database().get_task("project", "task").unwrap();
    assert_eq!(
        blocked.wait_reason.as_deref(),
        Some("delegation_required_failed")
    );
    assert_eq!(
        orch.database()
            .get_delegation("project", "task", "req-open")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::Started
    );
    assert!(
        orch.claim_next("project", "replacement", 10, &clock, &redactor)
            .unwrap()
            .is_none()
    );

    let queued = orch
        .database_mut()
        .retry_task("project", "task", blocked.version, None, &clock, &redactor)
        .unwrap();
    assert_eq!(queued.status, TaskStatus::Queued);
    assert!(
        orch.claim_next("project", "replacement", 10, &clock, &redactor)
            .unwrap()
            .is_none(),
        "a new attempt must not bypass a required child failure"
    );
    let second = orch
        .recover(
            "project",
            &mut receiver,
            &clear_checks("task"),
            None,
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(second.blocked[0].reason, "delegation_required_failed");
}

#[test]
fn join_blocking_precedes_revalidation_authority_and_journal_replay() {
    let (_dir, _path, mut orch, clock, claim) = fixture();
    let redactor = Redactor::empty();
    orch.database_mut()
        .start_delegation(fence(&claim), "req", true, &clock)
        .unwrap();
    let payload = json!({"action": "write"});
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: "project",
                task_id: "task",
                idem_key: "idem-1",
                effect_id: "effect-1",
                payload: &payload,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    orch.database_mut()
        .mark_dispatched("idem-1", &clock, &redactor)
        .unwrap();
    clock.advance(10);

    let mut receiver = CountingReceiver::default();
    let report = orch
        .recover(
            "project",
            &mut receiver,
            &HashMap::new(),
            None,
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(report.blocked.len(), 1);
    assert_eq!(report.blocked[0].reason, "delegation_interrupted_required");
    assert_eq!(receiver.dispatch_calls.get(), 0);
    assert_eq!(receiver.read_back_calls.get(), 0);
    assert_eq!(
        orch.database().get_journal("idem-1").unwrap().state,
        JournalState::Dispatched
    );

    let (_dir2, _path2, mut wait_orch, wait_clock, wait_claim) = fixture();
    wait_orch
        .database_mut()
        .start_delegation(fence(&wait_claim), "req", true, &wait_clock)
        .unwrap();
    wait_orch
        .database_mut()
        .mark_waiting(
            &WaitRequest {
                project_id: "project",
                task_id: "task",
                expected_version: wait_claim.task.version,
                reason: WaitReason::Approval,
                resume_policy: ResumePolicy::Auto,
                next_eligible_at: None,
            },
            &wait_clock,
            &Redactor::empty(),
        )
        .unwrap();
    let mut wait_receiver = CountingReceiver::default();
    let wait_report = wait_orch
        .recover(
            "project",
            &mut wait_receiver,
            &clear_checks("task"),
            None,
            &wait_clock,
            &Redactor::empty(),
        )
        .unwrap();
    assert_eq!(wait_report.blocked.len(), 1);
    assert_eq!(
        wait_report.blocked[0].reason,
        "delegation_interrupted_required"
    );
    assert_eq!(
        wait_orch
            .database()
            .get_task("project", "task")
            .unwrap()
            .wait_reason
            .as_deref(),
        Some("delegation_interrupted_required")
    );
}

#[test]
fn completion_guard_covers_started_verified_and_optional_interrupted_slots() {
    let (_dir, _path, mut orch, clock, claim) = fixture();
    let redactor = Redactor::empty();
    orch.database_mut()
        .start_delegation(fence(&claim), "req", true, &clock)
        .unwrap();
    let error = orch
        .database_mut()
        .finish_task(
            "project",
            "task",
            claim.task.version,
            proof(&claim),
            FinishOutcome::Completed,
            &clock,
            &redactor,
        )
        .unwrap_err();
    assert!(matches!(error, StorageError::DelegationJoinBlocked { .. }));
    assert_eq!(
        orch.database().get_task("project", "task").unwrap().status,
        TaskStatus::Running
    );
    assert!(
        orch.list_delegations("project", "task", &clock).unwrap()[0].state
            == DelegationState::Started
    );

    let (_dir2, _path2, mut verified_orch, verified_clock, verified_claim) = fixture();
    verified_orch
        .database_mut()
        .start_delegation(fence(&verified_claim), "req", true, &verified_clock)
        .unwrap();
    verified_orch
        .database_mut()
        .settle_delegation(
            fence(&verified_claim),
            "req",
            DelegationState::Verified,
            &verified_clock,
        )
        .unwrap();
    let completed = verified_orch
        .database_mut()
        .finish_task(
            "project",
            "task",
            verified_claim.task.version,
            proof(&verified_claim),
            FinishOutcome::Completed,
            &verified_clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(completed.status, TaskStatus::Completed);

    let (_dir3, _path3, mut optional_orch, optional_clock, optional_claim) = fixture();
    optional_orch
        .database_mut()
        .start_delegation(fence(&optional_claim), "opt", false, &optional_clock)
        .unwrap();
    let steered = optional_orch
        .database_mut()
        .steer_task(
            "project",
            "task",
            optional_claim.task.version,
            &SteerUpdate {
                from_step: 0,
                invalidated_steps: vec![1],
                invalidated_approvals: vec![],
                note: None,
            },
            &optional_clock,
            &redactor,
        )
        .unwrap()
        .1;
    assert!(
        optional_orch
            .list_delegations("project", "task", &optional_clock)
            .unwrap()[0]
            .interrupted
    );
    let completed = optional_orch
        .database_mut()
        .finish_task(
            "project",
            "task",
            steered.version,
            proof(&optional_claim),
            FinishOutcome::Completed,
            &optional_clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(completed.status, TaskStatus::Completed);
}

#[test]
fn completion_requires_verified_required_slots_but_not_optional_ones() {
    let (_dir, _path, mut orch, clock, claim) = fixture();
    let redactor = Redactor::empty();
    orch.database_mut()
        .start_delegation(fence(&claim), "req", true, &clock)
        .unwrap();
    let steered = orch
        .database_mut()
        .steer_task(
            "project",
            "task",
            claim.task.version,
            &SteerUpdate {
                from_step: 0,
                invalidated_steps: vec![1],
                invalidated_approvals: vec![],
                note: None,
            },
            &clock,
            &redactor,
        )
        .unwrap()
        .1;
    orch.reconcile_delegation(
        "project",
        "task",
        "req",
        DelegationState::RequiredFailed,
        &clock,
    )
    .unwrap();
    let error = orch
        .database_mut()
        .finish_task(
            "project",
            "task",
            steered.version,
            proof(&claim),
            FinishOutcome::Completed,
            &clock,
            &redactor,
        )
        .unwrap_err();
    assert!(matches!(error, StorageError::DelegationJoinBlocked { .. }));
    assert_eq!(
        OrchestratorError::from(error).label(),
        "delegation_join_blocked"
    );
    let still_running = orch.database().get_task("project", "task").unwrap();
    assert_eq!(still_running.status, TaskStatus::Running);
    assert_eq!(still_running.version, steered.version);
    assert!(
        orch.database()
            .get_lease("project", "task")
            .unwrap()
            .is_some()
    );

    let (_dir2, _path2, mut optional_orch, optional_clock, optional_claim) = fixture();
    optional_orch
        .database_mut()
        .start_delegation(fence(&optional_claim), "opt", false, &optional_clock)
        .unwrap();
    let optional_steered = optional_orch
        .database_mut()
        .steer_task(
            "project",
            "task",
            optional_claim.task.version,
            &SteerUpdate {
                from_step: 0,
                invalidated_steps: vec![1],
                invalidated_approvals: vec![],
                note: None,
            },
            &optional_clock,
            &redactor,
        )
        .unwrap()
        .1;
    optional_orch
        .reconcile_delegation(
            "project",
            "task",
            "opt",
            DelegationState::OptionalFailed,
            &optional_clock,
        )
        .unwrap();
    assert_eq!(
        optional_orch
            .delegation_join("project", "task", &optional_clock)
            .unwrap(),
        DelegationJoin::Clear
    );
    let finished = optional_orch
        .database_mut()
        .finish_task(
            "project",
            "task",
            optional_steered.version,
            proof(&optional_claim),
            FinishOutcome::Completed,
            &optional_clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(finished.status, TaskStatus::Completed);
}
