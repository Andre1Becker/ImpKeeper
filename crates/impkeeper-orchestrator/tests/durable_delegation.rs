use std::num::NonZeroU32;
mod support;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_orchestrator::delegation::*;
use impkeeper_storage::{
    ClaimedTask, Database, DelegationFence, DelegationState, LeaseProof, StorageError,
};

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

fn clear_authority() -> DelegationAuthority<'static> {
    DelegationAuthority {
        stores: None,
        refs: impkeeper_orchestrator::TaskAuthorityRefs::default(),
    }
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
        .claim_next_task("project", "worker", 10, &clock, &redactor)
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

#[test]
fn reserves_before_callback_and_records_host_verified_outcomes() {
    let (dir, mut db, clock, claim) = fixture();
    let pool = DelegationPool::new(&Instant::now);
    let scope = pool
        .root(Budget {
            tokens: 40,
            seconds: 30,
            ..budget()
        })
        .unwrap();
    let a = assignment(true);
    let authority = clear_authority();
    let check = Database::open(dir.path().join("db.sqlite")).unwrap();
    let job = |slot| DurableAssignment {
        fence: fence(&claim),
        slot,
        assignment: &a,
        authority: &authority,
    };
    assert!(matches!(
        scope.run_durable(
            &mut db,
            job("review"),
            &clock,
            |id, _, worker, _| {
                let row = check
                    .get_delegation("project", "task", "review")
                    .unwrap()
                    .unwrap();
                assert_eq!(row.state, DelegationState::Started);
                assert_eq!(row.finished_at, None);
                success(id, worker)
            },
            |_, _, receipt| (receipt.reference == "fixture-receipt")
                .then(|| NonZeroU32::new(1).unwrap())
        ),
        Ok(Resolution::Verified(_))
    ));
    let row = check
        .get_delegation("project", "task", "review")
        .unwrap()
        .unwrap();
    assert_eq!(row.state, DelegationState::Verified);
    assert_eq!(row.attempt, claim.attempt.attempt_number);
    assert_eq!(row.lease_epoch, claim.lease.lease_epoch);
    assert_eq!(row.finished_at, Some(100));
    assert!(matches!(
        scope.run_durable(
            &mut db,
            job("review"),
            &clock,
            |_, _, _, _| panic!("duplicate dispatched"),
            |_, _, _| panic!("verified")
        ),
        Err(DurableError::Storage(StorageError::DelegationConflict))
    ));
    assert_eq!(
        scope
            .run_durable(
                &mut db,
                job("required"),
                &clock,
                |id, _, worker, _| success(id, worker),
                |_, _, _| None
            )
            .unwrap(),
        Resolution::RequiredFailed
    );
    let optional = assignment(false);
    let input = DurableAssignment {
        slot: "optional",
        assignment: &optional,
        fence: fence(&claim),
        authority: &authority,
    };
    assert_eq!(
        scope
            .run_durable(
                &mut db,
                input,
                &clock,
                |_, _, _, _| Claim::Failed,
                |_, _, _| panic!("verified")
            )
            .unwrap(),
        Resolution::OptionalFailed
    );
    assert_eq!(
        check
            .get_delegation("project", "task", "required")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::RequiredFailed
    );
    assert_eq!(
        check
            .get_delegation("project", "task", "optional")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::OptionalFailed
    );
    assert!(
        check
            .get_delegation("wrong-project", "task", "review")
            .unwrap()
            .is_none()
    );
}

