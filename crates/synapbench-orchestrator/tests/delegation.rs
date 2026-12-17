use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{RwLock, mpsc};
use std::time::{Duration, Instant};

use synapbench_core::clock::FixedClock;
use synapbench_orchestrator::delegation::*;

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

fn assignment(required: bool) -> Assignment {
    Assignment {
        specialist: "reviewer".into(),
        objective: "verify-build".into(),
        scope: "fixture-project".into(),
        model_policy: "fixture-model".into(),
        tool_policy: "read-only".into(),
        inputs: vec!["build-manifest".into()],
        dependencies: vec!["build-step".into()],
        criteria: vec!["tests".into(), "format".into()],
        required,
        expensive: false,
        risk: synapbench_security::policy::RiskTier::R2Modify,
        budget: budget(10, 5, 5),
    }
}

fn claim(id: AssignmentId) -> Claim {
    Claim::Succeeded {
        evidence: ["format", "tests"]
            .map(|criterion| Receipt {
                assignment: id,
                criterion: criterion.into(),
                reference: "fixture-result".into(),
            })
            .into(),
    }
}

fn success(id: AssignmentId, worker: &Worker<'_, '_, '_>) -> Claim {
    worker
        .charge(Usage {
            tokens: 2,
            micros_eur: 1,
        })
        .expect("fixture usage fits the assignment allowance");
    claim(id)
}

#[test]
fn rejects_unverified_incomplete_duplicate_and_foreign_receipts() {
    let clock = Tick::default();
    let now = clock.source();
    let pool = DelegationPool::new(&now);
    let scope = pool.root(budget(100, 100, 30)).unwrap();
    let first = Cell::new(None);
    let ledger = RefCell::new(HashSet::new());
    let verifier = |id, _: &Assignment, receipt: &Receipt| {
        ledger
            .borrow()
            .contains(&(id, receipt.criterion.clone(), receipt.reference.clone()))
    };
    assert!(matches!(scope.run(&assignment(true), |id, sent, worker| {
        assert_eq!(sent.inputs, ["build-manifest"]);
        assert_eq!(sent.tool_policy, "read-only");
        first.set(Some(id));
        for criterion in ["tests", "format"] {
            ledger.borrow_mut().insert((id, criterion.into(), "fixture-result".into()));
        }
        success(id, worker)
    }, verifier), Ok(Resolution::Verified(receipts)) if receipts.len() == 2));
    for (mode, required) in [
        (0, true),
        (1, false),
        (2, true),
        (3, false),
        (4, true),
        (5, true),
    ] {
        let result = scope.run(
            &assignment(required),
            |id, _, worker| {
                worker
                    .charge(Usage {
                        tokens: 2,
                        micros_eur: 1,
                    })
                    .unwrap();
                let Claim::Succeeded { mut evidence } = claim(id) else {
                    unreachable!()
                };
                match mode {
                    0 => evidence.clear(),
                    1 => evidence[1] = evidence[0].clone(),
                    2 => evidence[0].assignment = first.get().unwrap(),
                    3 => {} // Old ledger reference relabeled with the current assignment ID.
                    5 => {
                        // Valid reference and assignment, but for the other criterion only.
                        ledger
                            .borrow_mut()
                            .insert((id, "tests".into(), "fixture-result".into()));
                    }
                    _ => evidence[0].reference = "../untrusted".into(),
                }
                Claim::Succeeded { evidence }
            },
            |id, assignment, receipt| match mode {
                3 | 5 => verifier(id, assignment, receipt),
                _ => panic!("malformed receipts reached verifier"),
            },
        );
        assert_eq!(
            result,
            Ok(if required {
                Resolution::RequiredFailed
            } else {
                Resolution::OptionalFailed
            })
        );
    }
    let mut invalid = assignment(true);
    invalid.inputs = vec!["unfiltered conversation text".into()];
    assert_eq!(
        scope.run(&invalid, |_, _, _| panic!("dispatched"), |_, _, _| false),
        Err(Rejection::Invalid)
    );
}

