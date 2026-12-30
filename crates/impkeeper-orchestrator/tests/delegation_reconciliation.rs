use std::collections::HashMap;
mod support;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::Instant;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::TaskStatus;
use impkeeper_orchestrator::delegation::{
    Assignment, AssignmentId, Budget, Claim, DelegationAuthority, DelegationPool,
    DurableAssignment, DurableError, Receipt, Resolution, Usage, Worker,
};
use impkeeper_orchestrator::{
    DelegationJoin, Orchestrator, OrchestratorError, SteerUpdate, TaskRevalidation,
};
use impkeeper_storage::{
    ClaimedTask, DelegationState, EffectReceiver, FinishOutcome, LeaseProof, ReadBack,
    ReceiverError, StorageError,
};
use serde_json::Value;

fn budget() -> Budget {
    Budget {
        tokens: 10,
        micros_eur: 0,
        seconds: 5,
    }
}

fn assignment(required: bool) -> Assignment {
    Assignment {
        specialist: "reviewer".into(),
        objective: "fixture-review".into(),
        scope: "test-scope".into(),
        model_policy: "fixture-model".into(),
        tool_policy: "read-only".into(),
        inputs: vec![],
        dependencies: vec![],
        criteria: vec!["tests".into()],
        required,
        expensive: false,
        risk: impkeeper_security::policy::RiskTier::R2Modify,
        budget: budget(),
    }
}

fn success(id: AssignmentId, worker: &Worker<'_, '_, '_>) -> Claim {
    worker
        .charge(Usage {
            tokens: 1,
            micros_eur: 0,
        })
        .expect("fixture usage fits the assignment allowance");
    Claim::Succeeded {
        evidence: vec![Receipt {
            assignment: id,
            criterion: "tests".into(),
            reference: "fixture-receipt".into(),
        }],
    }
}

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

fn fence(claim: &ClaimedTask) -> impkeeper_storage::DelegationFence<'_> {
    impkeeper_storage::DelegationFence::from_claim(claim).unwrap()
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

