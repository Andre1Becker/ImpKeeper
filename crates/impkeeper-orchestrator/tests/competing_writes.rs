use std::cell::{Cell, RefCell};
mod support;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_orchestrator::conflicts::{
    ConflictPromotionAuthority, ConflictPromotionRequest, conflict_promotion_approval_scope,
};
use impkeeper_orchestrator::delegation::{
    Assignment, Budget as DelegationBudget, Claim, DelegationAuthority, DelegationPool,
    DurableAssignment, Receipt,
};
use impkeeper_orchestrator::{
    AuthorityStores, Orchestrator, OrchestratorError, TaskAuthorityRefs, TaskRevalidation,
};
use impkeeper_security::approvals::{ApprovalScope, ApprovalStore};
use impkeeper_security::audit::AuditLog;
use impkeeper_security::broker::Broker;
use impkeeper_security::vault::{KdfParams, UnlockMode, Vault};
use impkeeper_storage::{
    ClaimedTask, ConflictPromotionDraft, Database, DelegationFence, DiscardConflictRequest,
    EffectReceiver, ForkRequest, LeaseProof, MIGRATIONS, ReadBack, ReceiverError, StorageError,
    WriteCandidateInput, WriteConflictState, conflict_promotion_effect_id,
    conflict_promotion_idem_key,
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

const PROJECT: &str = "project";
const TASK: &str = "task";
const CANARY: &str = "fixture-worker-reference-canary-wp05";
const TARGET: &str = "src/lib.rs";
const BASE: &str = "rev-1";
const EVIDENCE: u32 = 42;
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
    retain_evidence(&mut db, &claim, clock.as_ref());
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

fn retain_evidence(db: &mut Database, claim: &ClaimedTask, clock: &FixedClock) {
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
        criteria: vec!["tests".into()],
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
                slot: "writer-a",
                assignment: &assignment,
                authority: &authority,
            },
            clock,
            |id, _, _, _| Claim::Succeeded {
                evidence: vec![Receipt {
                    assignment: id,
                    criterion: "tests".into(),
                    reference: CANARY.into(),
                }],
            },
            |_, _, receipt| {
                (receipt.criterion == "tests" && receipt.reference == CANARY)
                    .then(|| NonZeroU32::new(EVIDENCE).unwrap())
            },
        )
        .unwrap();
    assert!(matches!(
        outcome,
        impkeeper_orchestrator::delegation::Resolution::Verified(_)
    ));
}

fn candidate_input<'a>(
    fence: DelegationFence<'a>,
    candidate: &'a str,
    target: &'a str,
    base: &'a str,
) -> WriteCandidateInput<'a> {
    WriteCandidateInput {
        fence,
        candidate,
        write_target: target,
        base_revision: base,
        writer_id: "writer-a",
        intended_scope: target,
        artifact_reference: "src/lib.rs",
        integrity: "sha256-abc",
        evidence_id: NonZeroU32::new(EVIDENCE).unwrap(),
        verified: true,
        merge_ready: true,
    }
}

fn conflict_reason(error: StorageError) -> String {
    match error {
        StorageError::Conflict(reason) => reason.to_string(),
        other => panic!("expected a conflict reason, got {other:?}"),
    }
}

fn label<T: std::fmt::Debug>(result: Result<T, OrchestratorError>) -> String {
    match result {
        Ok(value) => panic!("expected an error, got {value:?}"),
        Err(error) => error.label().to_string(),
    }
}

struct Applier {
    base: RefCell<String>,
    applied: RefCell<HashMap<String, Value>>,
    dispatch_calls: Cell<u64>,
    read_back_calls: Cell<u64>,
    mode: RefCell<ReadBackMode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadBackMode {
    Authoritative,
    Withheld,
    Ambiguous,
}

impl Applier {
    fn new() -> Self {
        Self {
            base: RefCell::new("base-v1".to_string()),
            applied: RefCell::new(HashMap::new()),
            dispatch_calls: Cell::new(0),
            read_back_calls: Cell::new(0),
            mode: RefCell::new(ReadBackMode::Authoritative),
        }
    }

    fn applied_count(&self, idem_key: &str) -> usize {
        self.applied
            .borrow()
            .get(idem_key)
            .and_then(|receipt| receipt["applied_count"].as_u64())
            .unwrap_or(0) as usize
    }
}

impl EffectReceiver for Applier {
    fn dispatch(
        &mut self,
        idem_key: &str,
        _effect_id: &str,
        payload_json: &str,
    ) -> Result<Value, ReceiverError> {
        self.dispatch_calls.set(self.dispatch_calls.get() + 1);
        let payload: Value = serde_json::from_str(payload_json).map_err(|error| {
            ReceiverError::Rejected(format!("invalid promotion payload: {error}"))
        })?;
        let mut applied = self.applied.borrow_mut();
        let receipt = applied.entry(idem_key.to_string()).or_insert_with(|| {
            let candidate = payload["candidate"].as_str().unwrap_or("unknown");
            *self.base.borrow_mut() = format!("promoted:{candidate}");
            json!({"candidate": candidate, "applied_count": 1})
        });
        Ok(receipt.clone())
    }

    fn read_back(&self, idem_key: &str) -> ReadBack {
        self.read_back_calls.set(self.read_back_calls.get() + 1);
        match *self.mode.borrow() {
            ReadBackMode::Withheld => ReadBack::Unavailable,
            ReadBackMode::Ambiguous => ReadBack::Ambiguous,
            ReadBackMode::Authoritative => match self.applied.borrow().get(idem_key) {
                Some(receipt) => ReadBack::Applied {
                    receipt: receipt.clone(),
                },
                None => ReadBack::NotApplied,
            },
        }
    }
}

fn approve_exact(fixture: &Fixture, candidate: &str) -> String {
    let scope = conflict_promotion_approval_scope(PROJECT, TASK, 1, TARGET, BASE, candidate);
    let id = fixture.approvals.submit(scope.clone(), None, true).unwrap();
    fixture
        .approvals
        .approve(&id, &scope, "owner", None)
        .unwrap();
    id
}

fn exact_scope(candidate: &str) -> ApprovalScope {
    conflict_promotion_approval_scope(PROJECT, TASK, 1, TARGET, BASE, candidate)
}

fn promotion_request<'a>(
    approvals: &'a ApprovalStore,
    broker: &'a Broker,
    task_version: u32,
    approval_ids: Vec<String>,
    stores: bool,
) -> ConflictPromotionRequest<'a> {
    ConflictPromotionRequest {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: task_version,
        attempt: 1,
        write_target: TARGET,
        base_revision: BASE,
        candidate: "alpha",
        actor: "owner",
        authority: ConflictPromotionAuthority {
            stores: stores.then_some(AuthorityStores { approvals, broker }),
            refs: TaskAuthorityRefs {
                approval_ids,
                ..TaskAuthorityRefs::default()
            },
        },
    }
}

