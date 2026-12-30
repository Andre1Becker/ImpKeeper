use std::cell::Cell;
mod support;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_orchestrator::TaskAuthorityRefs;
use impkeeper_orchestrator::delegation::*;
use impkeeper_security::approvals::ApprovalStore;
use impkeeper_security::audit::AuditLog;
use impkeeper_security::broker::Broker;
use impkeeper_security::policy::RiskTier;
use impkeeper_security::vault::{KdfParams, UnlockMode, Vault};
use impkeeper_storage::{
    CheckpointEvidenceRequest, ClaimedTask, Database, DelegationFence, DelegationJoin,
    DelegationState, FinishOutcome, LeaseProof, StorageError,
};

const NOW: i64 = 1_767_225_600;

struct Tick(std::sync::atomic::AtomicU64);

impl Tick {
    fn advance(&self, seconds: u64) {
        self.0
            .fetch_add(seconds, std::sync::atomic::Ordering::SeqCst);
    }

    fn source(&self) -> impl Fn() -> Instant + Sync + '_ {
        let origin = Instant::now();
        move || origin + Duration::from_secs(self.0.load(std::sync::atomic::Ordering::SeqCst))
    }
}

struct SharedClock(Arc<FixedClock>);

impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

fn budget(tokens: u64, micros_eur: u64, seconds: u32) -> Budget {
    Budget {
        tokens,
        micros_eur,
        seconds,
    }
}

fn assignment(required: bool, budget: Budget) -> Assignment {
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
        risk: RiskTier::R2Modify,
        budget,
    }
}

fn clear_authority() -> DelegationAuthority<'static> {
    DelegationAuthority {
        stores: None,
        refs: TaskAuthorityRefs::default(),
    }
}

fn receipt(id: AssignmentId) -> Claim {
    Claim::Succeeded {
        evidence: vec![Receipt {
            assignment: id,
            criterion: "tests".into(),
            reference: "fixture-receipt".into(),
        }],
    }
}

fn charged(id: AssignmentId, worker: &Worker<'_, '_, '_>) -> Claim {
    worker
        .charge(Usage {
            tokens: 1,
            micros_eur: 0,
        })
        .expect("fixture usage fits the assignment allowance");
    receipt(id)
}