#[test]
fn keeps_interrupted_and_expired_slots_unsettled_across_reopen_and_reclaim() {
    let (dir, mut db, clock, claim) = fixture();
    let pool = DelegationPool::new(&Instant::now);
    let scope = pool
        .root(Budget {
            tokens: 40,
            seconds: 30,
            ..budget()
        })
        .unwrap();
    let a = assignment(true);
    let authority = clear_authority();
    let job = |slot| DurableAssignment {
        fence: fence(&claim),
        slot,
        assignment: &a,
        authority: &authority,
    };
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            let _ = scope.run_durable(
                &mut db,
                job("interrupted"),
                &clock,
                |_, _, _, _| panic!("fixture interruption"),
                |_, _, _| panic!("verified"),
            );
        }))
        .is_err()
    );
    assert!(matches!(
        scope.run_durable(
            &mut db,
            job("expired"),
            &clock,
            |id, _, worker, _| {
                clock.advance(10);
                success(id, worker)
            },
            |_, _, _| NonZeroU32::new(1)
        ),
        Err(DurableError::Storage(StorageError::LeaseExpired { .. }))
    ));
    drop(db);
    let mut db = Database::open(dir.path().join("db.sqlite")).unwrap();
    let redactor = Redactor::empty();
    db.reclaim_stale_lease("project", "task", &clock, &redactor)
        .unwrap();
    let next = db
        .claim_next_task("project", "replacement", 10, &clock, &redactor)
        .unwrap();
    assert!(
        next.is_none(),
        "interrupted required slots must block task claims"
    );
    assert_eq!(
        db.delegation_join("project", "task", &clock).unwrap(),
        impkeeper_storage::DelegationJoin::InterruptedRequired
    );
    for slot in ["interrupted", "expired"] {
        db.reconcile_delegation("project", "task", slot, DelegationState::Verified, &clock)
            .unwrap();
    }
    assert_eq!(
        db.delegation_join("project", "task", &clock).unwrap(),
        impkeeper_storage::DelegationJoin::Clear
    );
    let next = db
        .claim_next_task("project", "replacement", 10, &clock, &redactor)
        .unwrap()
        .unwrap();
    for slot in ["interrupted", "expired"] {
        assert_eq!(
            db.get_delegation("project", "task", slot)
                .unwrap()
                .unwrap()
                .state,
            DelegationState::Verified
        );
        let request = DurableAssignment {
            fence: fence(&next),
            slot,
            assignment: &a,
            authority: &authority,
        };
        assert!(matches!(
            scope.run_durable(
                &mut db,
                request,
                &clock,
                |_, _, _, _| panic!("replayed"),
                |_, _, _| panic!("verified")
            ),
            Err(DurableError::Storage(StorageError::DelegationConflict))
        ));
    }
    let mut wrong_attempt = next.clone();
    wrong_attempt.task.attempt += 1;
    wrong_attempt.attempt.attempt_number += 1;
    assert!(matches!(
        db.start_delegation(fence(&wrong_attempt), "bad-attempt", true, &clock),
        Err(StorageError::DelegationFence)
    ));
    let mut stale = next.clone();
    stale.task.lease_epoch = claim.lease.lease_epoch;
    stale.lease = claim.lease.clone();
    assert!(matches!(
        db.start_delegation(fence(&stale), "stale-lease", true, &clock),
        Err(StorageError::StaleLease { .. })
    ));
    assert!(
        db.get_delegation("project", "task", "stale-lease")
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        db.settle_delegation(
            fence(&next),
            "interrupted",
            DelegationState::Verified,
            &clock
        ),
        Err(StorageError::DelegationConflict)
    ));
    let failed = db
        .finish_task(
            "project",
            "task",
            next.task.version,
            proof(&next),
            impkeeper_storage::FinishOutcome::Failed {
                reason: "fixture_failure",
            },
            &clock,
            &redactor,
        )
        .unwrap();
    db.retry_task("project", "task", failed.version, None, &clock, &redactor)
        .unwrap();
    let retried = db
        .claim_next_task("project", "retry-worker", 10, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert!(retried.attempt.attempt_number > next.attempt.attempt_number);
    assert!(matches!(
        db.start_delegation(fence(&retried), "interrupted", true, &clock),
        Err(StorageError::DelegationConflict)
    ));
    db.start_delegation(fence(&retried), "new-work", true, &clock)
        .unwrap();
}

#[test]
fn matching_lease_numbers_do_not_allow_substituting_a_parent() {
    let (_dir, mut db, clock, original) = fixture();
    let redactor = Redactor::empty();
    for (project, task) in [("project", "sibling"), ("other-project", "other-task")] {
        db.create_task(project, task, &clock, &redactor).unwrap();
        let target = db
            .claim_next_task(project, "worker", 10, &clock, &redactor)
            .unwrap()
            .unwrap();
        assert_eq!(target.lease.owner, original.lease.owner);
        assert_eq!(target.lease.lease_epoch, original.lease.lease_epoch);
        assert_eq!(target.task.version, original.task.version);
        assert_eq!(
            target.attempt.attempt_number,
            original.attempt.attempt_number
        );
        let mut mixed = target.clone();
        mixed.lease = original.lease.clone();
        let reserve = DelegationFence::from_claim(&mixed)
            .and_then(|f| db.start_delegation(f, "shared-slot", true, &clock));
        assert!(matches!(reserve, Err(StorageError::DelegationFence)));
        assert!(
            db.get_delegation(project, task, "shared-slot")
                .unwrap()
                .is_none()
        );
        db.start_delegation(fence(&target), "shared-slot", true, &clock)
            .unwrap();
        let settle = DelegationFence::from_claim(&mixed).and_then(|f| {
            db.settle_delegation(f, "shared-slot", DelegationState::Verified, &clock)
        });
        assert!(matches!(settle, Err(StorageError::DelegationFence)));
        assert!(matches!(
            db.settle_delegation(
                fence(&original),
                "shared-slot",
                DelegationState::Verified,
                &clock
            ),
            Err(StorageError::DelegationConflict)
        ));
        assert_eq!(
            db.get_delegation(project, task, "shared-slot")
                .unwrap()
                .unwrap()
                .state,
            DelegationState::Started
        );
    }
}