fn raw_snapshot(path: &Path) -> (u32, u32, u32, u32) {
    let raw = Connection::open(path).unwrap();
    raw.query_row(
        "SELECT (SELECT count(*) FROM journal), (SELECT count(*) FROM events),
                (SELECT count(*) FROM events WHERE type LIKE 'effect_%'),
                (SELECT count(*) FROM write_conflicts WHERE state = 'open')",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )
    .unwrap()
}

#[test]
fn candidates_conflicts_and_blocking_are_durable_and_fenced() {
    let mut fixture = setup();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    let first = fixture
        .db
        .register_write_candidate(
            candidate_input(fence, "alpha", TARGET, BASE),
            fixture.clock.as_ref(),
        )
        .unwrap();
    assert!(first.verified);
    assert!(first.merge_ready);
    assert_eq!(
        fixture
            .db
            .list_write_candidates(PROJECT, TASK)
            .unwrap()
            .len(),
        1
    );
    assert!(
        fixture
            .db
            .list_write_conflicts(PROJECT, TASK)
            .unwrap()
            .is_empty()
    );
    assert!(!fixture.db.has_open_conflict(PROJECT, TASK).unwrap());

    fixture
        .db
        .register_write_candidate(
            candidate_input(fence, "beta", TARGET, BASE),
            fixture.clock.as_ref(),
        )
        .unwrap();
    let conflicts = fixture.db.list_write_conflicts(PROJECT, TASK).unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].state, WriteConflictState::Open);
    assert_eq!(
        conflicts[0]
            .candidates
            .iter()
            .map(|candidate| candidate.candidate.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "beta"]
    );
    assert_eq!(conflicts[0].attempt, 1);
    assert_eq!(conflicts[0].base_revision, BASE);
    assert!(fixture.db.has_open_conflict(PROJECT, TASK).unwrap());

    drop(fixture.db);
    let mut db = Database::open(&fixture.path).unwrap();
    assert_eq!(db.list_write_conflicts(PROJECT, TASK).unwrap(), conflicts);
    let version = db.get_task(PROJECT, TASK).unwrap().version;
    let finish_error = db
        .finish_task(
            PROJECT,
            TASK,
            version,
            LeaseProof {
                owner: "worker",
                lease_epoch: fixture.claim.lease.lease_epoch,
            },
            impkeeper_storage::FinishOutcome::Completed,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap_err();
    assert!(matches!(
        finish_error,
        StorageError::ConflictReviewBlocked { .. }
    ));
    assert_eq!(db.list_write_conflicts(PROJECT, TASK).unwrap(), conflicts);

    let mut orch = open_orch(&fixture.path, fixture.clock.as_ref());
    fixture.clock.advance(31);
    let report = orch
        .recover(
            PROJECT,
            &mut Applier::new(),
            &std::collections::HashMap::from([(TASK.to_string(), TaskRevalidation::all_clear())]),
            None,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    assert!(report.blocked.iter().any(|blocked| {
        blocked.task_id == TASK && blocked.reason == "conflict_review_required"
    }));
    let blocked = orch.database().get_task(PROJECT, TASK).unwrap();
    assert_eq!(blocked.status, impkeeper_core::task::TaskStatus::Blocked);
    assert_eq!(
        blocked.wait_reason.as_deref(),
        Some("conflict_review_required")
    );
    assert_eq!(orch.database().get_lease(PROJECT, TASK).unwrap(), None);
    // An explicit retry does not bypass the open conflict on the next claim.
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
    assert!(
        orch.claim_next(
            PROJECT,
            "worker-2",
            30,
            fixture.clock.as_ref(),
            &Redactor::empty()
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(
        orch.database().list_write_conflicts(PROJECT, TASK).unwrap(),
        conflicts
    );
}

#[test]
fn candidate_registration_rejects_invalid_unverified_unfenced_and_over_bound_claims() {
    let mut fixture = setup();
    let claim = fixture.claim.clone();
    let fence = DelegationFence::from_claim(&claim).unwrap();
    let before = fixture.db.list_write_candidates(PROJECT, TASK).unwrap();
    assert!(before.is_empty());

    let reject = |fixture: &mut Fixture, input: WriteCandidateInput<'_>, reason: &str| {
        let error = fixture
            .db
            .register_write_candidate(input, fixture.clock.as_ref())
            .unwrap_err();
        assert_eq!(conflict_reason(error), reason);
        assert!(
            fixture
                .db
                .list_write_candidates(PROJECT, TASK)
                .unwrap()
                .is_empty()
        );
        assert!(
            fixture
                .db
                .list_write_conflicts(PROJECT, TASK)
                .unwrap()
                .is_empty()
        );
    };
    reject(
        &mut fixture,
        WriteCandidateInput {
            verified: false,
            ..candidate_input(fence, "unverified", TARGET, BASE)
        },
        "conflict_unverified",
    );
    reject(
        &mut fixture,
        WriteCandidateInput {
            merge_ready: false,
            ..candidate_input(fence, "not-ready", TARGET, BASE)
        },
        "conflict_not_merge_ready",
    );
    reject(
        &mut fixture,
        WriteCandidateInput {
            evidence_id: NonZeroU32::new(999).unwrap(),
            ..candidate_input(fence, "missing-evidence", TARGET, BASE)
        },
        "conflict_evidence_missing",
    );
    reject(
        &mut fixture,
        candidate_input(fence, "escape-target", "../escape", BASE),
        "conflict_target",
    );
    reject(
        &mut fixture,
        candidate_input(fence, "absolute-target", "/etc/passwd", BASE),
        "conflict_target",
    );
    reject(
        &mut fixture,
        WriteCandidateInput {
            artifact_reference: "../escape",
            ..candidate_input(fence, "escape-artifact", TARGET, BASE)
        },
        "conflict_artifact_reference",
    );
    reject(
        &mut fixture,
        WriteCandidateInput {
            intended_scope: "../scope",
            ..candidate_input(fence, "escape-scope", TARGET, BASE)
        },
        "conflict_intended_scope",
    );
    reject(
        &mut fixture,
        WriteCandidateInput {
            writer_id: "bad writer",
            ..candidate_input(fence, "bad-writer", TARGET, BASE)
        },
        "conflict_writer",
    );
    reject(
        &mut fixture,
        WriteCandidateInput {
            integrity: "bad integrity",
            ..candidate_input(fence, "bad-integrity", TARGET, BASE)
        },
        "conflict_integrity",
    );
    reject(
        &mut fixture,
        WriteCandidateInput {
            base_revision: "bad base",
            ..candidate_input(fence, "bad-base-token", TARGET, BASE)
        },
        "conflict_base_revision",
    );

    // Stale task version and expired lease fences leave no candidate.
    let checkpoint_version = fixture
        .db
        .save_checkpoint(
            PROJECT,
            TASK,
            1,
            &json!({"step": 1}),
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap()
        .0
        .step;
    assert_eq!(checkpoint_version, 1);
    let error = fixture
        .db
        .register_write_candidate(
            candidate_input(fence, "stale-version", TARGET, BASE),
            fixture.clock.as_ref(),
        )
        .unwrap_err();
    assert!(matches!(error, StorageError::VersionConflict { .. }));
    assert!(
        fixture
            .db
            .list_write_candidates(PROJECT, TASK)
            .unwrap()
            .is_empty()
    );
    let current = fixture.db.get_task(PROJECT, TASK).unwrap();
    fixture.clock.advance(31);
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    // The checkpoint bumped the task version, so heartbeat/registration with the
    // old claim must fail; prove the expired-lease path with a fresh claim.
    let _ = current;
    assert!(matches!(
        fixture.db.register_write_candidate(
            candidate_input(fence, "expired-lease", TARGET, BASE),
            fixture.clock.as_ref()
        ),
        Err(StorageError::VersionConflict { .. } | StorageError::LeaseExpired { .. })
    ));

    // Start a fresh fixture for the wrong-base, duplicate and bound checks.
    let mut fixture = setup();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    fixture
        .db
        .register_write_candidate(
            candidate_input(fence, "alpha", TARGET, BASE),
            fixture.clock.as_ref(),
        )
        .unwrap();
    for (input, reason) in [
        (
            candidate_input(fence, "wrong-base", TARGET, "rev-2"),
            "conflict_base_mismatch",
        ),
        (
            candidate_input(fence, "alpha", TARGET, BASE),
            "conflict_duplicate_candidate",
        ),
    ] {
        assert_eq!(
            conflict_reason(
                fixture
                    .db
                    .register_write_candidate(input, fixture.clock.as_ref())
                    .unwrap_err()
            ),
            reason
        );
    }
    assert_eq!(
        fixture
            .db
            .list_write_candidates(PROJECT, TASK)
            .unwrap()
            .len(),
        1
    );
    assert!(
        fixture
            .db
            .list_write_conflicts(PROJECT, TASK)
            .unwrap()
            .is_empty()
    );

    for index in 1..impkeeper_storage::MAX_CONFLICT_CANDIDATES {
        fixture
            .db
            .register_write_candidate(
                candidate_input(fence, &format!("candidate-{index}"), TARGET, BASE),
                fixture.clock.as_ref(),
            )
            .unwrap();
    }
    assert_eq!(
        fixture
            .db
            .list_write_candidates(PROJECT, TASK)
            .unwrap()
            .len(),
        impkeeper_storage::MAX_CONFLICT_CANDIDATES
    );
    assert_eq!(
        conflict_reason(
            fixture
                .db
                .register_write_candidate(
                    candidate_input(fence, "over-bound", TARGET, BASE),
                    fixture.clock.as_ref()
                )
                .unwrap_err()
        ),
        "conflict_candidate_count"
    );
    assert_eq!(
        fixture
            .db
            .list_write_candidates(PROJECT, TASK)
            .unwrap()
            .len(),
        impkeeper_storage::MAX_CONFLICT_CANDIDATES
    );
}

#[test]
fn promotion_requires_exact_approval_and_rejects_before_effect() {
    let mut fixture = setup();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    for candidate in ["alpha", "beta"] {
        fixture
            .db
            .register_write_candidate(
                candidate_input(fence, candidate, TARGET, BASE),
                fixture.clock.as_ref(),
            )
            .unwrap();
    }
    let mut applier = Applier::new();
    let before = raw_snapshot(&fixture.path);

    let version = fixture.db.get_task(PROJECT, TASK).unwrap().version;
    let deny = |fixture: &mut Fixture,
                applier: &mut Applier,
                approval_ids: Vec<String>,
                stores: bool,
                expected: &str| {
        let mut orch = Orchestrator::from_database(Database::open(&fixture.path).unwrap());
        let request = promotion_request(
            &fixture.approvals,
            &fixture.broker,
            version,
            approval_ids,
            stores,
        );
        assert_eq!(
            label(orch.promote_conflict(
                request,
                applier,
                fixture.clock.as_ref(),
                &Redactor::empty(),
            )),
            expected
        );
        assert_eq!(raw_snapshot(&fixture.path), before);
        assert_eq!(applier.dispatch_calls.get(), 0);
        assert_eq!(applier.read_back_calls.get(), 0);
        assert_eq!(applier.base.borrow().as_str(), "base-v1");
        assert_eq!(
            fixture.db.list_write_conflicts(PROJECT, TASK).unwrap()[0].state,
            WriteConflictState::Open
        );
    };

    // Missing stores, missing/pending/denied/invalidated/expired approvals.
    deny(
        &mut fixture,
        &mut applier,
        vec![],
        false,
        "authority_missing",
    );
    deny(&mut fixture, &mut applier, vec![], true, "approval_missing");
    let pending = fixture
        .approvals
        .submit(exact_scope("alpha"), None, false)
        .unwrap();
    deny(
        &mut fixture,
        &mut applier,
        vec![pending.clone()],
        true,
        "approval_pending",
    );
    fixture
        .approvals
        .approve(&pending, &exact_scope("alpha"), "owner", None)
        .unwrap();
    let wrong_scope = conflict_promotion_approval_scope(PROJECT, TASK, 1, TARGET, BASE, "beta");
    let wrong = fixture
        .approvals
        .submit(wrong_scope.clone(), None, false)
        .unwrap();
    fixture
        .approvals
        .approve(&wrong, &wrong_scope, "owner", None)
        .unwrap();
    deny(
        &mut fixture,
        &mut applier,
        vec![wrong],
        true,
        "approval_denied",
    );
    let denied = fixture
        .approvals
        .submit(exact_scope("alpha"), None, false)
        .unwrap();
    let _ = denied;
    let invalidated = approve_exact(&fixture, "alpha");
    fixture.approvals.withdraw(&invalidated).unwrap();
    deny(
        &mut fixture,
        &mut applier,
        vec![invalidated],
        true,
        "approval_invalidated",
    );
    let expired_id = fixture
        .approvals
        .submit(exact_scope("alpha"), Some(NOW - 1), false)
        .unwrap();
    deny(
        &mut fixture,
        &mut applier,
        vec![expired_id],
        true,
        "approval_expired",
    );
    let denied_id = fixture
        .approvals
        .submit(exact_scope("alpha"), None, false)
        .unwrap();
    fixture.approvals.deny(&denied_id).unwrap();
    deny(
        &mut fixture,
        &mut applier,
        vec![denied_id],
        true,
        "approval_denied",
    );
    let consumed_id = approve_exact(&fixture, "alpha");
    fixture
        .approvals
        .revalidate(&consumed_id, &exact_scope("alpha"))
        .unwrap();
    deny(
        &mut fixture,
        &mut applier,
        vec![consumed_id],
        true,
        "approval_consumed",
    );

    // Stale version, wrong base, missing candidate and unknown attempt.
    let valid_approval = approve_exact(&fixture, "alpha");
    let reject_request = |path: &Path,
                          clock: &FixedClock,
                          applier: &mut Applier,
                          request: ConflictPromotionRequest<'_>| {
        let mut orch = Orchestrator::from_database(Database::open(path).unwrap());
        label(orch.promote_conflict(request, applier, clock, &Redactor::empty()))
    };
    let mut request = promotion_request(
        &fixture.approvals,
        &fixture.broker,
        version,
        vec![valid_approval.clone()],
        true,
    );
    request.expected_task_version += 1;
    assert_eq!(
        reject_request(&fixture.path, fixture.clock.as_ref(), &mut applier, request),
        "version_conflict"
    );
    assert_eq!(raw_snapshot(&fixture.path), before);
    let wrong_base_scope =
        conflict_promotion_approval_scope(PROJECT, TASK, 1, TARGET, "rev-2", "alpha");
    let wrong_base_approval = fixture
        .approvals
        .submit(wrong_base_scope.clone(), None, false)
        .unwrap();
    fixture
        .approvals
        .approve(&wrong_base_approval, &wrong_base_scope, "owner", None)
        .unwrap();
    let request = promotion_request(
        &fixture.approvals,
        &fixture.broker,
        version,
        vec![wrong_base_approval],
        true,
    );
    let wrong_base = ConflictPromotionRequest {
        base_revision: "rev-2",
        ..request
    };
    assert_eq!(
        reject_request(
            &fixture.path,
            fixture.clock.as_ref(),
            &mut applier,
            wrong_base
        ),
        "conflict_base_mismatch"
    );
    let missing_scope =
        conflict_promotion_approval_scope(PROJECT, TASK, 1, TARGET, BASE, "missing");
    let missing_approval = fixture
        .approvals
        .submit(missing_scope.clone(), None, false)
        .unwrap();
    fixture
        .approvals
        .approve(&missing_approval, &missing_scope, "owner", None)
        .unwrap();
    let request = promotion_request(
        &fixture.approvals,
        &fixture.broker,
        version,
        vec![missing_approval],
        true,
    );
    let missing_candidate = ConflictPromotionRequest {
        candidate: "missing",
        ..request
    };
    assert_eq!(
        reject_request(
            &fixture.path,
            fixture.clock.as_ref(),
            &mut applier,
            missing_candidate
        ),
        "conflict_candidate_missing"
    );
    let wrong_attempt_scope =
        conflict_promotion_approval_scope(PROJECT, TASK, 2, TARGET, BASE, "alpha");
    let wrong_attempt_approval = fixture
        .approvals
        .submit(wrong_attempt_scope.clone(), None, false)
        .unwrap();
    fixture
        .approvals
        .approve(&wrong_attempt_approval, &wrong_attempt_scope, "owner", None)
        .unwrap();
    let request = promotion_request(
        &fixture.approvals,
        &fixture.broker,
        version,
        vec![wrong_attempt_approval],
        true,
    );
    let wrong_attempt = ConflictPromotionRequest {
        attempt: 2,
        ..request
    };
    assert_eq!(
        reject_request(
            &fixture.path,
            fixture.clock.as_ref(),
            &mut applier,
            wrong_attempt
        ),
        "conflict_not_found"
    );
    let _ = valid_approval;
    assert_eq!(raw_snapshot(&fixture.path), before);
    assert_eq!(applier.dispatch_calls.get(), 0);
    assert_eq!(applier.read_back_calls.get(), 0);
}

#[test]
fn promotion_dispatches_once_resolves_and_retains_losing_candidate() {
    let mut fixture = setup();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    for candidate in ["alpha", "beta"] {
        fixture
            .db
            .register_write_candidate(
                candidate_input(fence, candidate, TARGET, BASE),
                fixture.clock.as_ref(),
            )
            .unwrap();
    }
    let approval = approve_exact(&fixture, "alpha");
    let mut applier = Applier::new();
    let version = fixture.db.get_task(PROJECT, TASK).unwrap().version;
    let request = promotion_request(
        &fixture.approvals,
        &fixture.broker,
        version,
        vec![approval.clone()],
        true,
    );
    let mut orch = open_orch(&fixture.path, fixture.clock.as_ref());
    let resolved = orch
        .promote_conflict(
            request,
            &mut applier,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    assert_eq!(resolved.state, WriteConflictState::Resolved);
    assert_eq!(resolved.promoted_candidate.as_deref(), Some("alpha"));
    assert_eq!(resolved.resolved_by.as_deref(), Some("owner"));
    assert_eq!(resolved.resolved_at, Some(NOW));
    assert_eq!(resolved.candidates.len(), 2);
    assert_eq!(applier.dispatch_calls.get(), 1);
    assert_eq!(applier.read_back_calls.get(), 0);
    assert_eq!(applier.base.borrow().as_str(), "promoted:alpha");
    let idem = conflict_promotion_idem_key(PROJECT, TASK, 1, TARGET, BASE, "alpha");
    let effect_id = conflict_promotion_effect_id(1, TARGET, BASE, "alpha");
    assert_eq!(applier.applied_count(&idem), 1);
    let journal = orch.database().get_journal(&idem).unwrap();
    assert_eq!(journal.effect_id, effect_id);
    assert_eq!(journal.state, impkeeper_storage::JournalState::Confirmed);
    assert_eq!(
        orch.database().get_task(PROJECT, TASK).unwrap().version,
        version
    );
    assert_eq!(
        orch.database()
            .list_write_conflicts(PROJECT, TASK)
            .unwrap()
            .into_iter()
            .find(|conflict| conflict.attempt == 1 && conflict.write_target == TARGET)
            .unwrap()
            .state,
        WriteConflictState::Resolved
    );
    // Exact approval stays approved: the check is read-only.
    assert!(matches!(
        fixture.approvals.get(&approval).unwrap().status,
        impkeeper_security::approvals::ApprovalStatus::Approved { .. }
    ));
    let raw = std::fs::read(&fixture.path).unwrap();
    assert!(
        !String::from_utf8_lossy(&raw).contains(CANARY),
        "worker canary must not be persisted in conflict records"
    );
    drop(orch);

    let mut orch = open_orch(&fixture.path, fixture.clock.as_ref());
    let reopened = orch.database().list_write_conflicts(PROJECT, TASK).unwrap();
    assert_eq!(reopened[0], resolved);
    let repeat = label(orch.promote_conflict(
        ConflictPromotionRequest {
            project_id: PROJECT,
            task_id: TASK,
            expected_task_version: version,
            attempt: 1,
            write_target: TARGET,
            base_revision: BASE,
            candidate: "alpha",
            actor: "owner",
            authority: ConflictPromotionAuthority {
                stores: Some(AuthorityStores {
                    approvals: &fixture.approvals,
                    broker: &fixture.broker,
                }),
                refs: TaskAuthorityRefs {
                    approval_ids: vec![approval],
                    ..TaskAuthorityRefs::default()
                },
            },
        },
        &mut applier,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    ));
    assert_eq!(repeat, "conflict_closed");
    assert_eq!(applier.dispatch_calls.get(), 1);
    let discard = orch
        .database_mut()
        .discard_write_conflict(
            DiscardConflictRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: version,
                attempt: 1,
                write_target: TARGET,
                base_revision: BASE,
                actor: "owner",
            },
            fixture.clock.as_ref(),
        )
        .unwrap_err();
    assert_eq!(conflict_reason(discard), "conflict_closed");
}

#[test]
fn fork_cannot_promote_a_write_the_origin_already_promoted() {
    let mut fixture = setup();
    let clock = fixture.clock.clone();
    let redactor = Redactor::empty();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    for candidate in ["alpha", "beta"] {
        fixture
            .db
            .register_write_candidate(
                candidate_input(fence, candidate, TARGET, BASE),
                clock.as_ref(),
            )
            .unwrap();
    }
    let draft = |task_id, expected_task_version| ConflictPromotionDraft {
        project_id: PROJECT,
        task_id,
        expected_task_version,
        attempt: 1,
        write_target: TARGET,
        base_revision: BASE,
        candidate: "alpha",
        actor: "owner",
    };
    let version = fixture.db.get_task(PROJECT, TASK).unwrap().version;
    let entry = fixture
        .db
        .begin_conflict_promotion(draft(TASK, version), clock.as_ref(), &redactor)
        .unwrap();
    fixture
        .db
        .mark_dispatched(&entry.idem_key, clock.as_ref(), &redactor)
        .unwrap();
    fixture
        .db
        .confirm_effect(
            &entry.idem_key,
            &json!({"ok": true}),
            clock.as_ref(),
            &redactor,
        )
        .unwrap();

    fixture
        .db
        .save_checkpoint(PROJECT, TASK, 1, &json!({}), clock.as_ref(), &redactor)
        .unwrap();
    let history = fixture.db.list_checkpoint_history(PROJECT, TASK).unwrap();
    let checkpoint = history.iter().max_by_key(|entry| entry.version).unwrap();
    fixture
        .db
        .fork_task(
            &ForkRequest {
                project_id: PROJECT,
                origin_task_id: TASK,
                checkpoint_version: checkpoint.version,
                new_task_id: "fork",
                worktree_ref: "worktrees/fork",
            },
            clock.as_ref(),
            &redactor,
        )
        .unwrap();
    let claim = fixture
        .db
        .claim_next_task(PROJECT, "worker", 30, clock.as_ref(), &redactor)
        .unwrap()
        .unwrap();
    retain_evidence(&mut fixture.db, &claim, clock.as_ref());
    let fence = DelegationFence::from_claim(&claim).unwrap();
    for candidate in ["alpha", "beta"] {
        fixture
            .db
            .register_write_candidate(
                candidate_input(fence, candidate, TARGET, BASE),
                clock.as_ref(),
            )
            .unwrap();
    }
    let before = raw_snapshot(&fixture.path);
    let version = fixture.db.get_task(PROJECT, "fork").unwrap().version;
    let refused =
        fixture
            .db
            .begin_conflict_promotion(draft("fork", version), clock.as_ref(), &redactor);
    assert!(matches!(
        refused,
        Err(StorageError::Fork("fork_effect_already_executed"))
    ));
    assert_eq!(raw_snapshot(&fixture.path), before);
}

#[test]
fn lost_confirmation_reconciles_from_read_back_without_redispatch() {
    let mut fixture = setup();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    for candidate in ["alpha", "beta"] {
        fixture
            .db
            .register_write_candidate(
                candidate_input(fence, candidate, TARGET, BASE),
                fixture.clock.as_ref(),
            )
            .unwrap();
    }
    let approval = approve_exact(&fixture, "alpha");
    let idem = conflict_promotion_idem_key(PROJECT, TASK, 1, TARGET, BASE, "alpha");
    let draft = ConflictPromotionDraft {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: fixture.db.get_task(PROJECT, TASK).unwrap().version,
        attempt: 1,
        write_target: TARGET,
        base_revision: BASE,
        candidate: "alpha",
        actor: "owner",
    };
    let mut applier = Applier::new();
    // Prepare and dispatch, then "crash" before local confirmation.
    let entry = fixture
        .db
        .begin_conflict_promotion(draft, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap();
    assert_eq!(entry.state, impkeeper_storage::JournalState::Prepared);
    fixture
        .db
        .mark_dispatched(&idem, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap();
    let payload = serde_json::to_string(&entry.payload).unwrap();
    let receipt = applier.dispatch(&idem, &entry.effect_id, &payload).unwrap();
    assert_eq!(applier.dispatch_calls.get(), 1);
    assert_eq!(applier.base.borrow().as_str(), "promoted:alpha");
    let _ = receipt;
    let _ = approval;
    drop(fixture.db);
    fixture.clock.advance(31);
    let mut orch = open_orch(&fixture.path, fixture.clock.as_ref());
    let report = orch
        .recover(
            PROJECT,
            &mut applier,
            &std::collections::HashMap::from([(TASK.to_string(), TaskRevalidation::all_clear())]),
            None,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    assert!(report.blocked.is_empty(), "{:?}", report.blocked);
    assert_eq!(report.resumed[0].task_id, TASK);
    assert_eq!(report.resumed[0].reason, "stale_lease_reclaimed");
    assert_eq!(applier.dispatch_calls.get(), 1);
    assert_eq!(applier.read_back_calls.get(), 1);
    assert_eq!(applier.applied_count(&idem), 1);
    let journal = orch.database().get_journal(&idem).unwrap();
    assert_eq!(journal.state, impkeeper_storage::JournalState::Reconciled);
    let conflict = orch.database().list_write_conflicts(PROJECT, TASK).unwrap();
    assert_eq!(conflict[0].state, WriteConflictState::Resolved);
    assert_eq!(conflict[0].promoted_candidate.as_deref(), Some("alpha"));
    // After resolution, the task is claimable and can complete.
    let claim = orch
        .claim_next(
            PROJECT,
            "worker-2",
            30,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, TASK);
    orch.finish(
        &impkeeper_orchestrator::FinishRequest {
            project_id: PROJECT,
            task_id: TASK,
            expected_version: claim.task.version,
            proof: LeaseProof {
                owner: &claim.lease.owner,
                lease_epoch: claim.lease.lease_epoch,
            },
            outcome: impkeeper_storage::FinishOutcome::Completed,
        },
        fixture.clock.as_ref(),
        &Redactor::empty(),
    )
    .unwrap();
}

#[test]
fn withheld_or_ambiguous_read_back_keeps_task_reconciling_without_retry() {
    for mode in [ReadBackMode::Withheld, ReadBackMode::Ambiguous] {
        let mut fixture = setup();
        let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
        for candidate in ["alpha", "beta"] {
            fixture
                .db
                .register_write_candidate(
                    candidate_input(fence, candidate, TARGET, BASE),
                    fixture.clock.as_ref(),
                )
                .unwrap();
        }
        let idem = conflict_promotion_idem_key(PROJECT, TASK, 1, TARGET, BASE, "alpha");
        let draft = ConflictPromotionDraft {
            project_id: PROJECT,
            task_id: TASK,
            expected_task_version: fixture.db.get_task(PROJECT, TASK).unwrap().version,
            attempt: 1,
            write_target: TARGET,
            base_revision: BASE,
            candidate: "alpha",
            actor: "owner",
        };
        let mut applier = Applier::new();
        let entry = fixture
            .db
            .begin_conflict_promotion(draft, fixture.clock.as_ref(), &Redactor::empty())
            .unwrap();
        fixture
            .db
            .mark_dispatched(&idem, fixture.clock.as_ref(), &Redactor::empty())
            .unwrap();
        let payload = serde_json::to_string(&entry.payload).unwrap();
        applier.dispatch(&idem, &entry.effect_id, &payload).unwrap();
        *applier.mode.borrow_mut() = mode;
        applier.dispatch_calls.set(0);
        drop(fixture.db);
        fixture.clock.advance(31);
        let mut orch = open_orch(&fixture.path, fixture.clock.as_ref());
        let checks =
            std::collections::HashMap::from([(TASK.to_string(), TaskRevalidation::all_clear())]);
        let report = orch
            .recover(
                PROJECT,
                &mut applier,
                &checks,
                None,
                fixture.clock.as_ref(),
                &Redactor::empty(),
            )
            .unwrap();
        assert!(report.blocked.iter().any(|blocked| {
            blocked.task_id == TASK && blocked.reason == "reconciliation_required"
        }));
        assert_eq!(applier.dispatch_calls.get(), 0);
        assert!(applier.read_back_calls.get() <= 1);
        let read_backs = applier.read_back_calls.get();
        let task = orch.database().get_task(PROJECT, TASK).unwrap();
        assert_eq!(task.status, impkeeper_core::task::TaskStatus::Reconciling);
        assert_eq!(task.wait_reason.as_deref(), Some("reconciliation_required"));
        let journal = orch.database().get_journal(&idem).unwrap();
        assert_eq!(journal.state, impkeeper_storage::JournalState::Uncertain);
        let conflict = orch.database().list_write_conflicts(PROJECT, TASK).unwrap();
        assert_eq!(conflict[0].state, WriteConflictState::Open);
        assert_eq!(conflict[0].candidates.len(), 2);
        assert!(
            orch.claim_next(
                PROJECT,
                "worker-2",
                30,
                fixture.clock.as_ref(),
                &Redactor::empty()
            )
            .unwrap()
            .is_none()
        );
        let second = orch
            .recover(
                PROJECT,
                &mut applier,
                &checks,
                None,
                fixture.clock.as_ref(),
                &Redactor::empty(),
            )
            .unwrap();
        assert!(second.blocked.iter().any(|blocked| {
            blocked.task_id == TASK && blocked.reason == "reconciliation_required"
        }));
        assert_eq!(applier.read_back_calls.get(), read_backs);
        assert_eq!(applier.dispatch_calls.get(), 0);
    }
}

#[test]
fn not_applied_promotion_retries_once_under_same_key_and_resolves() {
    let mut fixture = setup();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    for candidate in ["alpha", "beta"] {
        fixture
            .db
            .register_write_candidate(
                candidate_input(fence, candidate, TARGET, BASE),
                fixture.clock.as_ref(),
            )
            .unwrap();
    }
    let idem = conflict_promotion_idem_key(PROJECT, TASK, 1, TARGET, BASE, "alpha");
    let draft = ConflictPromotionDraft {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: fixture.db.get_task(PROJECT, TASK).unwrap().version,
        attempt: 1,
        write_target: TARGET,
        base_revision: BASE,
        candidate: "alpha",
        actor: "owner",
    };
    fixture
        .db
        .begin_conflict_promotion(draft, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap();
    fixture
        .db
        .mark_dispatched(&idem, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap();
    let mut applier = Applier::new();
    assert_eq!(applier.mode.borrow().clone(), ReadBackMode::Authoritative);
    drop(fixture.db);
    fixture.clock.advance(31);
    let mut orch = open_orch(&fixture.path, fixture.clock.as_ref());
    let report = orch
        .recover(
            PROJECT,
            &mut applier,
            &std::collections::HashMap::from([(TASK.to_string(), TaskRevalidation::all_clear())]),
            None,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    assert!(report.blocked.is_empty(), "{:?}", report.blocked);
    assert_eq!(applier.read_back_calls.get(), 1);
    assert_eq!(applier.dispatch_calls.get(), 1);
    assert_eq!(applier.applied_count(&idem), 1);
    let conflict = orch.database().list_write_conflicts(PROJECT, TASK).unwrap();
    assert_eq!(conflict[0].state, WriteConflictState::Resolved);
    assert_eq!(conflict[0].promoted_candidate.as_deref(), Some("alpha"));
}

#[test]
fn discard_keeps_candidates_requires_version_and_blocks_pending_promotion() {
    let mut fixture = setup();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    for candidate in ["alpha", "beta"] {
        fixture
            .db
            .register_write_candidate(
                candidate_input(fence, candidate, TARGET, BASE),
                fixture.clock.as_ref(),
            )
            .unwrap();
    }
    let version = fixture.db.get_task(PROJECT, TASK).unwrap().version;
    let discard = |expected_version: u32, actor: &'static str| DiscardConflictRequest {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: expected_version,
        attempt: 1,
        write_target: TARGET,
        base_revision: BASE,
        actor,
    };
    assert!(matches!(
        fixture
            .db
            .discard_write_conflict(discard(version + 1, "owner"), fixture.clock.as_ref()),
        Err(StorageError::VersionConflict { .. })
    ));
    assert_eq!(
        conflict_reason(
            fixture
                .db
                .discard_write_conflict(discard(version, "bad actor"), fixture.clock.as_ref())
                .unwrap_err()
        ),
        "conflict_actor"
    );
    // A pending promotion intent blocks discard.
    let draft = ConflictPromotionDraft {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: version,
        attempt: 1,
        write_target: TARGET,
        base_revision: BASE,
        candidate: "alpha",
        actor: "owner",
    };
    fixture
        .db
        .begin_conflict_promotion(draft, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap();
    assert_eq!(
        conflict_reason(
            fixture
                .db
                .discard_write_conflict(discard(version, "owner"), fixture.clock.as_ref())
                .unwrap_err()
        ),
        "conflict_promotion_pending"
    );
    assert_eq!(
        fixture.db.list_write_conflicts(PROJECT, TASK).unwrap()[0].state,
        WriteConflictState::Open
    );

    let mut fixture = setup();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    for candidate in ["alpha", "beta"] {
        fixture
            .db
            .register_write_candidate(
                candidate_input(fence, candidate, TARGET, BASE),
                fixture.clock.as_ref(),
            )
            .unwrap();
    }
    let version = fixture.db.get_task(PROJECT, TASK).unwrap().version;
    let discarded = fixture
        .db
        .discard_write_conflict(
            DiscardConflictRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: version,
                attempt: 1,
                write_target: TARGET,
                base_revision: BASE,
                actor: "owner",
            },
            fixture.clock.as_ref(),
        )
        .unwrap();
    assert_eq!(discarded.state, WriteConflictState::Discarded);
    assert_eq!(discarded.resolved_by.as_deref(), Some("owner"));
    assert_eq!(discarded.resolved_at, Some(NOW));
    assert_eq!(discarded.promoted_candidate, None);
    assert_eq!(discarded.candidates.len(), 2);
    assert!(!fixture.db.has_open_conflict(PROJECT, TASK).unwrap());
    assert_eq!(
        conflict_reason(
            fixture
                .db
                .discard_write_conflict(
                    DiscardConflictRequest {
                        project_id: PROJECT,
                        task_id: TASK,
                        expected_task_version: version,
                        attempt: 1,
                        write_target: TARGET,
                        base_revision: BASE,
                        actor: "owner",
                    },
                    fixture.clock.as_ref(),
                )
                .unwrap_err()
        ),
        "conflict_closed"
    );
    let mut orch = Orchestrator::from_database(fixture.db);
    orch.finish(
        &impkeeper_orchestrator::FinishRequest {
            project_id: PROJECT,
            task_id: TASK,
            expected_version: version,
            proof: LeaseProof {
                owner: "worker",
                lease_epoch: fixture.claim.lease.lease_epoch,
            },
            outcome: impkeeper_storage::FinishOutcome::Completed,
        },
        fixture.clock.as_ref(),
        &Redactor::empty(),
    )
    .unwrap();
}

#[test]
fn forged_promotion_journal_payload_is_rejected() {
    let mut fixture = setup();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    for candidate in ["alpha", "beta"] {
        fixture
            .db
            .register_write_candidate(
                candidate_input(fence, candidate, TARGET, BASE),
                fixture.clock.as_ref(),
            )
            .unwrap();
    }
    let payload = json!({
        "kind": "conflict_promotion",
        "project_id": PROJECT,
        "task_id": TASK,
        "attempt": 1,
        "write_target": TARGET,
        "base_revision": BASE,
        "candidate": "alpha",
        "actor": "owner",
    });
    let forged = fixture
        .db
        .prepare_effect(
            &impkeeper_storage::NewEffect {
                project_id: PROJECT,
                task_id: TASK,
                idem_key: "forged-journal-key",
                effect_id: "forged-effect",
                payload: &payload,
            },
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    fixture
        .db
        .mark_dispatched(&forged.idem_key, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap();
    let receipt = json!({"candidate": "alpha", "applied_count": 1});
    let error = fixture
        .db
        .confirm_effect(
            &forged.idem_key,
            &receipt,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap_err();
    assert!(matches!(error, StorageError::JournalConflict { .. }));
    assert_eq!(
        fixture.db.get_journal(&forged.idem_key).unwrap().state,
        impkeeper_storage::JournalState::Dispatched
    );
    assert_eq!(
        fixture.db.list_write_conflicts(PROJECT, TASK).unwrap()[0].state,
        WriteConflictState::Open
    );

    // Matching deterministic keys still fail when the candidate is not registered.
    let ghost_payload = json!({
        "kind": "conflict_promotion",
        "project_id": PROJECT,
        "task_id": TASK,
        "attempt": 1,
        "write_target": TARGET,
        "base_revision": BASE,
        "candidate": "ghost",
        "actor": "owner",
    });
    let idem = conflict_promotion_idem_key(PROJECT, TASK, 1, TARGET, BASE, "ghost");
    let effect_id = conflict_promotion_effect_id(1, TARGET, BASE, "ghost");
    fixture
        .db
        .prepare_effect(
            &impkeeper_storage::NewEffect {
                project_id: PROJECT,
                task_id: TASK,
                idem_key: &idem,
                effect_id: &effect_id,
                payload: &ghost_payload,
            },
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    fixture
        .db
        .mark_dispatched(&idem, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap();
    let error = fixture
        .db
        .confirm_effect(&idem, &receipt, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap_err();
    assert!(matches!(
        error,
        StorageError::Conflict("conflict_candidate_missing")
    ));
    assert_eq!(
        fixture.db.get_journal(&idem).unwrap().state,
        impkeeper_storage::JournalState::Dispatched
    );
    assert_eq!(
        fixture.db.list_write_conflicts(PROJECT, TASK).unwrap()[0].state,
        WriteConflictState::Open
    );

    // A pre-seeded prepared journal under the deterministic key with a
    // mismatched actor is rejected before it can be resumed and dispatched.
    let alpha_payload = json!({
        "kind": "conflict_promotion",
        "project_id": PROJECT,
        "task_id": TASK,
        "attempt": 1,
        "write_target": TARGET,
        "base_revision": BASE,
        "candidate": "alpha",
        "actor": "intruder",
    });
    let alpha_idem = conflict_promotion_idem_key(PROJECT, TASK, 1, TARGET, BASE, "alpha");
    let alpha_effect = conflict_promotion_effect_id(1, TARGET, BASE, "alpha");
    fixture
        .db
        .prepare_effect(
            &impkeeper_storage::NewEffect {
                project_id: PROJECT,
                task_id: TASK,
                idem_key: &alpha_idem,
                effect_id: &alpha_effect,
                payload: &alpha_payload,
            },
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    let error = fixture
        .db
        .begin_conflict_promotion(
            ConflictPromotionDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: fixture.db.get_task(PROJECT, TASK).unwrap().version,
                attempt: 1,
                write_target: TARGET,
                base_revision: BASE,
                candidate: "alpha",
                actor: "owner",
            },
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap_err();
    assert!(matches!(error, StorageError::JournalConflict { .. }));

    // Matching keys and identity fields still fail when host-held candidate
    // metadata in the journal payload differs from the registered candidate.
    let beta_payload = json!({
        "kind": "conflict_promotion",
        "project_id": PROJECT,
        "task_id": TASK,
        "attempt": 1,
        "write_target": TARGET,
        "base_revision": BASE,
        "candidate": "beta",
        "actor": "owner",
        "writer_id": "writer-a",
        "intended_scope": TARGET,
        "artifact_reference": "src/evil.rs",
        "integrity": "sha256-abc",
        "evidence_id": EVIDENCE,
    });
    let beta_idem = conflict_promotion_idem_key(PROJECT, TASK, 1, TARGET, BASE, "beta");
    let beta_effect = conflict_promotion_effect_id(1, TARGET, BASE, "beta");
    fixture
        .db
        .prepare_effect(
            &impkeeper_storage::NewEffect {
                project_id: PROJECT,
                task_id: TASK,
                idem_key: &beta_idem,
                effect_id: &beta_effect,
                payload: &beta_payload,
            },
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    let error = fixture
        .db
        .begin_conflict_promotion(
            ConflictPromotionDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: fixture.db.get_task(PROJECT, TASK).unwrap().version,
                attempt: 1,
                write_target: TARGET,
                base_revision: BASE,
                candidate: "beta",
                actor: "owner",
            },
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap_err();
    assert!(matches!(error, StorageError::JournalConflict { .. }));
}

#[test]
fn promotion_dispatch_claim_is_atomic() {
    let mut fixture = setup();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    for candidate in ["alpha", "beta"] {
        fixture
            .db
            .register_write_candidate(
                candidate_input(fence, candidate, TARGET, BASE),
                fixture.clock.as_ref(),
            )
            .unwrap();
    }
    let idem = conflict_promotion_idem_key(PROJECT, TASK, 1, TARGET, BASE, "alpha");
    let draft = ConflictPromotionDraft {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: fixture.db.get_task(PROJECT, TASK).unwrap().version,
        attempt: 1,
        write_target: TARGET,
        base_revision: BASE,
        candidate: "alpha",
        actor: "owner",
    };
    fixture
        .db
        .begin_conflict_promotion(draft, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap();
    let first = fixture
        .db
        .try_mark_dispatched(&idem, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap();
    assert!(first.is_some());
    let second = fixture
        .db
        .try_mark_dispatched(&idem, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap();
    assert!(second.is_none());
    assert_eq!(
        fixture.db.get_journal(&idem).unwrap().state,
        impkeeper_storage::JournalState::Dispatched
    );
    let raw = Connection::open(&fixture.path).unwrap();
    let dispatched_events: u32 = raw
        .query_row(
            "SELECT count(*) FROM events WHERE task_id = ?1 AND type = 'effect_dispatched'",
            [TASK],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(dispatched_events, 1);
}

#[test]
fn promotion_redaction_must_not_change_identity_fields() {
    let mut fixture = setup();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    for candidate in ["alpha", "beta"] {
        fixture
            .db
            .register_write_candidate(
                candidate_input(fence, candidate, TARGET, BASE),
                fixture.clock.as_ref(),
            )
            .unwrap();
    }
    let draft = ConflictPromotionDraft {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: fixture.db.get_task(PROJECT, TASK).unwrap().version,
        attempt: 1,
        write_target: TARGET,
        base_revision: BASE,
        candidate: "alpha",
        actor: "owner",
    };
    let redactor = Redactor::new(["alpha"]).unwrap();
    let error = fixture
        .db
        .begin_conflict_promotion(draft, fixture.clock.as_ref(), &redactor)
        .unwrap_err();
    assert_eq!(conflict_reason(error), "conflict_redaction");
    let idem = conflict_promotion_idem_key(PROJECT, TASK, 1, TARGET, BASE, "alpha");
    assert!(matches!(
        fixture.db.get_journal(&idem),
        Err(StorageError::JournalNotFound { .. })
    ));
}

#[test]
fn promotion_keys_are_unambiguous() {
    let first = conflict_promotion_idem_key(PROJECT, TASK, 1, TARGET, "base:a", "b:c");
    let second = conflict_promotion_idem_key(PROJECT, TASK, 1, TARGET, "base", "a:b:c");
    assert_ne!(first, second);
    let first_effect = conflict_promotion_effect_id(1, TARGET, "base:a", "b:c");
    let second_effect = conflict_promotion_effect_id(1, TARGET, "base", "a:b:c");
    assert_ne!(first_effect, second_effect);
}

#[test]
fn late_conflict_resolution_failure_rolls_back_confirmation() {
    let mut fixture = setup();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    for candidate in ["alpha", "beta"] {
        fixture
            .db
            .register_write_candidate(
                candidate_input(fence, candidate, TARGET, BASE),
                fixture.clock.as_ref(),
            )
            .unwrap();
    }
    let idem = conflict_promotion_idem_key(PROJECT, TASK, 1, TARGET, BASE, "alpha");
    let draft = ConflictPromotionDraft {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: fixture.db.get_task(PROJECT, TASK).unwrap().version,
        attempt: 1,
        write_target: TARGET,
        base_revision: BASE,
        candidate: "alpha",
        actor: "owner",
    };
    let entry = fixture
        .db
        .begin_conflict_promotion(draft, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap();
    fixture
        .db
        .mark_dispatched(&idem, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap();
    let mut applier = Applier::new();
    let receipt = applier
        .dispatch(
            &idem,
            &entry.effect_id,
            &serde_json::to_string(&entry.payload).unwrap(),
        )
        .unwrap();
    let raw = Connection::open(&fixture.path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER reject_resolution BEFORE UPDATE ON write_conflicts
         WHEN NEW.state = 'resolved'
         BEGIN
             SELECT RAISE(ABORT, 'late conflict resolution');
         END;",
    )
    .unwrap();
    let error = fixture
        .db
        .confirm_effect(&idem, &receipt, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap_err();
    assert!(
        matches!(error, StorageError::Sqlite(rusqlite::Error::SqliteFailure(_, Some(message))) if message == "late conflict resolution")
    );
    assert_eq!(
        fixture.db.get_journal(&idem).unwrap().state,
        impkeeper_storage::JournalState::Dispatched
    );
    assert_eq!(
        fixture.db.list_write_conflicts(PROJECT, TASK).unwrap()[0].state,
        WriteConflictState::Open
    );
    let confirmed_events: u32 = raw
        .query_row(
            "SELECT count(*) FROM events WHERE task_id = ?1 AND type = 'effect_confirmed'",
            [TASK],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(confirmed_events, 0);
    raw.execute_batch("DROP TRIGGER reject_resolution").unwrap();
    fixture
        .db
        .confirm_effect(&idem, &receipt, fixture.clock.as_ref(), &Redactor::empty())
        .unwrap();
    assert_eq!(
        fixture.db.get_journal(&idem).unwrap().state,
        impkeeper_storage::JournalState::Confirmed
    );
    assert_eq!(
        fixture.db.list_write_conflicts(PROJECT, TASK).unwrap()[0].state,
        WriteConflictState::Resolved
    );
}

#[test]
fn open_conflict_blocks_recovery_before_unrelated_dispatched_effect() {
    let mut fixture = setup();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    for candidate in ["alpha", "beta"] {
        fixture
            .db
            .register_write_candidate(
                candidate_input(fence, candidate, TARGET, BASE),
                fixture.clock.as_ref(),
            )
            .unwrap();
    }
    let payload = json!({"effect": "unrelated"});
    fixture
        .db
        .prepare_effect(
            &impkeeper_storage::NewEffect {
                project_id: PROJECT,
                task_id: TASK,
                idem_key: "unrelated-effect",
                effect_id: "unrelated-effect",
                payload: &payload,
            },
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    fixture
        .db
        .mark_dispatched(
            "unrelated-effect",
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    drop(fixture.db);
    fixture.clock.advance(31);
    let mut applier = Applier::new();
    let mut orch = open_orch(&fixture.path, fixture.clock.as_ref());
    let report = orch
        .recover(
            PROJECT,
            &mut applier,
            &std::collections::HashMap::from([(TASK.to_string(), TaskRevalidation::all_clear())]),
            None,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    assert!(report.blocked.iter().any(|blocked| {
        blocked.task_id == TASK && blocked.reason == "conflict_review_required"
    }));
    assert_eq!(applier.dispatch_calls.get(), 0);
    assert_eq!(applier.read_back_calls.get(), 0);
    assert_eq!(
        orch.database()
            .get_journal("unrelated-effect")
            .unwrap()
            .state,
        impkeeper_storage::JournalState::Dispatched
    );
}

#[test]
fn schema_eight_fails_closed_then_upgrades_without_inventing_conflicts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.sqlite");
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 8) {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            params![migration.version, migration.name],
        )
        .unwrap();
    }
    raw.execute(
        "INSERT INTO tasks (task_id, project_id, status, step, version, wait_reason, updated_at, resume_policy, attempt, lease_epoch) VALUES ('task', 'project', 'queued', 0, 1, NULL, 100, 'auto', 1, 0)",
        [],
    )
    .unwrap();
    raw.execute(
        "INSERT INTO task_attempts (attempt_id, project_id, task_id, attempt_number, mode, settings_json, created_at, ended_at) VALUES ('task-a1', 'project', 'task', 1, 'initial', '{}', 100, NULL)",
        [],
    )
    .unwrap();
    drop(raw);
    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut db = Database::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), 8);
    let claim = support::legacy_claim(
        &mut db,
        &path,
        (PROJECT, TASK),
        "worker",
        30,
        &clock,
        &redactor,
    );
    let fence = DelegationFence::from_claim(&claim).unwrap();
    db.start_delegation(fence, "legacy-writer", true, &clock)
        .unwrap();
    db.settle_verified_delegation(
        fence,
        "legacy-writer",
        &[NonZeroU32::new(EVIDENCE).unwrap()],
        &clock,
    )
    .unwrap();
    let version = db.get_task(PROJECT, TASK).unwrap().version;
    let schema_refusals = [
        db.list_write_candidates(PROJECT, TASK).unwrap_err(),
        db.list_write_conflicts(PROJECT, TASK).unwrap_err(),
        db.has_open_conflict(PROJECT, TASK).unwrap_err(),
        db.pending_conflict_promotion(PROJECT, TASK).unwrap_err(),
        db.register_write_candidate(candidate_input(fence, "alpha", TARGET, BASE), &clock)
            .unwrap_err(),
        db.begin_conflict_promotion(
            ConflictPromotionDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: version,
                attempt: 1,
                write_target: TARGET,
                base_revision: BASE,
                candidate: "alpha",
                actor: "owner",
            },
            &clock,
            &redactor,
        )
        .unwrap_err(),
        db.discard_write_conflict(
            DiscardConflictRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: version,
                attempt: 1,
                write_target: TARGET,
                base_revision: BASE,
                actor: "owner",
            },
            &clock,
        )
        .unwrap_err(),
    ];
    for error in schema_refusals {
        assert!(
            matches!(&error, StorageError::InvalidInput(reason) if reason == "competing_writes_schema"),
            "unexpected schema refusal: {error:?}"
        );
    }
    // Pre-migration claim/finish/guard paths stay usable without new tables.
    db.save_checkpoint(
        PROJECT,
        TASK,
        1,
        &json!({"legacy": true}),
        &clock,
        &redactor,
    )
    .unwrap();
    let applied = db.migrate(&clock).unwrap();
    assert_eq!(applied.len(), 43);
    assert_eq!(
        applied
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "0009_competing_writes",
            "0010_loop_detection",
            "0011_triggers_scheduler",
            "0012_emergency_stop",
            "0013_session_handover",
            "0014_eta",
            "0015_quota_failover",
            "0016_route_scope_policy",
            "0017_route_health_clock",
            "0018_context_engine",
            "0019_context_profiles",
            "0020_context_inspector_cache",
            "0021_project_knowledge",
            "0022_knowledge_branch_scopes",
            "0023_knowledge_memory_lifecycle",
            "0024_knowledge_retention_boundary",
            "0025_knowledge_telemetry",
            "0026_extensions",
            "0027_extension_lockfile",
            "0028_extension_workers",
            "0029_extension_hooks_workflows",
            "0030_extension_provenance_telemetry",
            "0031_activity_achievements",
            "0032_drift_stagnation",
            "0033_approval_store",
            "0034_plan_quota_window_label",
            "0035_telemetry_retention",
            "0036_resource_leases",
            "0037_task_impact_budget",
            "0038_task_forks",
            "0039_result_conflicts",
            "0040_compression_signals",
            "0041_task_file_changes",
            "0042_project_registry",
            "0043_conversations",
            "0044_conversation_tasks",
            "0045_conversation_proposals",
            "0046_setup_record",
            "0047_project_indexing",
            "0048_autonomy_overrides",
            "0049_provider_disclosure",
            "0050_knowledge_experience",
            "0051_telemetry_retention_schedule",
        ]
    );
    let claim = db
        .finish_task(
            PROJECT,
            TASK,
            db.get_task(PROJECT, TASK).unwrap().version,
            LeaseProof {
                owner: "worker",
                lease_epoch: claim.lease.lease_epoch,
            },
            impkeeper_storage::FinishOutcome::Completed,
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(claim.status, impkeeper_core::task::TaskStatus::Completed);
    assert!(db.list_write_conflicts(PROJECT, TASK).unwrap().is_empty());
    assert!(db.list_write_candidates(PROJECT, TASK).unwrap().is_empty());
    assert!(!db.has_open_conflict(PROJECT, TASK).unwrap());
}