fn fixture() -> (tempfile::TempDir, Database, FixedClock, ClaimedTask) {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut db = Database::open_migrated(
        dir.path().join("db.sqlite"),
        &clock,
        &mut DeterministicRandom::new(4),
    )
    .unwrap();
    support::activate_database(&mut db);
    db.create_task("project", "task", &clock, &redactor)
        .unwrap();
    let claim = db
        .claim_next_task("project", "worker", 30, &clock, &redactor)
        .unwrap()
        .unwrap();
    (dir, db, clock, claim)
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

#[test]
fn nested_slots_persist_parent_depth_and_verify_with_host_accounting() {
    let (dir, mut db, clock, claim) = fixture();
    let tick = Tick(std::sync::atomic::AtomicU64::new(0));
    let now = tick.source();
    let pool = DelegationPool::new(&now);
    let scope = pool.root(budget(100, 0, 60)).unwrap();
    let mut root_assignment = assignment(true, budget(30, 0, 20));
    root_assignment.criteria.push("audit".into());
    let child_assignment = assignment(true, budget(10, 0, 5));
    let authority = clear_authority();
    let check = Database::open(dir.path().join("db.sqlite")).unwrap();
    let child_verified = Cell::new(0);
    let root_verified = Cell::new(0);
    let seen_remaining = Cell::new(None);
    let outcome = scope.run_durable(
        &mut db,
        DurableAssignment {
            fence: fence(&claim),
            slot: "root",
            assignment: &root_assignment,
            authority: &authority,
        },
        &clock,
        |id, _, worker, durable| {
            let row = check
                .get_delegation("project", "task", "root")
                .unwrap()
                .unwrap();
            assert_eq!(row.depth, 1);
            assert_eq!(row.parent_slot, None);
            let nested = durable
                .run(
                    "child",
                    &child_assignment,
                    &authority,
                    |nested_id, _, nested_worker, _| {
                        let row = check
                            .get_delegation("project", "task", "child")
                            .unwrap()
                            .unwrap();
                        assert_eq!(row.depth, 2);
                        assert_eq!(row.parent_slot.as_deref(), Some("root"));
                        assert_eq!(row.state, DelegationState::Started);
                        charged(nested_id, nested_worker)
                    },
                    |_, _, receipt| {
                        child_verified.set(child_verified.get() + 1);
                        (receipt.reference == "fixture-receipt")
                            .then(|| NonZeroU32::new(17).unwrap())
                    },
                )
                .unwrap();
            assert!(matches!(nested, Resolution::Verified(ref receipts) if receipts.len() == 1));
            seen_remaining.set(Some(worker.remaining().tokens));
            let Claim::Succeeded { mut evidence } = charged(id, worker) else {
                unreachable!()
            };
            evidence.insert(
                0,
                Receipt {
                    assignment: id,
                    criterion: "audit".into(),
                    reference: "fixture-audit-canary".into(),
                },
            );
            Claim::Succeeded { evidence }
        },
        |_, _, receipt| {
            root_verified.set(root_verified.get() + 1);
            match (receipt.criterion.as_str(), receipt.reference.as_str()) {
                ("tests", "fixture-receipt") => NonZeroU32::new(29),
                ("audit", "fixture-audit-canary") => NonZeroU32::new(31),
                _ => None,
            }
        },
    );
    assert!(matches!(outcome, Ok(Resolution::Verified(ref receipts))
        if receipts.iter().map(|r| r.criterion.as_str()).eq(["audit", "tests"])));
    assert_eq!(child_verified.get(), 1);
    assert_eq!(root_verified.get(), 2);
    // Root admission debited 30 of 100; nested admission debits 10 of the
    // remaining 30 even though the child only charged 1 against its own scope.
    assert_eq!(seen_remaining.get(), Some(20));
    let slots = db.list_delegations("project", "task", &clock).unwrap();
    assert_eq!(slots.len(), 2);
    let root = slots.iter().find(|slot| slot.slot == "root").unwrap();
    assert_eq!((root.depth, root.parent_slot.clone()), (1, None));
    assert_eq!(root.state, DelegationState::Verified);
    let child = slots.iter().find(|slot| slot.slot == "child").unwrap();
    assert_eq!(
        (child.depth, child.parent_slot.clone()),
        (2, Some("root".into()))
    );
    assert_eq!(child.state, DelegationState::Verified);

    let reopened = Database::open(dir.path().join("db.sqlite")).unwrap();
    assert_eq!(
        reopened.get_task("project", "task").unwrap().version,
        claim.task.version
    );
    for (slot, expected) in [("child", &[17][..]), ("root", &[29, 31][..])] {
        let rows = reopened
            .list_delegation_receipts("project", "task", slot)
            .unwrap();
        assert!(
            rows.iter()
                .map(|r| r.evidence_id.get())
                .eq(expected.iter().copied())
        );
        assert!(
            rows.iter()
                .map(|r| r.criterion_index)
                .eq(0..rows.len() as u32)
        );
        assert!(
            rows.iter()
                .all(|r| r.attempt == claim.attempt.attempt_number)
        );
    }
    let checkpoint = db
        .save_checkpoint_with_evidence(
            CheckpointEvidenceRequest {
                project_id: "project",
                task_id: "task",
                expected_task_version: claim.task.version,
                step: 1,
                state: &serde_json::json!({"fixture": "safe"}),
                slots: &["root", "child"],
            },
            &clock,
            &Redactor::empty(),
        )
        .unwrap();
    let links = reopened
        .checkpoint_with_evidence("project", "task", checkpoint.version)
        .unwrap()
        .unwrap()
        .links;
    assert!(links.iter().map(|l| l.slot.as_str()).eq(["child", "root"]));
    drop((check, reopened, db));
    // Closing the last connection checkpoints the WAL; inspect the actual SQLite bytes.
    let bytes = std::fs::read(dir.path().join("db.sqlite")).unwrap();
    for canary in [
        b"fixture-audit-canary".as_slice(),
        b"fixture-receipt".as_slice(),
    ] {
        assert!(!bytes.windows(canary.len()).any(|window| window == canary));
    }
}

#[test]
fn nested_authority_denial_is_read_only_and_does_not_block_parent() {
    let (dir, mut db, clock, claim) = fixture();
    let tick = Tick(std::sync::atomic::AtomicU64::new(0));
    let now = tick.source();
    let pool = DelegationPool::new(&now);
    let scope = pool.root(budget(40, 0, 60)).unwrap();
    let root_assignment = assignment(true, budget(20, 0, 20));
    let child_assignment = assignment(true, budget(10, 0, 5));
    let clear = clear_authority();
    let missing = DelegationAuthority {
        stores: None,
        refs: TaskAuthorityRefs {
            approval_ids: vec!["missing-approval".into()],
            ..TaskAuthorityRefs::default()
        },
    };
    let check = Database::open(dir.path().join("db.sqlite")).unwrap();
    let child_dispatched = Cell::new(0);
    let child_verified = Cell::new(0);
    let remaining_after = Cell::new(None);
    let outcome = scope.run_durable(
        &mut db,
        DurableAssignment {
            fence: fence(&claim),
            slot: "root",
            assignment: &root_assignment,
            authority: &clear,
        },
        &clock,
        |id, _, worker, durable| {
            let denied = durable.run(
                "denied-child",
                &child_assignment,
                &missing,
                |_, _, _, _| {
                    child_dispatched.set(child_dispatched.get() + 1);
                    Claim::Failed
                },
                |_, _, _| {
                    child_verified.set(child_verified.get() + 1);
                    NonZeroU32::new(1)
                },
            );
            assert!(matches!(
                denied,
                Err(DurableError::Authority("authority_missing"))
            ));
            assert!(
                check
                    .get_delegation("project", "task", "denied-child")
                    .unwrap()
                    .is_none()
            );
            remaining_after.set(Some(worker.remaining().tokens));
            charged(id, worker)
        },
        |_, _, _| NonZeroU32::new(1),
    );
    assert!(matches!(outcome, Ok(Resolution::Verified(_))));
    assert_eq!(child_dispatched.get(), 0);
    assert_eq!(child_verified.get(), 0);
    // Parent scope remaining is its full 20-token assignment allowance: the
    // denied nested dispatch neither debited budget nor reserved a slot.
    assert_eq!(remaining_after.get(), Some(20));
    assert_eq!(
        db.get_delegation("project", "task", "denied-child")
            .unwrap(),
        None
    );
    assert_eq!(
        db.get_task("project", "task").unwrap().status.as_str(),
        "running"
    );
}

fn authority_fixture() -> (
    tempfile::TempDir,
    Database,
    ClaimedTask,
    Arc<FixedClock>,
    Arc<ApprovalStore>,
    Broker,
) {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FixedClock::new(NOW));
    let clock_dyn: Arc<dyn Clock> = Arc::new(SharedClock(clock.clone()));
    let audit =
        Arc::new(AuditLog::open(&dir.path().join("audit.sqlite"), clock_dyn.clone()).unwrap());
    let approvals = Arc::new(ApprovalStore::new(Box::new(SharedClock(clock.clone()))));
    let mut random = DeterministicRandom::new(11);
    let kdf = KdfParams::fixture(&mut random).unwrap();
    let mut vault = Vault::create(
        &dir.path().join("vault.syn"),
        b"fixture-passphrase",
        &mut random,
        clock_dyn.clone(),
        kdf,
        UnlockMode::Manual,
    )
    .unwrap();
    vault
        .put_secret(
            "project",
            "cred-active",
            "api_key",
            "Fixture credential",
            b"CANARY_WP05_FIXTURE_SECRET",
        )
        .unwrap();
    let broker = Broker::new(
        vault,
        approvals.clone(),
        audit,
        clock_dyn,
        Redactor::empty(),
    );
    let mut db = Database::open_migrated(
        dir.path().join("db.sqlite"),
        clock.as_ref(),
        &mut DeterministicRandom::new(4),
    )
    .unwrap();
    support::activate_database(&mut db);
    db.create_task("project", "task", clock.as_ref(), &Redactor::empty())
        .unwrap();
    let claim = db
        .claim_next_task("project", "worker", 30, clock.as_ref(), &Redactor::empty())
        .unwrap()
        .unwrap();
    (dir, db, claim, clock, approvals, broker)
}

