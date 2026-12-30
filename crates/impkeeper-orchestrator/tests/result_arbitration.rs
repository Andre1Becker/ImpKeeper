//! Agent arbitration for conflicting non-write results (Q277, ADR 0180):
//! schema 39, orchestrator contract 44.

mod support;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::impact::{ImpactBudget, ImpactDeclaration};
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::TaskStatus;
use impkeeper_orchestrator::arbitration::result_selection_approval_scope;
use impkeeper_orchestrator::conflicts::ConflictPromotionAuthority;
use impkeeper_orchestrator::delegation::{
    Assignment, Budget as DelegationBudget, Claim, DelegationAuthority, DelegationPool,
    DurableAssignment, Receipt,
};
use impkeeper_orchestrator::{
    AuthorityStores, Orchestrator, OrchestratorError, TaskAuthorityRefs, TaskRevalidation,
};
use impkeeper_security::approvals::ApprovalStore;
use impkeeper_security::audit::AuditLog;
use impkeeper_security::broker::Broker;
use impkeeper_security::vault::{KdfParams, UnlockMode, Vault};
use impkeeper_storage::{
    ClaimedTask, Database, DelegationFence, EffectReceiver, FinishOutcome, ForkRequest,
    ImpactAdmitRequest, LeaseProof, ReadBack, ReceiverError, ResultCandidateInput, ResultConflict,
    ResultEvidenceClass, ResultSelection, ResultSelectionRequest, StorageError,
};
use serde_json::Value;

use ResultEvidenceClass::{Check, Claim as Claimed, Source};

const PROJECT: &str = "project";
const TASK: &str = "task";
const SUBJECT: &str = "root-cause";
const NOW: i64 = 1_767_225_600;

struct SharedClock(Arc<FixedClock>);

impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    db: Database,
    claim: ClaimedTask,
    clock: Arc<FixedClock>,
    approvals: Arc<ApprovalStore>,
    broker: Broker,
}

fn open_orch(path: &Path, clock: &FixedClock) -> Orchestrator {
    let mut orch = Orchestrator::open(path, clock, &mut DeterministicRandom::new(7)).unwrap();
    support::activate_orchestrator(&mut orch);
    orch
}

fn setup() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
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
            PROJECT,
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
    let mut db =
        Database::open_migrated(&path, clock.as_ref(), &mut DeterministicRandom::new(4)).unwrap();
    support::activate_database(&mut db);
    let redactor = Redactor::empty();
    db.create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .unwrap();
    let claim = db
        .claim_next_task(PROJECT, "worker", 30, clock.as_ref(), &redactor)
        .unwrap()
        .unwrap();
    // Receipts 1..=5, each from its own delegation slot.
    for n in 1..=5 {
        retain_evidence(&mut db, &claim, clock.as_ref(), &format!("slot-{n}"), n);
    }
    Fixture {
        _dir: dir,
        path,
        db,
        claim,
        clock,
        approvals,
        broker,
    }
}

fn retain_evidence(
    db: &mut Database,
    claim: &ClaimedTask,
    clock: &FixedClock,
    slot: &str,
    evidence: u32,
) {
    // Retain one host-resolved verified delegation receipt as candidate evidence;
    // the worker claim carries the canary that must never reach conflict records.
    let fence = DelegationFence::from_claim(claim).unwrap();
    let origin = Instant::now();
    let now = || origin;
    let pool = DelegationPool::new(&now);
    let scope = pool
        .root(DelegationBudget {
            tokens: 10,
            seconds: 30,
            micros_eur: 0,
        })
        .unwrap();
    let assignment = Assignment {
        specialist: "writer".into(),
        objective: "fixture-write".into(),
        scope: "test-scope".into(),
        model_policy: "fixture-model".into(),
        tool_policy: "write".into(),
        inputs: vec![],
        dependencies: vec![],
        criteria: (1..=5).map(|n| n.to_string()).collect(),
        required: true,
        expensive: false,
        risk: impkeeper_security::policy::RiskTier::R2Modify,
        budget: DelegationBudget {
            tokens: 5,
            seconds: 10,
            micros_eur: 0,
        },
    };
    let authority = DelegationAuthority {
        stores: None,
        refs: TaskAuthorityRefs::default(),
    };
    let outcome = scope
        .run_durable(
            db,
            DurableAssignment {
                fence,
                slot,
                assignment: &assignment,
                authority: &authority,
            },
            clock,
            |id, _, _, _| Claim::Succeeded {
                evidence: (1..=5)
                    .map(|n: u32| Receipt {
                        assignment: id,
                        criterion: n.to_string(),
                        reference: n.to_string(),
                    })
                    .collect(),
            },
            |_, _, _| NonZeroU32::new(evidence),
        )
        .unwrap();
    assert!(matches!(
        outcome,
        impkeeper_orchestrator::delegation::Resolution::Verified(_)
    ));
}