#[test]
fn enforces_nested_budget_depth_and_deadline() {
    let clock = Tick::default();
    let now = clock.source();
    let pool = DelegationPool::new(&now);
    let root = pool.root(budget(10, 5, 10)).unwrap();
    let mut too_late = assignment(true);
    too_late.budget.seconds = 11;
    assert_eq!(
        root.run(&too_late, |_, _, _| panic!("dispatched"), |_, _, _| true),
        Err(Rejection::Deadline)
    );
    let result = root.run(
        &assignment(true),
        |id, _, worker| {
            let mut nested = assignment(true);
            nested.budget = budget(9, 4, 5);
            assert!(matches!(
                worker.run(
                    &nested,
                    |id, _, nested_worker| {
                        assert_eq!(
                            nested_worker.run(
                                &assignment(true),
                                |_, _, _| panic!("dispatched"),
                                |_, _, _| true
                            ),
                            Err(Rejection::Depth)
                        );
                        success(id, nested_worker)
                    },
                    |_, _, _| true
                ),
                Ok(Resolution::Verified(_))
            ));
            // 9 reserved + 2 charged exceeds the child cap of 10.
            let _ = worker.charge(Usage {
                tokens: 2,
                micros_eur: 1,
            });
            claim(id)
        },
        |_, _, _| panic!("verified usage over budget"),
    );
    assert_eq!(result, Ok(Resolution::RequiredFailed));
    assert_eq!(
        root.run(
            &assignment(true),
            |_, _, _| panic!("dispatched"),
            |_, _, _| true
        ),
        Err(Rejection::Budget)
    );

    let root = pool.root(budget(30, 30, 20)).unwrap();
    assert_eq!(
        root.run(
            &assignment(false),
            |id, _, worker| {
                clock.advance(5);
                let _ = worker.charge(Usage {
                    tokens: 2,
                    micros_eur: 1,
                });
                claim(id)
            },
            |_, _, _| panic!("verified late claim")
        ),
        Ok(Resolution::OptionalFailed)
    );
    assert_eq!(
        root.run(
            &assignment(true),
            |id, _, worker| success(id, worker),
            |_, _, _| {
                clock.advance(5);
                true
            }
        ),
        Ok(Resolution::RequiredFailed)
    );
    let root = pool.root(budget(30, 4, 20)).unwrap();
    assert_eq!(
        root.run(
            &assignment(true),
            |_, _, _| panic!("dispatched"),
            |_, _, _| true
        ),
        Err(Rejection::Budget)
    );
}

#[test]
fn expired_scope_cannot_reopen_after_wall_clock_rollback() {
    let wall = FixedClock::new(1_000);
    let monotonic = Tick::default();
    let now = monotonic.source();
    let pool = DelegationPool::new(&now);
    let root = pool.root(budget(10, 5, 5)).unwrap();
    monotonic.advance(5);
    wall.advance(5);
    let run = || {
        root.run(
            &assignment(true),
            |_, _, _| panic!("dispatched"),
            |_, _, _| panic!("verified"),
        )
    };
    assert_eq!(run(), Err(Rejection::Deadline));
    wall.set(999);
    assert_eq!(run(), Err(Rejection::Deadline));
}

#[test]
fn expiry_after_admission_keeps_the_reservation_without_dispatch() {
    let origin = Instant::now();
    let reads = AtomicU64::new(0);
    let now = || {
        let elapsed = if reads.fetch_add(1, Ordering::SeqCst) < 2 {
            0
        } else {
            5
        };
        origin + Duration::from_secs(elapsed)
    };
    let pool = DelegationPool::new(&now);
    let root = pool.root(budget(10, 5, 20)).unwrap();
    let run = || {
        root.run(
            &assignment(true),
            |_, _, _| panic!("dispatched"),
            |_, _, _| panic!("verified"),
        )
    };
    assert_eq!(run(), Err(Rejection::Deadline));
    assert_eq!(run(), Err(Rejection::Budget));
}