#[test]
fn nested_authority_binds_exact_child_slot_scope_read_only() {
    let (_dir, mut db, claim, clock, approvals, broker) = authority_fixture();
    let pool = DelegationPool::new(&Instant::now);
    let scope = pool.root(budget(40, 0, 60)).unwrap();
    let root_assignment = assignment(true, budget(20, 0, 20));
    let child_assignment = assignment(true, budget(10, 0, 5));
    let fence = fence(&claim);
    let child_scope = delegation_approval_scope(&fence, "child-slot", &child_assignment, None);
    let wrong_scope = delegation_approval_scope(&fence, "other-slot", &child_assignment, None);
    let wrong_id = approvals.submit(wrong_scope.clone(), None, false).unwrap();
    approvals
        .approve(&wrong_id, &wrong_scope, "owner", None)
        .unwrap();
    let child_id = approvals.submit(child_scope.clone(), None, true).unwrap();
    approvals
        .approve(&child_id, &child_scope, "owner", None)
        .unwrap();
    let clear = clear_authority();
    let wrong = DelegationAuthority {
        stores: Some(impkeeper_orchestrator::AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        }),
        refs: TaskAuthorityRefs {
            approval_ids: vec![wrong_id.clone()],
            ..TaskAuthorityRefs::default()
        },
    };
    let exact = DelegationAuthority {
        stores: Some(impkeeper_orchestrator::AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        }),
        refs: TaskAuthorityRefs {
            approval_ids: vec![child_id.clone()],
            ..TaskAuthorityRefs::default()
        },
    };
    let dispatched = Cell::new(0);
    let outcome = scope.run_durable(
        &mut db,
        DurableAssignment {
            fence,
            slot: "root",
            assignment: &root_assignment,
            authority: &clear,
        },
        clock.as_ref(),
        |id, _, worker, durable| {
            assert!(matches!(
                durable.run(
                    "wrong-scope-child",
                    &child_assignment,
                    &wrong,
                    |_, _, _, _| {
                        dispatched.set(dispatched.get() + 1);
                        Claim::Failed
                    },
                    |_, _, _| panic!("verified denied nested child"),
                ),
                Err(DurableError::Authority("approval_denied"))
            ));
            let nested = durable
                .run(
                    "child-slot",
                    &child_assignment,
                    &exact,
                    |nested_id, _, nested_worker, _| {
                        dispatched.set(dispatched.get() + 1);
                        charged(nested_id, nested_worker)
                    },
                    |_, _, _| NonZeroU32::new(1),
                )
                .unwrap();
            assert!(matches!(nested, Resolution::Verified(_)));
            charged(id, worker)
        },
        |_, _, _| NonZeroU32::new(1),
    );
    assert!(matches!(outcome, Ok(Resolution::Verified(_))));
    assert_eq!(dispatched.get(), 1);
    assert!(
        db.get_delegation("project", "task", "wrong-scope-child")
            .unwrap()
            .is_none()
    );
    assert_eq!(
        approvals.get(&child_id).unwrap().status,
        impkeeper_security::approvals::ApprovalStatus::Approved {
            decided_by: "owner".into(),
            decided_at: NOW,
            high_assurance: false,
        },
        "nested authority check must not consume the one-time approval"
    );
    assert_eq!(
        broker.credential_state("project", "cred-active"),
        impkeeper_security::broker::CredentialState::Available
    );
}