struct NoEffects;

impl EffectReceiver for NoEffects {
    fn dispatch(&mut self, _: &str, _: &str, _: &str) -> Result<Value, ReceiverError> {
        panic!("result arbitration has no effects")
    }

    fn read_back(&self, _: &str) -> ReadBack {
        panic!("result arbitration has no effects")
    }
}

fn id(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).unwrap()
}

fn register(
    fixture: &mut Fixture,
    candidate: &str,
    digest: &str,
    evidence: u32,
    class: ResultEvidenceClass,
) -> Result<(), StorageError> {
    fixture.db.register_result_candidate(
        ResultCandidateInput {
            fence: DelegationFence::from_claim(&fixture.claim).unwrap(),
            subject: SUBJECT,
            candidate,
            producer_id: candidate,
            result_digest: digest,
            artifact_reference: "reports/result.md",
            evidence_id: id(evidence),
            evidence_class: class,
        },
        fixture.clock.as_ref(),
        &Redactor::empty(),
    )
}

fn request(db: &Database, expected_candidates: u32) -> ResultSelectionRequest<'static> {
    ResultSelectionRequest {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: db.get_task(PROJECT, TASK).unwrap().version,
        attempt: 1,
        subject: SUBJECT,
        expected_candidates,
    }
}

fn resolve(
    fixture: &mut Fixture,
    expected_candidates: u32,
    selection: ResultSelection<'_>,
) -> Result<ResultConflict, StorageError> {
    let request = request(&fixture.db, expected_candidates);
    fixture.db.resolve_result_conflict(
        request,
        selection,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    )
}

fn reason<T: std::fmt::Debug>(result: Result<T, StorageError>) -> &'static str {
    match result.unwrap_err() {
        StorageError::Conflict(reason) => reason,
        other => panic!("expected a conflict reason, got {other:?}"),
    }
}

fn complete(fixture: &mut Fixture) -> Result<(), StorageError> {
    let version = fixture.db.get_task(PROJECT, TASK)?.version;
    fixture.db.finish_task(
        PROJECT,
        TASK,
        version,
        LeaseProof {
            owner: "worker",
            lease_epoch: fixture.claim.lease.lease_epoch,
        },
        FinishOutcome::Completed,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    )?;
    Ok(())
}

const EVIDENCE_PATH: ResultSelection<'static> = ResultSelection::Evidence { actor: "host" };