#[test]
fn lists_interrupted_slots_and_reconciles_only_by_explicit_host_outcome() {
    let (dir, path, mut orch, clock, claim) = fixture();
    let redactor = Redactor::empty();

    orch.database_mut()
        .start_delegation(fence(&claim), "active", true, &clock)
        .unwrap();
    orch.database_mut()
        .start_delegation(fence(&claim), "settled", false, &clock)
        .unwrap();
    orch.database_mut()
        .settle_delegation(fence(&claim), "settled", DelegationState::Verified, &clock)
        .unwrap();

    let slots = orch.list_delegations("project", "task", &clock).unwrap();
    assert_eq!(slots.len(), 2);
    assert_eq!(slots[0].slot, "active");
    assert_eq!(slots[0].state, DelegationState::Started);
    assert!(!slots[0].interrupted);
    assert_eq!(slots[1].slot, "settled");
    assert_eq!(slots[1].state, DelegationState::Verified);
    assert!(!slots[1].interrupted);
    assert_eq!(slots[1].finished_at, Some(100));

    let error = orch
        .reconcile_delegation(
            "project",
            "task",
            "active",
            DelegationState::Verified,
            &clock,
        )
        .expect_err("current fence must use normal settlement");
    assert!(matches!(
        error,
        OrchestratorError::Storage(StorageError::DelegationConflict)
    ));
    assert_eq!(error.label(), "delegation_conflict");

    clock.advance(10);
    drop(orch);
    let mut orch = open(&path, &clock);

    let slots = orch.list_delegations("project", "task", &clock).unwrap();
    assert_eq!(slots[0].slot, "active");
    assert!(slots[0].interrupted);
    assert_eq!(slots[0].state, DelegationState::Started);
    let interrupted = orch
        .list_interrupted_delegations("project", &clock)
        .unwrap();
    assert_eq!(interrupted.len(), 1);
    assert_eq!(interrupted[0].slot, "active");
    assert_eq!(interrupted[0].attempt, claim.attempt.attempt_number);
    assert_eq!(interrupted[0].task_version, claim.task.version);
    assert_eq!(interrupted[0].lease_epoch, claim.lease.lease_epoch);
    assert_eq!(interrupted[0].lease_owner, "worker");

    let mut checks = HashMap::new();
    checks.insert("task".to_string(), TaskRevalidation::all_clear());
    let mut receiver = NoopReceiver;
    let report = orch
        .recover("project", &mut receiver, &checks, None, &clock, &redactor)
        .unwrap();
    assert_eq!(report.resumed, Vec::new());
    assert_eq!(report.blocked.len(), 1);
    assert_eq!(report.blocked[0].task_id, "task");
    assert_eq!(report.blocked[0].status, TaskStatus::Blocked);
    assert_eq!(report.blocked[0].reason, "delegation_interrupted_required");
    let after_recovery = orch.list_delegations("project", "task", &clock).unwrap();
    assert_eq!(after_recovery[0].state, DelegationState::Started);
    assert!(after_recovery[0].interrupted);
    assert_eq!(after_recovery[1].state, DelegationState::Verified);

    let task_before = orch.database().get_task("project", "task").unwrap();
    assert_eq!(task_before.status, TaskStatus::Blocked);
    assert_eq!(
        task_before.wait_reason.as_deref(),
        Some("delegation_interrupted_required")
    );
    let events_before = event_count(&orch, "project", "task");
    let reconciled = orch
        .reconcile_delegation(
            "project",
            "task",
            "active",
            DelegationState::Verified,
            &clock,
        )
        .unwrap();
    assert_eq!(reconciled.state, DelegationState::Verified);
    assert!(!reconciled.interrupted);
    assert_eq!(reconciled.finished_at, Some(110));
    assert_eq!(
        orch.database().get_task("project", "task").unwrap(),
        task_before
    );
    assert_eq!(
        event_count(&orch, "project", "task"),
        events_before,
        "ledger reconciliation must not change task state or events"
    );
    assert!(
        orch.list_interrupted_delegations("project", &clock)
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        orch.reconcile_delegation(
            "project",
            "task",
            "active",
            DelegationState::Verified,
            &clock
        ),
        Err(OrchestratorError::Storage(StorageError::DelegationConflict))
    ));
    assert_eq!(
        orch.delegation_join("project", "task", &clock).unwrap(),
        DelegationJoin::Clear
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
    let origin = Instant::now();
    let now = || origin;
    let pool = DelegationPool::new(&now);
    let scope = pool
        .root(Budget {
            tokens: 40,
            seconds: 30,
            ..budget()
        })
        .unwrap();
    let required = assignment(true);
    let authority = DelegationAuthority {
        stores: None,
        refs: impkeeper_orchestrator::TaskAuthorityRefs::default(),
    };
    assert!(matches!(
        scope.run_durable(
            orch.database_mut(),
            DurableAssignment {
                fence: fence(&next),
                slot: "active",
                assignment: &required,
                authority: &authority,
            },
            &clock,
            |_, _, _, _| panic!("started slot replayed"),
            |_, _, _| panic!("verified"),
        ),
        Err(DurableError::Storage(StorageError::DelegationConflict))
    ));
    let replacement = scope
        .run_durable(
            orch.database_mut(),
            DurableAssignment {
                fence: fence(&next),
                slot: "new-work",
                assignment: &required,
                authority: &authority,
            },
            &clock,
            |id, _, worker, _| success(id, worker),
            |_, _, receipt| {
                (receipt.reference == "fixture-receipt").then(|| NonZeroU32::new(1).unwrap())
            },
        )
        .unwrap();
    assert!(matches!(replacement, Resolution::Verified(_)));
    drop(dir);
}