#[test]
fn two_connections_racing_for_a_slot_dispatch_exactly_once() {
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let (dir, db, clock, claim) = fixture();
    let other = Database::open(dir.path().join("db.sqlite")).unwrap();
    let origin = Instant::now();
    let now = || origin;
    let pool = DelegationPool::new(&now);
    let gate = Barrier::new(2);
    let dispatched = AtomicUsize::new(0);
    let outcomes = std::thread::scope(|threads| {
        let run = |mut connection: Database| {
            let scope = pool.root(budget()).unwrap();
            let a = assignment(true);
            let authority = clear_authority();
            let job = DurableAssignment {
                fence: fence(&claim),
                slot: "competing",
                assignment: &a,
                authority: &authority,
            };
            gate.wait();
            scope.run_durable(
                &mut connection,
                job,
                &clock,
                |id, _, worker, _| {
                    dispatched.fetch_add(1, Ordering::SeqCst);
                    success(id, worker)
                },
                |_, _, _| NonZeroU32::new(1),
            )
        };
        let first = threads.spawn(move || run(db));
        let second = threads.spawn(move || run(other));
        [first.join().unwrap(), second.join().unwrap()]
    });
    assert_eq!(dispatched.load(Ordering::SeqCst), 1);
    assert_eq!(
        outcomes
            .iter()
            .filter(|result| matches!(result, Ok(Resolution::Verified(_))))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|result| matches!(
                result,
                Err(DurableError::Storage(StorageError::DelegationConflict))
            ))
            .count(),
        1
    );
}

#[test]
fn steering_after_reservation_prevents_callback_entry() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let (dir, mut db, clock, claim) = fixture();
    let origin = Instant::now();
    let samples = AtomicUsize::new(0);
    let now = || {
        if samples.fetch_add(1, Ordering::SeqCst) == 2 {
            let mut other = Database::open(dir.path().join("db.sqlite")).unwrap();
            assert_eq!(
                other
                    .get_delegation("project", "task", "before-worker")
                    .unwrap()
                    .unwrap()
                    .state,
                DelegationState::Started
            );
            other
                .steer_task(
                    "project",
                    "task",
                    claim.task.version,
                    &impkeeper_storage::SteerUpdate {
                        from_step: 0,
                        invalidated_steps: vec![1],
                        invalidated_approvals: vec![],
                        note: None,
                    },
                    &clock,
                    &Redactor::empty(),
                )
                .unwrap();
        }
        origin
    };
    let pool = DelegationPool::new(&now);
    let scope = pool.root(budget()).unwrap();
    let a = assignment(true);
    let authority = clear_authority();
    let result = scope.run_durable(
        &mut db,
        DurableAssignment {
            fence: fence(&claim),
            slot: "before-worker",
            assignment: &a,
            authority: &authority,
        },
        &clock,
        |_, _, _, _| panic!("lost fence dispatched"),
        |_, _, _| panic!("verified"),
    );
    assert!(matches!(
        result,
        Err(DurableError::Storage(StorageError::VersionConflict { .. }))
    ));
    assert_eq!(
        db.get_delegation("project", "task", "before-worker")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::Started
    );
}

#[test]
fn expiry_after_commit_keeps_a_started_slot_without_dispatch() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    let (dir, mut db, clock, claim) = fixture();
    let path = dir.path().join("db.sqlite");
    let origin = Instant::now();
    let samples = AtomicUsize::new(0);
    let now = || {
        if samples.fetch_add(1, Ordering::SeqCst) < 2 {
            origin
        } else {
            let read = Database::open(&path).unwrap();
            assert_eq!(
                read.get_delegation("project", "task", "no-dispatch")
                    .unwrap()
                    .unwrap()
                    .state,
                DelegationState::Started
            );
            origin + Duration::from_secs(5)
        }
    };
    let pool = DelegationPool::new(&now);
    let scope = pool
        .root(Budget {
            seconds: 30,
            ..budget()
        })
        .unwrap();
    let a = assignment(true);
    let authority = clear_authority();
    assert!(matches!(
        scope.run_durable(
            &mut db,
            DurableAssignment {
                fence: fence(&claim),
                slot: "no-dispatch",
                assignment: &a,
                authority: &authority,
            },
            &clock,
            |_, _, _, _| panic!("dispatched"),
            |_, _, _| panic!("verified")
        ),
        Err(DurableError::Admission(Rejection::Deadline))
    ));
}