#[test]
fn depth_and_sticky_violation_precede_nested_reservation_and_debit() {
    let (dir, mut db, clock, claim) = fixture();
    let tick = Tick(std::sync::atomic::AtomicU64::new(0));
    let now = tick.source();
    let pool = DelegationPool::new(&now);
    let scope = pool.root(budget(100, 0, 60)).unwrap();
    let root_assignment = assignment(true, budget(30, 0, 20));
    let child_assignment = assignment(true, budget(10, 0, 5));
    let grandchild_assignment = assignment(true, budget(1, 0, 1));
    let authority = clear_authority();
    let check = Database::open(dir.path().join("db.sqlite")).unwrap();
    let depth_remaining = Cell::new(None);
    let dispatched = Cell::new(0);
    let outcome = scope.run_durable(
        &mut db,
        DurableAssignment {
            fence: fence(&claim),
            slot: "root",
            assignment: &root_assignment,
            authority: &authority,
        },
        &clock,
        |id, _, worker, durable| {
            let nested = durable
                .run(
                    "child",
                    &child_assignment,
                    &authority,
                    |nested_id, _, nested_worker, nested_durable| {
                        assert!(matches!(
                            nested_durable.run(
                                "grandchild",
                                &grandchild_assignment,
                                &authority,
                                |_, _, _, _| {
                                    dispatched.set(dispatched.get() + 1);
                                    Claim::Failed
                                },
                                |_, _, _| panic!("verified depth-rejected slot"),
                            ),
                            Err(DurableError::Admission(Rejection::Depth))
                        ));
                        assert!(
                            check
                                .get_delegation("project", "task", "grandchild")
                                .unwrap()
                                .is_none()
                        );
                        depth_remaining.set(Some(nested_worker.remaining().tokens));
                        charged(nested_id, nested_worker)
                    },
                    |_, _, _| NonZeroU32::new(1),
                )
                .unwrap();
            assert!(matches!(nested, Resolution::Verified(_)));
            charged(id, worker)
        },
        |_, _, _| NonZeroU32::new(1),
    );
    assert!(matches!(outcome, Ok(Resolution::Verified(_))));
    assert_eq!(dispatched.get(), 0);
    // Depth rejection happened before nested admission: scope still holds its
    // full 10-token allowance.
    assert_eq!(depth_remaining.get(), Some(10));

    // A recorded parent violation takes precedence over a nested valid call.
    let tick2 = Tick(std::sync::atomic::AtomicU64::new(0));
    let now2 = tick2.source();
    let pool2 = DelegationPool::new(&now2);
    let scope2 = pool2.root(budget(10, 0, 30)).unwrap();
    let root2 = assignment(true, budget(10, 0, 10));
    let child2 = assignment(true, budget(1, 0, 1));
    let dispatched2 = Cell::new(0);
    let outcome2 = scope2.run_durable(
        &mut db,
        DurableAssignment {
            fence: fence(&claim),
            slot: "violated-root",
            assignment: &root2,
            authority: &authority,
        },
        &clock,
        |id, _, worker, durable| {
            assert_eq!(
                worker.charge(Usage {
                    tokens: 11,
                    micros_eur: 0
                }),
                Err(Rejection::Budget)
            );
            assert!(matches!(
                durable.run(
                    "after-violation",
                    &child2,
                    &authority,
                    |_, _, _, _| {
                        dispatched2.set(dispatched2.get() + 1);
                        Claim::Failed
                    },
                    |_, _, _| panic!("verified after violation"),
                ),
                Err(DurableError::Admission(Rejection::Budget))
            ));
            assert!(
                check
                    .get_delegation("project", "task", "after-violation")
                    .unwrap()
                    .is_none()
            );
            assert_eq!(worker.remaining().tokens, 10);
            receipt(id)
        },
        |_, _, _| panic!("verified violated parent"),
    );
    assert!(matches!(outcome2, Ok(Resolution::RequiredFailed)));
    assert_eq!(dispatched2.get(), 0);
    assert_eq!(
        db.get_delegation("project", "task", "after-violation")
            .unwrap(),
        None
    );
}