#[test]
fn nested_cost_overage_fails_even_when_token_usage_fits() {
    let clock = Tick::default();
    let now = clock.source();
    let pool = DelegationPool::new(&now);
    let root = pool.root(budget(10, 5, 20)).unwrap();
    let result = root.run(
        &assignment(true),
        |id, _, worker| {
            let mut nested = assignment(true);
            nested.budget = budget(5, 5, 5);
            assert!(matches!(
                worker.run(
                    &nested,
                    |id, _, nested_worker| success(id, nested_worker),
                    |_, _, _| true
                ),
                Ok(Resolution::Verified(_))
            ));
            // 5 reserved + 2 tokens fit; 5 reserved + 1 in cost does not.
            let _ = worker.charge(Usage {
                tokens: 2,
                micros_eur: 1,
            });
            claim(id)
        },
        |_, _, _| panic!("verified cost over budget"),
    );
    assert_eq!(result, Ok(Resolution::RequiredFailed));
}

#[test]
fn enforces_sibling_and_shared_expensive_limits_without_sleep() {
    let clock = Tick::default();
    let now = clock.source();
    let pool = DelegationPool::new(&now);
    let root = pool.root(budget(100, 100, 20)).unwrap();
    let other = pool.root(budget(10, 5, 20)).unwrap();
    let (ready, entered) = mpsc::channel();
    let release = RwLock::new(());
    std::thread::scope(|threads| {
        let stop = release.write().unwrap();
        let workers: Vec<_> = (0..4)
            .map(|index| {
                let (root, ready, release) = (&root, &ready, &release);
                threads.spawn(move || {
                    let mut a = assignment(true);
                    a.expensive = index < 2;
                    root.run(
                        &a,
                        |id, _, worker| {
                            ready.send(()).unwrap();
                            let _until_release = release.read().unwrap();
                            success(id, worker)
                        },
                        |_, _, _| true,
                    )
                })
            })
            .collect();
        for _ in 0..4 {
            entered.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        let fifth = root.run(
            &assignment(true),
            |id, _, worker| success(id, worker),
            |_, _, _| true,
        );
        let mut expensive = assignment(true);
        expensive.expensive = true;
        let third_expensive = other.run(
            &expensive,
            |id, _, worker| success(id, worker),
            |_, _, _| true,
        );
        drop(stop);
        assert_eq!(fifth, Err(Rejection::Children));
        assert_eq!(third_expensive, Err(Rejection::Expensive));
        for worker in workers {
            assert!(matches!(
                worker.join().unwrap(),
                Ok(Resolution::Verified(_))
            ));
        }
        assert!(matches!(
            other.run(
                &expensive,
                |id, _, worker| success(id, worker),
                |_, _, _| true
            ),
            Ok(Resolution::Verified(_))
        ));
    });
    assert!(matches!(
        root.run(
            &assignment(true),
            |id, _, worker| success(id, worker),
            |_, _, _| true
        ),
        Ok(Resolution::Verified(_))
    ));
}

#[test]
fn releases_admission_on_unwind_without_refunding_reservations() {
    let clock = Tick::default();
    let now = clock.source();
    let pool = DelegationPool::new(&now);
    let root = pool.root(budget(40, 20, 20)).unwrap();
    let mut a = assignment(true);
    a.expensive = true;
    for worker_panics in [true, false, false] {
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                let _ = root.run(
                    &a,
                    |id, _, worker| {
                        assert!(!worker_panics, "worker panic");
                        success(id, worker)
                    },
                    |_, _, _| panic!("verifier panic"),
                );
            }))
            .is_err()
        );
    }
    assert_eq!(
        root.run(
            &a,
            |_, _, _| Claim::Failed,
            |_, _, _| panic!("verified failed claim")
        ),
        Ok(Resolution::RequiredFailed)
    );
    assert_eq!(
        root.run(&a, |_, _, _| panic!("dispatched"), |_, _, _| true),
        Err(Rejection::Budget)
    );
}