#[test]
fn upgrades_schema_five_without_rewriting_current_attempt_or_lease() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let raw = rusqlite::Connection::open(&path).unwrap();
    raw.execute_batch("CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)").unwrap();
    for migration in impkeeper_storage::MIGRATIONS
        .iter()
        .filter(|entry| entry.version <= 5)
    {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    drop(raw);
    let mut db = Database::open(&path).unwrap();
    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    db.create_task("project", "task", &clock, &redactor)
        .unwrap();
    let claim = support::legacy_claim(
        &mut db,
        &path,
        ("project", "task"),
        "original",
        10,
        &clock,
        &redactor,
    );
    db.create_task("project", "legacy-finish", &clock, &redactor)
        .unwrap();
    let legacy_claim = support::legacy_claim(
        &mut db,
        &path,
        ("project", "legacy-finish"),
        "legacy",
        10,
        &clock,
        &redactor,
    );
    assert_eq!(
        db.finish_task(
            "project",
            "legacy-finish",
            legacy_claim.task.version,
            proof(&legacy_claim),
            impkeeper_storage::FinishOutcome::Completed,
            &clock,
            &redactor,
        )
        .unwrap()
        .status
        .as_str(),
        "completed",
        "schema-5 finish must still work before delegation migration"
    );
    assert_eq!(db.schema_version().unwrap(), 5);
    let applied = db.migrate(&clock).unwrap();
    assert_eq!(applied.len(), 46);
    assert_eq!(applied[0].name, "0006_delegation");
    assert_eq!(applied[1].name, "0007_nested_delegation");
    assert_eq!(applied[2].name, "0008_delegation_evidence");
    assert_eq!(applied[3].name, "0009_competing_writes");
    assert_eq!(applied[4].name, "0010_loop_detection");
    assert_eq!(applied[5].name, "0011_triggers_scheduler");
    assert_eq!(applied[6].name, "0012_emergency_stop");
    assert_eq!(applied[7].name, "0013_session_handover");
    assert_eq!(applied[8].name, "0014_eta");
    assert_eq!(applied[9].name, "0015_quota_failover");
    assert_eq!(applied[10].name, "0016_route_scope_policy");
    assert_eq!(applied[11].name, "0017_route_health_clock");
    assert_eq!(applied[12].name, "0018_context_engine");
    assert_eq!(applied[13].name, "0019_context_profiles");
    assert_eq!(applied[14].name, "0020_context_inspector_cache");
    assert_eq!(applied[15].name, "0021_project_knowledge");
    assert_eq!(applied[16].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[17].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[18].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[19].name, "0025_knowledge_telemetry");
    assert_eq!(applied[20].name, "0026_extensions");
    assert_eq!(applied[22].name, "0028_extension_workers");
    assert_eq!(applied[23].version, 29);
    assert_eq!(applied[23].name, "0029_extension_hooks_workflows");
    assert!(db.migrate(&clock).unwrap().is_empty());
    assert_eq!(db.get_task("project", "task").unwrap(), claim.task);
    db.start_delegation(fence(&claim), "first-slot", true, &clock)
        .unwrap();
}

#[test]
fn steering_during_callback_fences_off_the_original_result() {
    let (dir, mut db, clock, claim) = fixture();
    let pool = DelegationPool::new(&Instant::now);
    let scope = pool
        .root(Budget {
            seconds: 30,
            ..budget()
        })
        .unwrap();
    let a = assignment(true);
    let authority = clear_authority();
    let mut other = Database::open(dir.path().join("db.sqlite")).unwrap();
    let result = scope.run_durable(
        &mut db,
        DurableAssignment {
            fence: fence(&claim),
            slot: "steered",
            assignment: &a,
            authority: &authority,
        },
        &clock,
        |id, _, worker, _| {
            other
                .steer_task(
                    "project",
                    "task",
                    claim.task.version,
                    &impkeeper_storage::SteerUpdate {
                        from_step: 0,
                        invalidated_steps: vec![1],
                        invalidated_approvals: vec![],
                        note: None,
                    },
                    &clock,
                    &Redactor::empty(),
                )
                .unwrap();
            success(id, worker)
        },
        |_, _, _| NonZeroU32::new(1),
    );
    assert!(matches!(
        result,
        Err(DurableError::Storage(StorageError::VersionConflict { .. }))
    ));
    assert_eq!(
        db.get_delegation("project", "task", "steered")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::Started
    );
}