#[test]
fn parent_success_requires_required_children_verified_and_contains_optional_root() {
    let (dir, mut db, clock, claim) = fixture();
    let tick = Tick(std::sync::atomic::AtomicU64::new(0));
    let now = tick.source();
    let pool = DelegationPool::new(&now);
    let scope = pool.root(budget(100, 0, 60)).unwrap();
    let authority = clear_authority();
    let check = Database::open(dir.path().join("db.sqlite")).unwrap();

    // Required root + required child failure: the parent's success claim is
    // rejected before verification and the root slot becomes required_failed.
    let required_root = assignment(true, budget(30, 0, 20));
    let required_child = assignment(true, budget(10, 0, 5));
    let parent_verified = Cell::new(0);
    let outcome = scope.run_durable(
        &mut db,
        DurableAssignment {
            fence: fence(&claim),
            slot: "req-root",
            assignment: &required_root,
            authority: &authority,
        },
        &clock,
        |id, _, worker, durable| {
            let nested = durable
                .run(
                    "child-fail",
                    &required_child,
                    &authority,
                    |_, _, _, _| Claim::Failed,
                    |_, _, _| panic!("verified failed child"),
                )
                .unwrap();
            assert_eq!(nested, Resolution::RequiredFailed);
            charged(id, worker)
        },
        |_, _, _| {
            parent_verified.set(parent_verified.get() + 1);
            NonZeroU32::new(1)
        },
    );
    assert_eq!(outcome.unwrap(), Resolution::RequiredFailed);
    assert_eq!(
        parent_verified.get(),
        0,
        "failed child blocks parent verification"
    );
    assert_eq!(
        db.get_delegation("project", "task", "req-root")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::RequiredFailed
    );
    assert_eq!(
        db.get_delegation("project", "task", "child-fail")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::RequiredFailed
    );
    assert_eq!(
        db.delegation_join("project", "task", &clock).unwrap(),
        DelegationJoin::RequiredFailed
    );

    // A required nested failure under an optional root stays contained: the
    // optional root fails, the task join stays clear and completion is allowed.
    let (_dir3, mut db3, clock3, claim3) = fixture();
    let optional_root = assignment(false, budget(20, 0, 20));
    let contained_child = assignment(true, budget(5, 0, 5));
    let contained_verified = Cell::new(0);
    let outcome = scope.run_durable(
        &mut db3,
        DurableAssignment {
            fence: fence(&claim3),
            slot: "opt-root",
            assignment: &optional_root,
            authority: &authority,
        },
        &clock3,
        |id, _, _worker, durable| {
            let nested = durable
                .run(
                    "contained-fail",
                    &contained_child,
                    &authority,
                    |_, _, _, _| Claim::Failed,
                    |_, _, _| panic!("verified failed contained child"),
                )
                .unwrap();
            assert_eq!(nested, Resolution::RequiredFailed);
            receipt(id)
        },
        |_, _, _| {
            contained_verified.set(contained_verified.get() + 1);
            NonZeroU32::new(1)
        },
    );
    assert_eq!(outcome.unwrap(), Resolution::OptionalFailed);
    assert_eq!(contained_verified.get(), 0);
    assert_eq!(
        db3.get_delegation("project", "task", "opt-root")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::OptionalFailed
    );
    assert_eq!(
        db3.get_delegation("project", "task", "contained-fail")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::RequiredFailed
    );
    assert_eq!(
        db3.delegation_join("project", "task", &clock3).unwrap(),
        DelegationJoin::Clear,
        "task-level joins must consider root slots only"
    );
    let finished = db3
        .finish_task(
            "project",
            "task",
            claim3.task.version,
            proof(&claim3),
            FinishOutcome::Completed,
            &clock3,
            &Redactor::empty(),
        )
        .unwrap();
    assert_eq!(finished.status.as_str(), "completed");

    // An optional child failure under a required root does not block the parent.
    let (dir2, mut db2, clock2, claim2) = fixture();
    let check2 = Database::open(dir2.path().join("db.sqlite")).unwrap();
    let required_root2 = assignment(true, budget(20, 0, 20));
    let optional_child = assignment(false, budget(5, 0, 5));
    let outcome = scope.run_durable(
        &mut db2,
        DurableAssignment {
            fence: fence(&claim2),
            slot: "root-ok",
            assignment: &required_root2,
            authority: &authority,
        },
        &clock2,
        |id, _, worker, durable| {
            let nested = durable
                .run(
                    "optional-child-fail",
                    &optional_child,
                    &authority,
                    |_, _, _, _| Claim::Failed,
                    |_, _, _| panic!("verified failed optional child"),
                )
                .unwrap();
            assert_eq!(nested, Resolution::OptionalFailed);
            assert_eq!(
                check2
                    .get_delegation("project", "task", "optional-child-fail")
                    .unwrap()
                    .unwrap()
                    .state,
                DelegationState::OptionalFailed
            );
            charged(id, worker)
        },
        |_, _, _| NonZeroU32::new(1),
    );
    assert!(matches!(outcome, Ok(Resolution::Verified(_))));
    assert_eq!(
        db2.get_delegation("project", "task", "root-ok")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::Verified
    );
    let _ = check;
}

#[test]
fn nested_budget_and_deadline_enforce_parent_allowance() {
    let (dir, mut db, clock, claim) = fixture();
    let tick = Tick(std::sync::atomic::AtomicU64::new(0));
    let now = tick.source();
    let pool = DelegationPool::new(&now);
    let scope = pool.root(budget(10, 0, 30)).unwrap();
    let root_assignment = assignment(true, budget(10, 0, 30));
    let over_budget_child = assignment(true, budget(11, 0, 5));
    let authority = clear_authority();
    let check = Database::open(dir.path().join("db.sqlite")).unwrap();
    let outcome = scope.run_durable(
        &mut db,
        DurableAssignment {
            fence: fence(&claim),
            slot: "root",
            assignment: &root_assignment,
            authority: &authority,
        },
        &clock,
        |id, _, worker, durable| {
            assert!(matches!(
                durable.run(
                    "over-budget",
                    &over_budget_child,
                    &authority,
                    |_, _, _, _| Claim::Failed,
                    |_, _, _| panic!("verified over-budget child"),
                ),
                Err(DurableError::Admission(Rejection::Budget))
            ));
            assert_eq!(worker.remaining().tokens, 10);
            let too_long = assignment(true, budget(1, 0, 31));
            assert!(matches!(
                durable.run(
                    "over-deadline",
                    &too_long,
                    &authority,
                    |_, _, _, _| Claim::Failed,
                    |_, _, _| panic!("verified over-deadline child"),
                ),
                Err(DurableError::Admission(Rejection::Deadline))
            ));
            assert_eq!(worker.remaining().tokens, 10);
            assert!(
                check
                    .get_delegation("project", "task", "over-budget")
                    .unwrap()
                    .is_none()
            );
            assert!(
                check
                    .get_delegation("project", "task", "over-deadline")
                    .unwrap()
                    .is_none()
            );
            charged(id, worker)
        },
        |_, _, _| NonZeroU32::new(1),
    );
    assert!(matches!(outcome, Ok(Resolution::Verified(_))));

    // Child deadline expiry turns the child into required_failed and blocks the
    // parent's success claim before receipt verification.
    let tick2 = Tick(std::sync::atomic::AtomicU64::new(0));
    let now2 = tick2.source();
    let pool2 = DelegationPool::new(&now2);
    let scope2 = pool2.root(budget(20, 0, 30)).unwrap();
    let root2 = assignment(true, budget(20, 0, 10));
    let child2 = assignment(true, budget(5, 0, 5));
    let parent_verified = Cell::new(0);
    let outcome = scope2.run_durable(
        &mut db,
        DurableAssignment {
            fence: fence(&claim),
            slot: "deadline-root",
            assignment: &root2,
            authority: &authority,
        },
        &clock,
        |id, _, worker, durable| {
            let nested = durable
                .run(
                    "deadline-child",
                    &child2,
                    &authority,
                    |nested_id, _, _, _| {
                        tick2.advance(5);
                        receipt(nested_id)
                    },
                    |_, _, _| panic!("verified late child"),
                )
                .unwrap();
            assert_eq!(nested, Resolution::RequiredFailed);
            charged(id, worker)
        },
        |_, _, _| {
            parent_verified.set(parent_verified.get() + 1);
            NonZeroU32::new(1)
        },
    );
    assert_eq!(outcome.unwrap(), Resolution::RequiredFailed);
    assert_eq!(parent_verified.get(), 0);
    assert_eq!(
        db.get_delegation("project", "task", "deadline-child")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::RequiredFailed
    );
    assert_eq!(
        db.get_delegation("project", "task", "deadline-root")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::RequiredFailed
    );
}

