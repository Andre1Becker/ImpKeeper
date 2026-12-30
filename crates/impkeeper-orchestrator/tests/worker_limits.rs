use std::cell::Cell;
mod support;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_orchestrator::TaskAuthorityRefs;
use impkeeper_orchestrator::delegation::*;
use impkeeper_storage::{ClaimedTask, Database, DelegationFence, DelegationState, LeaseProof};

#[derive(Default)]
struct Tick(AtomicU64);

impl Tick {
    fn advance(&self, seconds: u64) {
        self.0.fetch_add(seconds, Ordering::SeqCst);
    }

    fn source(&self) -> impl Fn() -> Instant + Sync + '_ {
        let origin = Instant::now();
        move || origin + Duration::from_secs(self.0.load(Ordering::SeqCst))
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
        risk: impkeeper_security::policy::RiskTier::R2Modify,
        budget,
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

fn usage(tokens: u64, micros_eur: u64) -> Usage {
    Usage { tokens, micros_eur }
}

#[test]
fn meter_charges_debit_shared_allowance_and_report_remaining_and_spent() {
    let tick = Tick::default();
    let now = tick.source();
    let pool = DelegationPool::new(&now);
    let root = pool.root(budget(10, 5, 30)).unwrap();
    let a = assignment(true, budget(10, 5, 10));
    let verified = Cell::new(0);
    let outcome = root.run(
        &a,
        |id, _, worker| {
            assert_eq!(
                worker.remaining(),
                Remaining {
                    tokens: 10,
                    micros_eur: 5,
                    seconds: 10,
                }
            );
            assert_eq!(worker.check_deadline(), Ok(()));
            assert_eq!(worker.charge(usage(4, 2)), Ok(()));
            assert_eq!(
                worker.remaining(),
                Remaining {
                    tokens: 6,
                    micros_eur: 3,
                    seconds: 10,
                }
            );
            assert_eq!(worker.spent(), usage(4, 2));
            assert_eq!(worker.charge(usage(0, 0)), Ok(()));
            assert_eq!(worker.spent(), usage(4, 2));
            assert_eq!(worker.violation(), None);
            receipt(id)
        },
        |_, _, _| {
            verified.set(verified.get() + 1);
            true
        },
    );
    assert!(matches!(outcome, Ok(Resolution::Verified(receipts)) if receipts.len() == 1));
    assert_eq!(verified.get(), 1);
    assert_eq!(
        root.run(
            &a,
            |_, _, _| panic!("dispatched after allowance exhausted"),
            |_, _, _| panic!("verified"),
        ),
        Err(Rejection::Budget)
    );
}

#[test]
fn over_budget_charges_are_refused_stickily_without_partial_debit_or_verification() {
    let tick = Tick::default();
    let now = tick.source();
    let pool = DelegationPool::new(&now);
    let verified = Cell::new(0);
    let nested = Cell::new(0);

    let root = pool.root(budget(10, 10, 30)).unwrap();
    let required = assignment(true, budget(5, 3, 5));
    let outcome = root.run(
        &required,
        |id, _, worker| {
            assert_eq!(worker.charge(usage(6, 0)), Err(Rejection::Budget));
            assert_eq!(
                worker.remaining(),
                Remaining {
                    tokens: 5,
                    micros_eur: 3,
                    seconds: 5,
                }
            );
            assert_eq!(worker.spent(), usage(0, 0));
            assert_eq!(worker.violation(), Some(Rejection::Budget));
            assert_eq!(worker.charge(usage(1, 0)), Err(Rejection::Budget));
            assert_eq!(worker.check_deadline(), Err(Rejection::Budget));
            let nested_assignment = assignment(true, budget(1, 0, 1));
            assert_eq!(
                worker.run(
                    &nested_assignment,
                    |_, _, _| {
                        nested.set(nested.get() + 1);
                        Claim::Failed
                    },
                    |_, _, _| false,
                ),
                Err(Rejection::Budget)
            );
            assert_eq!(
                worker.remaining(),
                Remaining {
                    tokens: 5,
                    micros_eur: 3,
                    seconds: 5,
                }
            );
            receipt(id)
        },
        |_, _, _| {
            verified.set(verified.get() + 1);
            true
        },
    );
    assert_eq!(outcome, Ok(Resolution::RequiredFailed));
    assert_eq!(verified.get(), 0);
    assert_eq!(nested.get(), 0);

    let root = pool.root(budget(10, 10, 30)).unwrap();
    let optional = assignment(false, budget(5, 3, 5));
    let outcome = root.run(
        &optional,
        |id, _, worker| {
            assert_eq!(worker.charge(usage(1, 4)), Err(Rejection::Budget));
            assert_eq!(worker.spent(), usage(0, 0));
            assert_eq!(worker.violation(), Some(Rejection::Budget));
            receipt(id)
        },
        |_, _, _| {
            verified.set(verified.get() + 1);
            true
        },
    );
    assert_eq!(outcome, Ok(Resolution::OptionalFailed));
    assert_eq!(verified.get(), 0);

    let root = pool.root(budget(10, 10, 30)).unwrap();
    let exact = assignment(true, budget(5, 3, 5));
    let outcome = root.run(
        &exact,
        |id, _, worker| {
            assert_eq!(worker.charge(usage(5, 3)), Ok(()));
            assert_eq!(
                worker.remaining(),
                Remaining {
                    tokens: 0,
                    micros_eur: 0,
                    seconds: 5,
                }
            );
            assert_eq!(worker.spent(), usage(5, 3));
            assert_eq!(worker.violation(), None);
            receipt(id)
        },
        |_, _, _| {
            verified.set(verified.get() + 1);
            true
        },
    );
    assert!(matches!(outcome, Ok(Resolution::Verified(_))));
    assert_eq!(verified.get(), 1);
}

#[test]
fn deadline_checks_and_post_callback_deadline_reject_late_success() {
    let tick = Tick::default();
    let now = tick.source();
    let pool = DelegationPool::new(&now);
    let verified = Cell::new(0);

    let root = pool.root(budget(10, 0, 30)).unwrap();
    let a = assignment(true, budget(5, 0, 5));
    let outcome = root.run(
        &a,
        |id, _, worker| {
            assert_eq!(worker.charge(usage(1, 0)), Ok(()));
            tick.advance(5);
            assert_eq!(
                worker.remaining(),
                Remaining {
                    tokens: 4,
                    micros_eur: 0,
                    seconds: 0,
                }
            );
            assert_eq!(worker.check_deadline(), Err(Rejection::Deadline));
            assert_eq!(worker.charge(usage(0, 0)), Err(Rejection::Deadline));
            assert_eq!(
                worker.run(
                    &assignment(true, budget(1, 0, 1)),
                    |_, _, _| panic!("dispatched after deadline"),
                    |_, _, _| panic!("verified"),
                ),
                Err(Rejection::Deadline)
            );
            assert_eq!(worker.spent(), usage(1, 0));
            assert_eq!(worker.violation(), Some(Rejection::Deadline));
            receipt(id)
        },
        |_, _, _| {
            verified.set(verified.get() + 1);
            true
        },
    );
    assert_eq!(outcome, Ok(Resolution::RequiredFailed));
    assert_eq!(verified.get(), 0);

    let root = pool.root(budget(10, 0, 30)).unwrap();
    let late_without_meter = Cell::new(None);
    let outcome = root.run(
        &assignment(true, budget(5, 0, 5)),
        |id, _, worker| {
            tick.advance(5);
            late_without_meter.set(worker.violation());
            receipt(id)
        },
        |_, _, _| {
            verified.set(verified.get() + 1);
            true
        },
    );
    assert_eq!(outcome, Ok(Resolution::RequiredFailed));
    assert_eq!(late_without_meter.get(), None);
    assert_eq!(verified.get(), 0);
}

#[test]
fn nested_run_uses_remaining_budget_and_parent_deadline_ceiling() {
    let tick = Tick::default();
    let now = tick.source();
    let pool = DelegationPool::new(&now);
    let root = pool.root(budget(10, 5, 30)).unwrap();
    let outer_verified = Cell::new(0);
    let inner_verified = Cell::new(0);
    let inner_dispatched = Cell::new(0);
    let outcome = root.run(
        &assignment(true, budget(10, 5, 10)),
        |id, _, worker| {
            assert_eq!(worker.charge(usage(6, 0)), Ok(()));
            assert_eq!(
                worker.remaining(),
                Remaining {
                    tokens: 4,
                    micros_eur: 5,
                    seconds: 10,
                }
            );
            assert_eq!(
                worker.run(
                    &assignment(true, budget(5, 0, 5)),
                    |_, _, _| panic!("dispatched over remaining budget"),
                    |_, _, _| panic!("verified"),
                ),
                Err(Rejection::Budget)
            );
            assert_eq!(
                worker.run(
                    &assignment(true, budget(4, 0, 11)),
                    |_, _, _| panic!("dispatched beyond parent deadline"),
                    |_, _, _| panic!("verified"),
                ),
                Err(Rejection::Deadline)
            );
            assert!(matches!(
                worker.run(
                    &assignment(true, budget(4, 0, 5)),
                    |id, _, nested| {
                        inner_dispatched.set(inner_dispatched.get() + 1);
                        assert_eq!(
                            nested.remaining(),
                            Remaining {
                                tokens: 4,
                                micros_eur: 0,
                                seconds: 5,
                            }
                        );
                        assert_eq!(nested.charge(usage(4, 0)), Ok(()));
                        assert_eq!(
                            nested.remaining(),
                            Remaining {
                                tokens: 0,
                                micros_eur: 0,
                                seconds: 5,
                            }
                        );
                        assert_eq!(nested.violation(), None);
                        receipt(id)
                    },
                    |_, _, _| {
                        inner_verified.set(inner_verified.get() + 1);
                        true
                    },
                ),
                Ok(Resolution::Verified(_))
            ));
            assert_eq!(
                worker.remaining(),
                Remaining {
                    tokens: 0,
                    micros_eur: 5,
                    seconds: 10,
                }
            );
            assert_eq!(worker.spent(), usage(6, 0));
            assert_eq!(
                worker.run(
                    &assignment(true, budget(1, 0, 5)),
                    |_, _, _| panic!("dispatched after nested exhaustion"),
                    |_, _, _| panic!("verified"),
                ),
                Err(Rejection::Budget)
            );
            assert_eq!(worker.violation(), None);
            receipt(id)
        },
        |_, _, _| {
            outer_verified.set(outer_verified.get() + 1);
            true
        },
    );
    assert!(matches!(outcome, Ok(Resolution::Verified(_))));
    assert_eq!(outer_verified.get(), 1);
    assert_eq!(inner_verified.get(), 1);
    assert_eq!(inner_dispatched.get(), 1);
}

#[test]
fn deadline_check_precedes_budget_and_refuses_without_debit() {
    let tick = Tick::default();
    let now = tick.source();
    let pool = DelegationPool::new(&now);
    let root = pool.root(budget(10, 0, 30)).unwrap();
    let verified = Cell::new(0);
    let outcome = root.run(
        &assignment(true, budget(5, 0, 5)),
        |id, _, worker| {
            tick.advance(5);
            assert_eq!(worker.charge(usage(6, 0)), Err(Rejection::Deadline));
            assert_eq!(
                worker.remaining(),
                Remaining {
                    tokens: 5,
                    micros_eur: 0,
                    seconds: 0,
                }
            );
            assert_eq!(worker.spent(), usage(0, 0));
            assert_eq!(worker.violation(), Some(Rejection::Deadline));
            assert_eq!(worker.charge(usage(1, 0)), Err(Rejection::Deadline));
            assert_eq!(worker.spent(), usage(0, 0));
            receipt(id)
        },
        |_, _, _| {
            verified.set(verified.get() + 1);
            true
        },
    );
    assert_eq!(outcome, Ok(Resolution::RequiredFailed));
    assert_eq!(verified.get(), 0);
}

#[test]
fn nested_violation_fails_child_without_violating_parent() {
    let tick = Tick::default();
    let now = tick.source();
    let pool = DelegationPool::new(&now);
    let root = pool.root(budget(10, 5, 30)).unwrap();
    let parent_verified = Cell::new(0);
    let child_verified = Cell::new(0);
    let child_dispatched = Cell::new(0);
    let outcome = root.run(
        &assignment(true, budget(10, 0, 10)),
        |id, _, worker| {
            assert_eq!(worker.charge(usage(2, 0)), Ok(()));
            let child_outcome = worker.run(
                &assignment(true, budget(4, 0, 5)),
                |child_id, _, child| {
                    child_dispatched.set(child_dispatched.get() + 1);
                    assert_eq!(child.charge(usage(5, 0)), Err(Rejection::Budget));
                    assert_eq!(child.violation(), Some(Rejection::Budget));
                    assert_eq!(child.spent(), usage(0, 0));
                    receipt(child_id)
                },
                |_, _, _| {
                    child_verified.set(child_verified.get() + 1);
                    true
                },
            );
            assert_eq!(child_outcome, Ok(Resolution::RequiredFailed));
            assert_eq!(worker.violation(), None);
            assert_eq!(worker.spent(), usage(2, 0));
            receipt(id)
        },
        |_, _, _| {
            parent_verified.set(parent_verified.get() + 1);
            true
        },
    );
    assert!(matches!(outcome, Ok(Resolution::Verified(_))));
    assert_eq!(child_dispatched.get(), 1);
    assert_eq!(child_verified.get(), 0);
    assert_eq!(parent_verified.get(), 1);
}

fn durable_fixture() -> (tempfile::TempDir, Database, FixedClock, ClaimedTask) {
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

fn clear_authority() -> DelegationAuthority<'static> {
    DelegationAuthority {
        stores: None,
        refs: TaskAuthorityRefs::default(),
    }
}

#[test]
fn durable_worker_uses_meter_and_rejects_nesting_and_violations() {
    let (_dir, mut db, clock, claim) = durable_fixture();
    let tick = Tick::default();
    let now = tick.source();
    let pool = DelegationPool::new(&now);
    let scope = pool.root(budget(100, 0, 60)).unwrap();
    let a = assignment(true, budget(10, 0, 5));
    let authority = clear_authority();
    let fence = DelegationFence::from_claim(&claim).unwrap();
    let job = |slot| DurableAssignment {
        fence,
        slot,
        assignment: &a,
        authority: &authority,
    };
    let verified = Cell::new(0);

    let nested_dispatched = Cell::new(0);
    assert!(matches!(
        scope.run_durable(
            &mut db,
            job("meter-ok"),
            &clock,
            |id, _, worker, _| {
                assert_eq!(
                    worker.remaining(),
                    Remaining {
                        tokens: 10,
                        micros_eur: 0,
                        seconds: 5,
                    }
                );
                assert_eq!(worker.check_deadline(), Ok(()));
                assert_eq!(worker.charge(usage(1, 0)), Ok(()));
                assert_eq!(worker.spent(), usage(1, 0));
                assert_eq!(worker.violation(), None);
                receipt(id)
            },
            |_, _, _| {
                verified.set(verified.get() + 1);
                NonZeroU32::new(1)
            }
        ),
        Ok(Resolution::Verified(_))
    ));
    assert_eq!(
        db.get_delegation("project", "task", "meter-ok")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::Verified
    );

    assert!(matches!(
        scope.run_durable(
            &mut db,
            job("nesting-refused"),
            &clock,
            |id, _, worker, _| {
                assert_eq!(
                    worker.remaining(),
                    Remaining {
                        tokens: 10,
                        micros_eur: 0,
                        seconds: 5,
                    }
                );
                assert_eq!(worker.spent(), usage(0, 0));
                assert_eq!(
                    worker.run(
                        &assignment(true, budget(1, 0, 1)),
                        |_, _, _| {
                            nested_dispatched.set(nested_dispatched.get() + 1);
                            Claim::Failed
                        },
                        |_, _, _| panic!("verified nested"),
                    ),
                    Err(Rejection::NestingUnsupported)
                );
                assert_eq!(nested_dispatched.get(), 0);
                assert_eq!(
                    worker.remaining(),
                    Remaining {
                        tokens: 10,
                        micros_eur: 0,
                        seconds: 5,
                    }
                );
                assert_eq!(worker.spent(), usage(0, 0));
                assert_eq!(worker.violation(), None);
                assert_eq!(worker.charge(usage(1, 0)), Ok(()));
                receipt(id)
            },
            |_, _, _| {
                verified.set(verified.get() + 1);
                NonZeroU32::new(1)
            }
        ),
        Ok(Resolution::Verified(_))
    ));
    assert_eq!(
        db.get_delegation("project", "task", "nesting-refused")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::Verified
    );

    assert_eq!(
        scope
            .run_durable(
                &mut db,
                job("over-budget"),
                &clock,
                |id, _, worker, _| {
                    assert_eq!(worker.charge(usage(11, 0)), Err(Rejection::Budget));
                    assert_eq!(worker.charge(usage(0, 0)), Err(Rejection::Budget));
                    assert_eq!(worker.spent(), usage(0, 0));
                    assert_eq!(worker.violation(), Some(Rejection::Budget));
                    assert_eq!(
                        worker.run(
                            &assignment(true, budget(1, 0, 1)),
                            |_, _, _| {
                                nested_dispatched.set(nested_dispatched.get() + 1);
                                Claim::Failed
                            },
                            |_, _, _| panic!("verified nested"),
                        ),
                        Err(Rejection::Budget),
                        "a recorded violation takes precedence over NestingUnsupported"
                    );
                    assert_eq!(nested_dispatched.get(), 0);
                    assert_eq!(
                        worker.remaining(),
                        Remaining {
                            tokens: 10,
                            micros_eur: 0,
                            seconds: 5,
                        }
                    );
                    assert_eq!(worker.spent(), usage(0, 0));
                    receipt(id)
                },
                |_, _, _| panic!("verified violated durable claim"),
            )
            .unwrap(),
        Resolution::RequiredFailed
    );
    assert_eq!(
        db.get_delegation("project", "task", "over-budget")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::RequiredFailed
    );

    assert_eq!(
        scope
            .run_durable(
                &mut db,
                job("late-success"),
                &clock,
                |id, _, _, _| {
                    tick.advance(5);
                    receipt(id)
                },
                |_, _, _| panic!("verified late durable claim"),
            )
            .unwrap(),
        Resolution::RequiredFailed
    );
    assert_eq!(
        db.get_delegation("project", "task", "late-success")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::RequiredFailed
    );

    let optional = assignment(false, budget(10, 0, 5));
    let optional_request = DurableAssignment {
        fence,
        slot: "optional-over-budget",
        assignment: &optional,
        authority: &authority,
    };
    assert_eq!(
        scope
            .run_durable(
                &mut db,
                optional_request,
                &clock,
                |id, _, worker, _| {
                    assert_eq!(worker.charge(usage(11, 0)), Err(Rejection::Budget));
                    assert_eq!(worker.violation(), Some(Rejection::Budget));
                    assert_eq!(worker.spent(), usage(0, 0));
                    receipt(id)
                },
                |_, _, _| panic!("verified violated optional durable claim"),
            )
            .unwrap(),
        Resolution::OptionalFailed
    );
    assert_eq!(
        db.get_delegation("project", "task", "optional-over-budget")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::OptionalFailed
    );
    assert_eq!(verified.get(), 2);
    assert_eq!(nested_dispatched.get(), 0);
    assert_eq!(
        db.get_task("project", "task").unwrap(),
        claim.task,
        "delegation outcomes must not change task state"
    );
    let proof = LeaseProof {
        owner: &claim.lease.owner,
        lease_epoch: claim.lease.lease_epoch,
    };
    db.finish_task(
        "project",
        "task",
        claim.task.version,
        proof,
        impkeeper_storage::FinishOutcome::Failed {
            reason: "required_failed",
        },
        &clock,
        &Redactor::empty(),
    )
    .expect("lease remains current after failed delegation outcomes");
}