#[test]
fn reconciliation_rejects_current_fences_wrong_scope_and_incompatible_outcomes() {
    let (_dir, _path, mut orch, clock, claim) = fixture();
    orch.database_mut()
        .start_delegation(fence(&claim), "req", true, &clock)
        .unwrap();
    orch.database_mut()
        .start_delegation(fence(&claim), "opt", false, &clock)
        .unwrap();

    assert!(matches!(
        orch.reconcile_delegation("project", "task", "req", DelegationState::Verified, &clock),
        Err(OrchestratorError::Storage(StorageError::DelegationConflict))
    ));
    assert!(matches!(
        orch.reconcile_delegation(
            "project",
            "task",
            "bad slot",
            DelegationState::Verified,
            &clock
        ),
        Err(OrchestratorError::Storage(StorageError::InvalidInput(_)))
    ));
    assert!(matches!(
        orch.reconcile_delegation(
            "project",
            "task",
            "missing",
            DelegationState::Verified,
            &clock
        ),
        Err(OrchestratorError::Storage(StorageError::DelegationNotFound))
    ));
    assert!(matches!(
        orch.reconcile_delegation("other", "task", "req", DelegationState::Verified, &clock),
        Err(OrchestratorError::Storage(
            StorageError::ProjectMismatch { .. }
        ))
    ));
    assert!(matches!(
        orch.list_delegations("other", "task", &clock),
        Err(OrchestratorError::Storage(
            StorageError::ProjectMismatch { .. }
        ))
    ));
    let redactor = Redactor::empty();
    orch.database_mut()
        .create_task("other-project", "other-task", &clock, &redactor)
        .unwrap();
    let other_claim = orch
        .claim_next("other-project", "worker-other", 10, &clock, &redactor)
        .unwrap()
        .unwrap();
    orch.database_mut()
        .start_delegation(fence(&other_claim), "other-slot", true, &clock)
        .unwrap();
    orch.database_mut()
        .finish_task(
            "other-project",
            "other-task",
            other_claim.task.version,
            proof(&other_claim),
            FinishOutcome::Failed {
                reason: "fixture_failure",
            },
            &clock,
            &redactor,
        )
        .unwrap();

    clock.advance(10);
    assert!(matches!(
        orch.reconcile_delegation("project", "task", "req", DelegationState::Started, &clock),
        Err(OrchestratorError::Storage(StorageError::DelegationConflict))
    ));
    assert!(matches!(
        orch.reconcile_delegation(
            "project",
            "task",
            "req",
            DelegationState::OptionalFailed,
            &clock
        ),
        Err(OrchestratorError::Storage(StorageError::DelegationConflict))
    ));
    assert!(matches!(
        orch.reconcile_delegation(
            "project",
            "task",
            "opt",
            DelegationState::RequiredFailed,
            &clock
        ),
        Err(OrchestratorError::Storage(StorageError::DelegationConflict))
    ));
    let before = orch.list_delegations("project", "task", &clock).unwrap();
    assert!(before.iter().all(|slot| slot.interrupted));
    assert!(matches!(
        orch.reconcile_delegation(
            "project",
            "task",
            "req",
            DelegationState::RequiredFailed,
            &clock
        ),
        Ok(ref slot) if slot.state == DelegationState::RequiredFailed && slot.finished_at == Some(110)
    ));
    assert!(matches!(
        orch.reconcile_delegation(
            "project",
            "task",
            "opt",
            DelegationState::OptionalFailed,
            &clock
        ),
        Ok(ref slot) if slot.state == DelegationState::OptionalFailed
    ));
    assert!(
        orch.list_interrupted_delegations("project", &clock)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        orch.list_interrupted_delegations("other-project", &clock)
            .unwrap()
            .len(),
        1,
        "project listing must not leak another project's slots"
    );
}