#[test]
fn settlement_and_reconciliation_enforce_children_join() {
    let (_dir, mut db, clock, claim) = fixture();
    let root_fence = fence(&claim);
    db.start_delegation(root_fence, "root", true, &clock)
        .unwrap();
    db.start_nested_delegation(root_fence, "root", "child", true, &clock)
        .unwrap();
    assert!(
        matches!(
            db.settle_delegation(root_fence, "root", DelegationState::Verified, &clock),
            Err(StorageError::DelegationConflict)
        ),
        "a started child blocks parent verification"
    );
    assert!(
        matches!(
            db.settle_delegation(root_fence, "root", DelegationState::RequiredFailed, &clock),
            Err(StorageError::DelegationConflict)
        ),
        "any started child blocks parent settlement"
    );
    db.settle_delegation(root_fence, "child", DelegationState::RequiredFailed, &clock)
        .unwrap();
    assert!(
        matches!(
            db.settle_delegation(root_fence, "root", DelegationState::Verified, &clock),
            Err(StorageError::DelegationConflict)
        ),
        "required failed child blocks parent verification"
    );
    db.settle_delegation(root_fence, "root", DelegationState::RequiredFailed, &clock)
        .unwrap();
    assert!(
        matches!(
            db.start_nested_delegation(root_fence, "root", "late-child", true, &clock),
            Err(StorageError::DelegationConflict)
        ),
        "a settled parent cannot start children"
    );
    assert!(matches!(
        db.start_nested_delegation(root_fence, "missing", "orphan", true, &clock),
        Err(StorageError::DelegationNotFound)
    ));
    assert!(matches!(
        db.start_nested_delegation(root_fence, "root", "root", true, &clock),
        Err(StorageError::DelegationConflict)
    ));

    // Reconciliation follows the same child join and requires children first.
    let (dir2, mut db2, clock2, claim2) = fixture();
    let fence2 = fence(&claim2);
    db2.start_delegation(fence2, "r-root", true, &clock2)
        .unwrap();
    clock2.advance(1);
    db2.start_nested_delegation(fence2, "r-root", "r-child", true, &clock2)
        .unwrap();
    clock2.advance(1);
    db2.start_nested_delegation(fence2, "r-root", "r-child-2", false, &clock2)
        .unwrap();
    clock2.advance(40);
    let interrupted = db2
        .list_interrupted_delegations("project", &clock2)
        .unwrap();
    let names: Vec<&str> = interrupted.iter().map(|slot| slot.slot.as_str()).collect();
    assert_eq!(names, vec!["r-root", "r-child", "r-child-2"]);
    assert_eq!(interrupted[0].parent_slot, None);
    assert_eq!(interrupted[1].parent_slot.as_deref(), Some("r-root"));
    assert_eq!(interrupted[2].depth, 2);
    assert!(matches!(
        db2.reconcile_delegation(
            "project",
            "task",
            "r-root",
            DelegationState::Verified,
            &clock2
        ),
        Err(StorageError::DelegationConflict)
    ));
    db2.reconcile_delegation(
        "project",
        "task",
        "r-child-2",
        DelegationState::OptionalFailed,
        &clock2,
    )
    .unwrap();
    assert!(
        matches!(
            db2.reconcile_delegation(
                "project",
                "task",
                "r-root",
                DelegationState::Verified,
                &clock2
            ),
            Err(StorageError::DelegationConflict)
        ),
        "started required child still blocks"
    );
    db2.reconcile_delegation(
        "project",
        "task",
        "r-child",
        DelegationState::RequiredFailed,
        &clock2,
    )
    .unwrap();
    assert!(matches!(
        db2.reconcile_delegation(
            "project",
            "task",
            "r-root",
            DelegationState::Verified,
            &clock2
        ),
        Err(StorageError::DelegationConflict)
    ));
    let reconciled = db2
        .reconcile_delegation(
            "project",
            "task",
            "r-root",
            DelegationState::RequiredFailed,
            &clock2,
        )
        .unwrap();
    assert_eq!(
        (reconciled.state, reconciled.depth),
        (DelegationState::RequiredFailed, 1)
    );
    let _ = (dir2, clock);
}