#[test]
fn majority_never_resolves_and_open_conflict_blocks_completion_across_restart() {
    let mut fixture = setup();
    register(&mut fixture, "a1", "digest-a", 1, Claimed).unwrap();
    register(&mut fixture, "a2", "digest-a", 2, Claimed).unwrap();
    assert!(
        fixture
            .db
            .list_result_conflicts(PROJECT, TASK)
            .unwrap()
            .is_empty()
    );
    register(&mut fixture, "a3", "digest-a", 3, Claimed).unwrap();
    register(&mut fixture, "b1", "digest-b", 4, Claimed).unwrap();

    assert_eq!(
        reason(resolve(&mut fixture, 4, EVIDENCE_PATH)),
        "result_evidence_tied"
    );
    assert!(matches!(
        complete(&mut fixture),
        Err(StorageError::ConflictReviewBlocked { .. })
    ));

    let conflicts = fixture.db.list_result_conflicts(PROJECT, TASK).unwrap();
    fixture.db = Database::open(&fixture.path).unwrap();
    assert_eq!(
        fixture.db.list_result_conflicts(PROJECT, TASK).unwrap(),
        conflicts
    );
    assert!(conflicts[0].is_open());

    fixture.clock.advance(31);
    let mut orch = open_orch(&fixture.path, fixture.clock.as_ref());
    let report = orch
        .recover(
            PROJECT,
            &mut NoEffects,
            &std::collections::HashMap::from([(TASK.to_string(), TaskRevalidation::all_clear())]),
            None,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    assert!(
        report
            .blocked
            .iter()
            .any(|b| b.task_id == TASK && b.reason == "conflict_review_required")
    );
    let blocked = orch.database().get_task(PROJECT, TASK).unwrap();
    assert_eq!(blocked.status, TaskStatus::Blocked);
    orch.database_mut()
        .retry_task(
            PROJECT,
            TASK,
            blocked.version,
            None,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    let claim = |orch: &mut Orchestrator, clock: &FixedClock| {
        orch.claim_next(PROJECT, "worker-2", 30, clock, &Redactor::empty())
            .unwrap()
    };
    assert!(claim(&mut orch, &fixture.clock).is_none());

    let request = request(orch.database(), 4);
    let scope = result_selection_approval_scope(&request, "b1", "digest-b");
    let approval = fixture.approvals.submit(scope.clone(), None, true).unwrap();
    fixture
        .approvals
        .approve(&approval, &scope, "owner", None)
        .unwrap();
    orch.select_result_as_owner(
        request,
        "b1",
        &ConflictPromotionAuthority {
            stores: Some(AuthorityStores {
                approvals: &fixture.approvals,
                broker: &fixture.broker,
            }),
            refs: TaskAuthorityRefs {
                approval_ids: vec![approval],
                ..TaskAuthorityRefs::default()
            },
        },
        fixture.clock.as_ref(),
        &Redactor::empty(),
    )
    .unwrap();
    let claimed = claim(&mut orch, &fixture.clock).expect("claimable after selection");
    assert_eq!(claimed.task.task_id, TASK);
}

#[test]
fn stronger_evidence_beats_a_majority_once() {
    let mut fixture = setup();
    for (candidate, evidence) in [("a1", 1), ("a2", 2), ("a3", 3)] {
        register(&mut fixture, candidate, "digest-a", evidence, Claimed).unwrap();
    }
    register(&mut fixture, "b1", "digest-b", 4, Check).unwrap();

    assert_eq!(
        reason(resolve(&mut fixture, 3, EVIDENCE_PATH)),
        "result_candidates_changed"
    );
    let mut stale = request(&fixture.db, 4);
    stale.expected_task_version -= 1;
    assert!(matches!(
        fixture.db.resolve_result_conflict(
            stale,
            EVIDENCE_PATH,
            fixture.clock.as_ref(),
            &Redactor::empty()
        ),
        Err(StorageError::VersionConflict { .. })
    ));

    let resolved = resolve(&mut fixture, 4, EVIDENCE_PATH).unwrap();
    assert_eq!(resolved.selected_candidate.as_deref(), Some("b1"));
    assert_eq!(resolved.method.as_deref(), Some("evidence"));
    assert_eq!(resolved.candidates.len(), 4);
    assert_eq!(
        reason(resolve(&mut fixture, 4, EVIDENCE_PATH)),
        "result_conflict_closed"
    );
    assert_eq!(
        reason(register(&mut fixture, "c1", "digest-c", 5, Check)),
        "result_conflict_closed"
    );
    fixture.db = Database::open(&fixture.path).unwrap();
    assert_eq!(
        fixture.db.list_result_conflicts(PROJECT, TASK).unwrap(),
        vec![resolved]
    );
    complete(&mut fixture).unwrap();
}

#[test]
fn shared_receipt_is_not_evidence_and_review_must_be_independent() {
    let mut fixture = setup();
    register(&mut fixture, "a1", "digest-a", 1, Source).unwrap();
    register(&mut fixture, "b1", "digest-b", 1, Claimed).unwrap();
    assert_eq!(
        reason(resolve(&mut fixture, 2, EVIDENCE_PATH)),
        "result_evidence_shared"
    );
    let review = |reviewer_id, candidate, evidence| ResultSelection::Review {
        reviewer_id,
        candidate,
        evidence_id: id(evidence),
    };
    // A second receipt number held by a candidate's slot is not independent.
    retain_evidence(
        &mut fixture.db,
        &fixture.claim,
        fixture.clock.as_ref(),
        "slot-6",
        6,
    );
    rusqlite::Connection::open(&fixture.path)
        .unwrap()
        .execute(
            "INSERT INTO delegation_receipts
                (project_id, task_id, slot, criterion_index, evidence_id)
             VALUES (?1, ?2, 'slot-1', 5, 7)",
            [PROJECT, TASK],
        )
        .unwrap();
    for (selection, expected) in [
        (review("judge", "a1", 7), "result_review_evidence_reused"),
        (review("a1", "a1", 5), "result_review_not_independent"),
        (review("judge", "a1", 1), "result_review_evidence_reused"),
        (review("judge", "a1", 99), "result_evidence_missing"),
        (review("judge", "b1", 5), "result_review_weaker_evidence"),
    ] {
        assert_eq!(reason(resolve(&mut fixture, 2, selection)), expected);
    }
    let resolved = resolve(&mut fixture, 2, review("judge", "a1", 5)).unwrap();
    assert_eq!(resolved.selected_candidate.as_deref(), Some("a1"));
    assert_eq!(resolved.review_evidence_id, Some(id(5)));
    complete(&mut fixture).unwrap();
}

#[test]
fn owner_decision_needs_the_exact_approval() {
    let mut fixture = setup();
    register(&mut fixture, "a1", "digest-a", 1, Claimed).unwrap();
    register(&mut fixture, "b1", "digest-b", 2, Claimed).unwrap();
    let request = request(&fixture.db, 2);
    let scope = result_selection_approval_scope(&request, "b1", "digest-b");
    let approval = fixture.approvals.submit(scope.clone(), None, true).unwrap();
    fixture
        .approvals
        .approve(&approval, &scope, "owner-principal", None)
        .unwrap();
    // Same candidate name, different digest: not the set the owner approved.
    let other = result_selection_approval_scope(&request, "b1", "digest-x");
    let other_approval = fixture.approvals.submit(other.clone(), None, true).unwrap();
    fixture
        .approvals
        .approve(&other_approval, &other, "owner", None)
        .unwrap();
    let mut orch = open_orch(&fixture.path, fixture.clock.as_ref());
    let decide = |orch: &mut Orchestrator, candidate: &str, approval_ids: Vec<String>| {
        orch.select_result_as_owner(
            request,
            candidate,
            &ConflictPromotionAuthority {
                stores: Some(AuthorityStores {
                    approvals: &fixture.approvals,
                    broker: &fixture.broker,
                }),
                refs: TaskAuthorityRefs {
                    approval_ids,
                    ..TaskAuthorityRefs::default()
                },
            },
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
    };
    let label = |result: Result<ResultConflict, OrchestratorError>| result.unwrap_err().label();
    assert_eq!(label(decide(&mut orch, "b1", vec![])), "approval_missing");
    assert_eq!(
        label(decide(&mut orch, "a1", vec![approval.clone()])),
        "approval_denied"
    );
    assert_eq!(
        label(decide(&mut orch, "b1", vec![other_approval])),
        "approval_denied"
    );
    assert_eq!(
        label(orch.select_result(
            request,
            ResultSelection::Owner {
                actor: "owner",
                candidate: "b1"
            },
            fixture.clock.as_ref(),
            &Redactor::empty()
        )),
        "approval_missing"
    );
    let resolved = decide(&mut orch, "b1", vec![approval]).unwrap();
    assert_eq!(resolved.method.as_deref(), Some("owner"));
    assert_eq!(resolved.selected_candidate.as_deref(), Some("b1"));
    assert_eq!(resolved.resolved_by.as_deref(), Some("owner-principal"));
}

#[test]
fn registration_is_fenced_project_scoped_and_refuses_secret_like_values() {
    let mut fixture = setup();
    let secret = "CANARY-result-secret-value";
    let redactor = Redactor::new([secret.to_string()]).unwrap();
    let error = fixture.db.register_result_candidate(
        ResultCandidateInput {
            fence: DelegationFence::from_claim(&fixture.claim).unwrap(),
            subject: SUBJECT,
            candidate: "a1",
            producer_id: "a1",
            result_digest: secret,
            artifact_reference: "reports/result.md",
            evidence_id: id(1),
            evidence_class: Claimed,
        },
        fixture.clock.as_ref(),
        &redactor,
    );
    assert_eq!(reason(error), "result_redaction");
    assert_eq!(
        reason(register(&mut fixture, "a1", "digest-a", 99, Claimed)),
        "result_evidence_missing"
    );
    register(&mut fixture, "a1", "digest-a", 1, Claimed).unwrap();
    assert_eq!(
        reason(register(&mut fixture, "a1", "digest-b", 2, Claimed)),
        "result_duplicate_candidate"
    );
    assert!(fixture.db.list_result_conflicts("other", TASK).is_err());
    fixture.clock.advance(31);
    assert!(register(&mut fixture, "b1", "digest-b", 2, Claimed).is_err());
}

#[test]
fn rival_receipts_from_one_slot_are_not_independent_evidence() {
    let mut fixture = setup();
    rusqlite::Connection::open(&fixture.path)
        .unwrap()
        .execute(
            "INSERT INTO delegation_receipts
                (project_id, task_id, slot, criterion_index, evidence_id)
             VALUES (?1, ?2, 'slot-1', 5, 7)",
            [PROJECT, TASK],
        )
        .unwrap();
    register(&mut fixture, "a1", "digest-a", 1, Check).unwrap();
    register(&mut fixture, "b1", "digest-b", 7, Claimed).unwrap();
    assert_eq!(
        reason(resolve(&mut fixture, 2, EVIDENCE_PATH)),
        "result_evidence_shared"
    );
}

#[test]
fn differing_result_beyond_the_limit_opens_an_owner_only_conflict() {
    let mut fixture = setup();
    for n in 0..16 {
        register(&mut fixture, &format!("a{n}"), "digest-a", 1, Check).unwrap();
    }
    assert_eq!(
        reason(register(&mut fixture, "a16", "digest-a", 2, Claimed)),
        "result_candidate_limit"
    );
    assert!(
        fixture
            .db
            .list_result_conflicts(PROJECT, TASK)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        reason(register(&mut fixture, "b1", "digest-b", 2, Check)),
        "result_candidate_limit"
    );
    let conflicts = fixture.db.list_result_conflicts(PROJECT, TASK).unwrap();
    assert!(conflicts[0].is_open() && conflicts[0].overflowed);
    assert!(matches!(
        complete(&mut fixture),
        Err(StorageError::ConflictReviewBlocked { .. })
    ));
    for selection in [
        EVIDENCE_PATH,
        ResultSelection::Review {
            reviewer_id: "judge",
            candidate: "a0",
            evidence_id: id(3),
        },
    ] {
        assert_eq!(
            reason(resolve(&mut fixture, 16, selection)),
            "result_candidates_overflow"
        );
    }
}

#[test]
fn open_conflict_blocks_impact_admission_and_fork() {
    let mut fixture = setup();
    register(&mut fixture, "a1", "digest-a", 1, Claimed).unwrap();
    register(&mut fixture, "b1", "digest-b", 2, Claimed).unwrap();
    let declaration = ImpactDeclaration {
        changed_files: vec!["src/a.rs".into()],
        external_effect: false,
        external_effect_key: None,
        targets: vec![],
    };
    let budget = ImpactBudget {
        max_changed_files: 1,
        max_external_effects: 0,
        max_distinct_targets: 0,
    };
    let admitted = fixture.db.admit_impact_action(
        &ImpactAdmitRequest {
            project_id: PROJECT,
            task_id: TASK,
            action_id: "action-1",
            declaration: &declaration,
            budget: &budget,
            approval_id: None,
            approval_scope_hash: None,
            pending_approval: None,
            approval_expires_at: None,
        },
        LeaseProof {
            owner: "worker",
            lease_epoch: fixture.claim.lease.lease_epoch,
        },
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert!(matches!(
        admitted,
        Err(StorageError::ConflictReviewBlocked { .. })
    ));
    let forked = fixture.db.fork_task(
        &ForkRequest {
            project_id: PROJECT,
            origin_task_id: TASK,
            checkpoint_version: 1,
            new_task_id: "forked",
            worktree_ref: "worktrees/forked",
        },
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert!(matches!(
        forked,
        Err(StorageError::Fork("fork_conflict_open"))
    ));
}

#[test]
fn selection_is_refused_under_emergency_stop_and_for_a_terminal_task() {
    let mut fixture = setup();
    register(&mut fixture, "a1", "digest-a", 1, Check).unwrap();
    register(&mut fixture, "b1", "digest-b", 2, Claimed).unwrap();
    let version = fixture.db.get_task(PROJECT, TASK).unwrap().version;
    fixture
        .db
        .cancel_task(
            PROJECT,
            TASK,
            version,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    assert_eq!(
        reason(resolve(&mut fixture, 2, EVIDENCE_PATH)),
        "result_task_state"
    );
    fixture
        .db
        .activate_emergency_stop("owner", fixture.clock.as_ref())
        .unwrap();
    let refused = resolve(&mut fixture, 2, EVIDENCE_PATH).unwrap_err();
    assert!(refused.to_string().contains("emergency_stop"), "{refused}");
    assert!(fixture.db.list_result_conflicts(PROJECT, TASK).unwrap()[0].is_open());
}