#[test]
fn version_mismatch_and_closed_attempt_mark_started_slots_interrupted() {
    let (_dir, _path, mut orch, clock, claim) = fixture();
    orch.database_mut()
        .start_delegation(fence(&claim), "versioned", true, &clock)
        .unwrap();
    orch.database_mut()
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
            &Redactor::empty(),
        )
        .unwrap();
    let slots = orch.list_delegations("project", "task", &clock).unwrap();
    assert_eq!(slots[0].state, DelegationState::Started);
    assert!(slots[0].interrupted, "version change invalidates the fence");
    let lease_before = orch.database().get_lease("project", "task").unwrap();
    let checkpoint_before = orch
        .database()
        .latest_checkpoint_version("project", "task")
        .unwrap();
    let reconciled = orch
        .reconcile_delegation(
            "project",
            "task",
            "versioned",
            DelegationState::Verified,
            &clock,
        )
        .unwrap();
    assert_eq!(reconciled.state, DelegationState::Verified);
    assert_eq!(
        orch.database().get_lease("project", "task").unwrap(),
        lease_before
    );
    assert_eq!(
        orch.database()
            .latest_checkpoint_version("project", "task")
            .unwrap(),
        checkpoint_before
    );
    let task = orch.database().get_task("project", "task").unwrap();
    assert_eq!(task.status.as_str(), "running");
    assert_eq!(task.steering_version, 1);

    let redactor = Redactor::empty();
    orch.database_mut()
        .create_task("project", "task-b", &clock, &redactor)
        .unwrap();
    let claim_b = orch
        .claim_next("project", "worker-b", 10, &clock, &redactor)
        .unwrap()
        .unwrap();
    orch.database_mut()
        .start_delegation(fence(&claim_b), "attempt", true, &clock)
        .unwrap();
    let failed = orch
        .database_mut()
        .finish_task(
            "project",
            "task-b",
            claim_b.task.version,
            proof(&claim_b),
            FinishOutcome::Failed {
                reason: "fixture_failure",
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(matches!(
        orch.list_delegations("project", "task-b", &clock)
            .unwrap()
            .first()
            .map(|slot| slot.interrupted),
        Some(true)
    ));
    orch.database_mut()
        .retry_task("project", "task-b", failed.version, None, &clock, &redactor)
        .unwrap();
    let slots = orch.list_delegations("project", "task-b", &clock).unwrap();
    assert_eq!(slots[0].attempt, 1);
    assert!(slots[0].interrupted);
    let interrupted = orch
        .list_interrupted_delegations("project", &clock)
        .unwrap();
    assert_eq!(interrupted.len(), 1);
    assert_eq!(interrupted[0].task_id, "task-b");
    assert_eq!(
        orch.reconcile_delegation(
            "project",
            "task-b",
            "attempt",
            DelegationState::RequiredFailed,
            &clock
        )
        .unwrap()
        .state,
        DelegationState::RequiredFailed
    );
}

#[test]
fn listings_are_ordered_scoped_and_reject_missing_or_settled_slots() {
    let (_dir, _path, mut orch, clock, claim) = fixture();
    let redactor = Redactor::empty();
    orch.database_mut()
        .start_delegation(fence(&claim), "zeta", true, &clock)
        .unwrap();
    orch.database_mut()
        .start_delegation(fence(&claim), "alpha", true, &clock)
        .unwrap();
    orch.database_mut()
        .start_delegation(fence(&claim), "settled", true, &clock)
        .unwrap();
    orch.database_mut()
        .settle_delegation(
            fence(&claim),
            "settled",
            DelegationState::RequiredFailed,
            &clock,
        )
        .unwrap();
    clock.advance(1);
    orch.database_mut()
        .start_delegation(fence(&claim), "later", true, &clock)
        .unwrap();
    let ordered = orch
        .list_delegations("project", "task", &clock)
        .unwrap()
        .into_iter()
        .map(|slot| slot.slot)
        .collect::<Vec<_>>();
    assert_eq!(ordered, ["alpha", "settled", "zeta", "later"]);
    assert!(matches!(
        orch.reconcile_delegation(
            "project",
            "task",
            "settled",
            DelegationState::Verified,
            &clock
        ),
        Err(OrchestratorError::Storage(StorageError::DelegationConflict))
    ));

    orch.database_mut()
        .create_task("project", "task-b", &clock, &redactor)
        .unwrap();
    let claim_b = orch
        .claim_next("project", "worker-b", 10, &clock, &redactor)
        .unwrap()
        .unwrap();
    orch.database_mut()
        .start_delegation(fence(&claim_b), "b-slot", true, &clock)
        .unwrap();
    assert!(matches!(
        orch.reconcile_delegation(
            "project",
            "task-b",
            "zeta",
            DelegationState::Verified,
            &clock
        ),
        Err(OrchestratorError::Storage(StorageError::DelegationNotFound))
    ));
    let sibling = orch.list_delegations("project", "task-b", &clock).unwrap();
    assert_eq!(sibling.len(), 1);
    assert_eq!(sibling[0].slot, "b-slot");
    orch.database_mut()
        .finish_task(
            "project",
            "task-b",
            claim_b.task.version,
            proof(&claim_b),
            FinishOutcome::Failed {
                reason: "fixture_failure",
            },
            &clock,
            &redactor,
        )
        .unwrap();
    clock.advance(9);
    let interrupted = orch
        .list_interrupted_delegations("project", &clock)
        .unwrap()
        .into_iter()
        .map(|slot| (slot.task_id, slot.slot))
        .collect::<Vec<_>>();
    assert_eq!(
        interrupted,
        [
            ("task".to_string(), "alpha".to_string()),
            ("task".to_string(), "zeta".to_string()),
            ("task".to_string(), "later".to_string()),
            ("task-b".to_string(), "b-slot".to_string()),
        ]
    );
}