#[test]
fn direct_started_child_prevents_parent_verification_and_settlement() {
    let (dir, mut db, clock, claim) = fixture();
    let tick = Tick(std::sync::atomic::AtomicU64::new(0));
    let now = tick.source();
    let pool = DelegationPool::new(&now);
    let scope = pool.root(budget(20, 0, 60)).unwrap();
    let root_assignment = assignment(true, budget(10, 0, 20));
    let authority = clear_authority();
    let fence = fence(&claim);
    let verified = Cell::new(0);
    let outcome = scope.run_durable(
        &mut db,
        DurableAssignment {
            fence,
            slot: "root",
            assignment: &root_assignment,
            authority: &authority,
        },
        &clock,
        |id, _, worker, _| {
            let mut other = Database::open(dir.path().join("db.sqlite")).unwrap();
            other
                .start_nested_delegation(fence, "root", "direct-child", true, &clock)
                .unwrap();
            charged(id, worker)
        },
        |_, _, _| {
            verified.set(verified.get() + 1);
            NonZeroU32::new(1)
        },
    );
    assert!(
        matches!(
            outcome,
            Err(DurableError::Storage(StorageError::DelegationConflict))
        ),
        "a started child blocks parent settlement fail-closed"
    );
    assert_eq!(
        verified.get(),
        0,
        "success claim must fail before verification"
    );
    assert_eq!(
        db.get_delegation("project", "task", "root")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::Started
    );
    assert_eq!(
        db.get_delegation("project", "task", "direct-child")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::Started
    );
}

#[test]
fn schema_six_upgrades_root_slots_and_keeps_old_guards() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let raw = rusqlite::Connection::open(&path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in impkeeper_storage::MIGRATIONS
        .iter()
        .filter(|entry| entry.version <= 6)
    {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    drop(raw);
    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut db = Database::open(&path).unwrap();
    db.create_task("project", "legacy-task", &clock, &redactor)
        .unwrap();
    let claim = support::legacy_claim(
        &mut db,
        &path,
        ("project", "legacy-task"),
        "worker",
        30,
        &clock,
        &redactor,
    );
    let fence = fence(&claim);
    db.start_delegation(fence, "legacy-root", true, &clock)
        .unwrap();
    assert_eq!(db.schema_version().unwrap(), 6);
    // Pre-migration schema-6 join guard works without the parent_slot column.
    assert!(matches!(
        db.finish_task(
            "project",
            "legacy-task",
            claim.task.version,
            proof(&claim),
            FinishOutcome::Completed,
            &clock,
            &redactor,
        ),
        Err(StorageError::DelegationJoinBlocked { .. })
    ));
    db.settle_delegation(fence, "legacy-root", DelegationState::Verified, &clock)
        .unwrap();
    db.start_delegation(fence, "legacy-open", true, &clock)
        .unwrap();
    let listed = db
        .list_delegations("project", "legacy-task", &clock)
        .unwrap();
    assert_eq!(listed.len(), 2);
    assert!(
        listed
            .iter()
            .all(|slot| slot.depth == 1 && slot.parent_slot.is_none())
    );
    assert!(
        db.list_interrupted_delegations("project", &clock)
            .unwrap()
            .is_empty()
    );
    clock.advance(31);
    db.reclaim_stale_lease("project", "legacy-task", &clock, &redactor)
        .unwrap();
    // The pre-setup schema cannot claim; migrate and activate first.
    assert!(matches!(
        db.claim_next_task("project", "worker-2", 30, &clock, &redactor),
        Err(StorageError::SetupIncomplete)
    ));
    let applied = db.migrate(&clock).unwrap();
    assert_eq!(applied.len(), 45);
    assert_eq!(applied[0].name, "0007_nested_delegation");
    assert_eq!(applied[1].name, "0008_delegation_evidence");
    assert_eq!(applied[2].name, "0009_competing_writes");
    assert_eq!(applied[3].name, "0010_loop_detection");
    assert_eq!(applied[4].name, "0011_triggers_scheduler");
    assert_eq!(applied[5].name, "0012_emergency_stop");
    assert_eq!(applied[6].name, "0013_session_handover");
    assert_eq!(applied[7].name, "0014_eta");
    assert_eq!(applied[8].name, "0015_quota_failover");
    assert_eq!(applied[9].name, "0016_route_scope_policy");
    assert_eq!(applied[10].name, "0017_route_health_clock");
    assert_eq!(applied[11].name, "0018_context_engine");
    assert_eq!(applied[12].name, "0019_context_profiles");
    assert_eq!(applied[13].name, "0020_context_inspector_cache");
    assert_eq!(applied[14].name, "0021_project_knowledge");
    assert_eq!(applied[15].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[16].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[17].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[18].name, "0025_knowledge_telemetry");
    assert_eq!(applied[19].name, "0026_extensions");
    assert_eq!(applied[21].name, "0028_extension_workers");
    assert_eq!(applied[22].version, 29);
    assert_eq!(applied[22].name, "0029_extension_hooks_workflows");
    assert_eq!(
        db.schema_version().unwrap(),
        i64::from(impkeeper_core::DB_SCHEMA_VERSION)
    );
    support::activate_database(&mut db);
    assert!(
        db.claim_next_task("project", "worker-2", 30, &clock, &redactor)
            .unwrap()
            .is_none(),
        "claim guard skips required started slots"
    );
    let interrupted = db.list_interrupted_delegations("project", &clock).unwrap();
    assert_eq!(interrupted.len(), 1);
    assert_eq!(interrupted[0].slot, "legacy-open");
    assert_eq!(interrupted[0].depth, 1);
    assert_eq!(interrupted[0].parent_slot, None);
    db.reconcile_delegation(
        "project",
        "legacy-task",
        "legacy-open",
        DelegationState::Verified,
        &clock,
    )
    .unwrap();
    let reclaimed = db
        .claim_next_task("project", "worker-2", 30, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(reclaimed.task.task_id, "legacy-task");
    for (slot, expected) in [
        ("legacy-root", DelegationState::Verified),
        ("legacy-open", DelegationState::Verified),
    ] {
        let legacy = db
            .get_delegation("project", "legacy-task", slot)
            .unwrap()
            .unwrap();
        assert_eq!(legacy.depth, 1);
        assert_eq!(legacy.parent_slot, None);
        assert_eq!(legacy.state, expected);
    }
}

#[test]
fn nested_start_rejects_duplicate_and_mismatched_parent_slots() {
    let (_dir, mut db, clock, claim) = fixture();
    let root_fence = fence(&claim);
    db.start_delegation(root_fence, "root", true, &clock)
        .unwrap();
    db.start_nested_delegation(root_fence, "root", "child", true, &clock)
        .unwrap();
    assert!(matches!(
        db.start_nested_delegation(root_fence, "root", "child", true, &clock),
        Err(StorageError::DelegationConflict)
    ));

    // A parent slot recorded under an older attempt/lease rejects a new fence.
    let (_dir2, mut db2, clock2, claim2) = fixture();
    let old_fence = fence(&claim2);
    db2.start_delegation(old_fence, "old-opt", false, &clock2)
        .unwrap();
    clock2.advance(31);
    db2.reclaim_stale_lease("project", "task", &clock2, &Redactor::empty())
        .unwrap();
    let next = db2
        .claim_next_task("project", "worker-2", 30, &clock2, &Redactor::empty())
        .unwrap()
        .unwrap();
    let next_fence = fence(&next);
    assert!(matches!(
        db2.start_nested_delegation(next_fence, "old-opt", "stale-child", true, &clock2),
        Err(StorageError::DelegationConflict)
    ));
    assert!(
        db2.get_delegation("project", "task", "stale-child")
            .unwrap()
            .is_none()
    );
}

#[test]
fn delegation_depth_has_fixed_orchestrator_label() {
    use impkeeper_orchestrator::OrchestratorError;
    assert_eq!(
        OrchestratorError::Storage(StorageError::DelegationDepth).label(),
        "delegation_depth"
    );
}

#[test]
fn migration_six_to_seven_preserves_root_and_enables_nested() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let raw = rusqlite::Connection::open(&path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in impkeeper_storage::MIGRATIONS
        .iter()
        .filter(|entry| entry.version <= 6)
    {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    drop(raw);
    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut db = Database::open(&path).unwrap();
    db.create_task("project", "task", &clock, &redactor)
        .unwrap();
    let claim = support::legacy_claim(
        &mut db,
        &path,
        ("project", "task"),
        "worker",
        30,
        &clock,
        &redactor,
    );
    let fence = fence(&claim);
    db.start_delegation(fence, "root", true, &clock).unwrap();
    assert!(
        matches!(
            db.start_nested_delegation(fence, "root", "child", true, &clock),
            Err(StorageError::InvalidInput(_))
        ),
        "nested start fails closed before schema 7"
    );
    let applied = db.migrate(&clock).unwrap();
    assert_eq!(applied.len(), 45);
    assert_eq!(applied[0].name, "0007_nested_delegation");
    assert_eq!(applied[1].name, "0008_delegation_evidence");
    assert_eq!(applied[2].name, "0009_competing_writes");
    assert_eq!(applied[3].name, "0010_loop_detection");
    assert_eq!(applied[4].name, "0011_triggers_scheduler");
    assert_eq!(applied[5].name, "0012_emergency_stop");
    assert_eq!(applied[6].name, "0013_session_handover");
    assert_eq!(applied[7].name, "0014_eta");
    assert_eq!(applied[8].name, "0015_quota_failover");
    assert_eq!(applied[9].name, "0016_route_scope_policy");
    assert_eq!(applied[10].name, "0017_route_health_clock");
    assert_eq!(applied[11].name, "0018_context_engine");
    assert_eq!(applied[12].name, "0019_context_profiles");
    assert_eq!(applied[13].name, "0020_context_inspector_cache");
    assert_eq!(applied[14].name, "0021_project_knowledge");
    assert_eq!(applied[15].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[16].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[17].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[18].name, "0025_knowledge_telemetry");
    assert_eq!(applied[19].name, "0026_extensions");
    assert_eq!(applied[21].name, "0028_extension_workers");
    assert_eq!(applied[22].version, 29);
    assert_eq!(applied[22].name, "0029_extension_hooks_workflows");
    let root = db
        .get_delegation("project", "task", "root")
        .unwrap()
        .unwrap();
    assert_eq!((root.depth, root.parent_slot), (1, None));
    db.start_nested_delegation(fence, "root", "child", true, &clock)
        .unwrap();
    let child = db
        .get_delegation("project", "task", "child")
        .unwrap()
        .unwrap();
    assert_eq!(
        (child.depth, child.parent_slot.as_deref()),
        (2, Some("root"))
    );
    assert!(matches!(
        db.start_nested_delegation(fence, "child", "grandchild", true, &clock),
        Err(StorageError::DelegationDepth)
    ));
    assert!(
        db.get_delegation("project", "task", "grandchild")
            .unwrap()
            .is_none()
    );
}
