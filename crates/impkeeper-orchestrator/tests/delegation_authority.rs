use std::cell::Cell;
mod support;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Instant;

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_orchestrator::delegation::{
    Assignment, AssignmentId, Budget, Claim, DELEGATION_OPERATION, DELEGATION_TOOL,
    DelegationAuthority, DelegationPool, DurableAssignment, DurableError, Receipt, Resolution,
    Scope, Usage, Worker, delegation_approval_scope,
};
use impkeeper_orchestrator::{AuthorityStores, SteerUpdate, TaskAuthorityRefs};
use impkeeper_security::approvals::{ApprovalScope, ApprovalStatus, ApprovalStore};
use impkeeper_security::audit::AuditLog;
use impkeeper_security::broker::{Broker, CredentialState, Grant, TargetRule};
use impkeeper_security::policy::RiskTier;
use impkeeper_security::vault::{KdfParams, UnlockMode, Vault};
use impkeeper_storage::{ClaimedTask, Database, DelegationFence, DelegationState};

const PROJECT: &str = "project";
const TASK: &str = "task";
const CREDENTIAL: &str = "cred-active";
const NOW: i64 = 1_767_225_600;

struct SharedClock(Arc<FixedClock>);

impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    db: Database,
    claim: ClaimedTask,
    clock: Arc<FixedClock>,
    approvals: Arc<ApprovalStore>,
    broker: Broker,
}

fn setup() -> Fixture {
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
            PROJECT,
            CREDENTIAL,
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
    let redactor = Redactor::empty();
    let mut db = Database::open_migrated(
        dir.path().join("db.sqlite"),
        clock.as_ref(),
        &mut DeterministicRandom::new(4),
    )
    .unwrap();
    support::activate_database(&mut db);
    db.create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .unwrap();
    let claim = db
        .claim_next_task(PROJECT, "worker", 10, clock.as_ref(), &redactor)
        .unwrap()
        .unwrap();
    Fixture {
        _dir: dir,
        db,
        claim,
        clock,
        approvals,
        broker,
    }
}

fn budget() -> Budget {
    Budget {
        tokens: 10,
        micros_eur: 0,
        seconds: 5,
    }
}

fn assignment() -> Assignment {
    Assignment {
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

fn grant(id: &str, approval_id: Option<&str>) -> Grant {
    Grant {
        id: id.to_string(),
        credential_ref: CREDENTIAL.to_string(),
        project_id: PROJECT.to_string(),
        agent: "fixture-agent".to_string(),
        tool: DELEGATION_TOOL.to_string(),
        operation: DELEGATION_OPERATION.to_string(),
        target: TargetRule {
            allowed_hosts: vec!["api.fixture.test".to_string()],
            allowed_ports: vec![443],
            allowed_path_prefix: Some("/v1".to_string()),
            allowed_resolved_ips: vec!["203.0.113.10".to_string()],
        },
        task_id: Some(TASK.to_string()),
        workflow: None,
        expires_at: None,
        one_time: false,
        approval_id: approval_id.map(str::to_string),
        created_at: NOW,
        revoked: false,
        consumed: false,
    }
}

fn submit(
    approvals: &ApprovalStore,
    scope: &ApprovalScope,
    expires_at: Option<i64>,
    one_time: bool,
    approve: bool,
) -> String {
    let id = approvals
        .submit(scope.clone(), expires_at, one_time)
        .unwrap();
    if approve {
        approvals.approve(&id, scope, "owner", None).unwrap();
    }
    id
}

fn canonical_scope(
    fence: &DelegationFence<'_>,
    slot: &str,
    assignment: &Assignment,
) -> ApprovalScope {
    delegation_approval_scope(fence, slot, assignment, Some(CREDENTIAL))
}

fn authority<'a>(
    approvals: &'a ApprovalStore,
    broker: &'a Broker,
    refs: TaskAuthorityRefs,
) -> DelegationAuthority<'a> {
    DelegationAuthority {
        stores: Some(AuthorityStores { approvals, broker }),
        refs,
    }
}

struct DispatchResult {
    outcome: Result<Resolution, DurableError>,
    dispatched: usize,
}

fn snapshot(
    db: &Database,
) -> (
    impkeeper_storage::Task,
    usize,
    Option<impkeeper_storage::CheckpointVersion>,
    Option<impkeeper_storage::TaskLease>,
) {
    let task = db.get_task(PROJECT, TASK).unwrap();
    let events = match db.replay(PROJECT, TASK, None).unwrap() {
        impkeeper_storage::ReplayOutcome::Events(page) => page.events.len(),
        impkeeper_storage::ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    let checkpoint = db.latest_checkpoint_version(PROJECT, TASK).unwrap();
    let lease = db.get_lease(PROJECT, TASK).unwrap();
    (task, events, checkpoint, lease)
}

#[allow(clippy::too_many_arguments)]
fn dispatch_on(
    scope: &Scope<'_, '_>,
    db: &mut Database,
    clock: &FixedClock,
    claim: &ClaimedTask,
    slot: &str,
    assignment: &Assignment,
    authority: &DelegationAuthority<'_>,
) -> DispatchResult {
    let before = snapshot(db);
    let dispatched = Cell::new(0);
    let outcome = scope.run_durable(
        db,
        DurableAssignment {
            fence: DelegationFence::from_claim(claim).unwrap(),
            slot,
            assignment,
            authority,
        },
        clock,
        |id, _, worker, _| {
            dispatched.set(dispatched.get() + 1);
            success(id, worker)
        },
        |_, _, receipt| {
            (receipt.reference == "fixture-receipt").then(|| NonZeroU32::new(1).unwrap())
        },
    );
    if matches!(outcome, Err(DurableError::Authority(_))) {
        assert_eq!(
            snapshot(db),
            before,
            "denied dispatch must not change task, events, checkpoint or lease"
        );
    }
    DispatchResult {
        outcome,
        dispatched: dispatched.get(),
    }
}

fn dispatch(
    db: &mut Database,
    clock: &FixedClock,
    claim: &ClaimedTask,
    slot: &str,
    assignment: &Assignment,
    authority: &DelegationAuthority<'_>,
) -> DispatchResult {
    let pool = DelegationPool::new(&Instant::now);
    let scope = pool
        .root(Budget {
            tokens: 100,
            micros_eur: 100,
            seconds: 30,
        })
        .unwrap();
    dispatch_on(&scope, db, clock, claim, slot, assignment, authority)
}

fn assert_denied(db: &Database, slot: &str, result: &DispatchResult, label: &str) {
    assert_eq!(result.dispatched, 0, "{label}: worker must not run");
    assert!(
        db.get_delegation(PROJECT, TASK, slot).unwrap().is_none(),
        "{label}: no slot may be reserved"
    );
    assert!(
        matches!(&result.outcome, Err(DurableError::Authority(actual)) if *actual == label),
        "{label}: unexpected outcome {:?}",
        result.outcome.as_ref().err().map(|error| match error {
            DurableError::Authority(label) => *label,
            DurableError::Admission(_) => "admission",
            DurableError::Storage(_) => "storage",
        })
    );
}

#[test]
fn canonical_scope_binds_project_task_slot_assignment_and_credential() {
    let fixture = setup();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    let assignment = assignment();
    let scope = canonical_scope(&fence, "slot-a", &assignment);
    assert_eq!(scope.project_id, PROJECT);
    assert_eq!(scope.task_id, TASK);
    assert_eq!(scope.tool, DELEGATION_TOOL);
    assert_eq!(scope.operation, DELEGATION_OPERATION);
    assert_eq!(scope.target, "slot-a");
    assert_eq!(scope.credential_scope, vec![CREDENTIAL.to_string()]);
    assert_eq!(scope.risk, RiskTier::R2Modify);
    assert_eq!(scope.parameters["specialist"], "reviewer");
    assert_eq!(scope.parameters["budget"]["tokens"], 10);
    assert_ne!(canonical_scope(&fence, "slot-b", &assignment), scope);
    let mut changed = assignment.clone();
    changed.objective = "other-objective".into();
    assert_ne!(canonical_scope(&fence, "slot-a", &changed), scope);
    assert_ne!(
        delegation_approval_scope(&fence, "slot-a", &assignment, None),
        scope
    );
}

#[test]
fn clear_live_authority_dispatches_and_leaves_read_only_state_untouched() {
    let mut fixture = setup();
    let assignment = assignment();
    let scope = canonical_scope(
        &DelegationFence::from_claim(&fixture.claim).unwrap(),
        "clear-slot",
        &assignment,
    );
    let approval_id = submit(&fixture.approvals, &scope, None, true, true);
    let mut clear_grant = grant("grant-clear", None);
    clear_grant.one_time = true;
    fixture.broker.store_grant(clear_grant).unwrap();
    let authority = authority(
        fixture.approvals.as_ref(),
        &fixture.broker,
        TaskAuthorityRefs {
            approval_ids: vec![approval_id.clone()],
            grant_ids: vec!["grant-clear".into()],
            credential_id: Some(CREDENTIAL.into()),
        },
    );
    let result = dispatch(
        &mut fixture.db,
        fixture.clock.as_ref(),
        &fixture.claim,
        "clear-slot",
        &assignment,
        &authority,
    );
    assert_eq!(result.dispatched, 1);
    assert!(matches!(result.outcome, Ok(Resolution::Verified(_))));
    let row = fixture
        .db
        .get_delegation(PROJECT, TASK, "clear-slot")
        .unwrap()
        .unwrap();
    assert_eq!(row.state, DelegationState::Verified);
    // Read-only revalidation: one-time approval and grant stay unconsumed and
    // the credential probe never locks or mutates the vault.
    assert!(matches!(
        fixture.approvals.get(&approval_id).unwrap().status,
        ApprovalStatus::Approved { .. }
    ));
    let stored_grant = fixture
        .broker
        .list_grants()
        .expect("list grants")
        .into_iter()
        .find(|grant| grant.id == "grant-clear")
        .unwrap();
    assert!(stored_grant.one_time);
    assert!(!stored_grant.consumed);
    assert_eq!(
        fixture.broker.credential_state(PROJECT, CREDENTIAL),
        CredentialState::Available
    );
}

#[test]
fn denied_authority_blocks_before_budget_slot_or_worker() {
    let mut fixture = setup();
    let assignment = assignment();
    // Allowance fits exactly one child; a denial must not consume it.
    let pool = DelegationPool::new(&Instant::now);
    let scope = pool
        .root(Budget {
            tokens: 10,
            micros_eur: 0,
            seconds: 30,
        })
        .unwrap();
    fixture
        .broker
        .store_grant(grant("grant-revoked", None))
        .unwrap();
    fixture.broker.revoke_grant("grant-revoked").unwrap();
    let denied = authority(
        fixture.approvals.as_ref(),
        &fixture.broker,
        TaskAuthorityRefs {
            approval_ids: vec![],
            grant_ids: vec!["grant-revoked".into()],
            credential_id: None,
        },
    );
    let result = dispatch_on(
        &scope,
        &mut fixture.db,
        fixture.clock.as_ref(),
        &fixture.claim,
        "denied-slot",
        &assignment,
        &denied,
    );
    assert_denied(&fixture.db, "denied-slot", &result, "grant_revoked");

    let clear_scope = canonical_scope(
        &DelegationFence::from_claim(&fixture.claim).unwrap(),
        "clear-slot",
        &assignment,
    );
    let approval_id = submit(&fixture.approvals, &clear_scope, None, false, true);
    let clear = authority(
        fixture.approvals.as_ref(),
        &fixture.broker,
        TaskAuthorityRefs {
            approval_ids: vec![approval_id],
            grant_ids: vec![],
            credential_id: Some(CREDENTIAL.into()),
        },
    );
    let result = dispatch_on(
        &scope,
        &mut fixture.db,
        fixture.clock.as_ref(),
        &fixture.claim,
        "clear-slot",
        &assignment,
        &clear,
    );
    assert_eq!(result.dispatched, 1);
    assert!(matches!(result.outcome, Ok(Resolution::Verified(_))));
}

#[test]
fn refs_without_stores_fail_closed_and_explicit_empty_refs_are_clear() {
    let mut fixture = setup();
    let assignment = assignment();
    let denied = DelegationAuthority {
        stores: None,
        refs: TaskAuthorityRefs {
            approval_ids: vec!["approval-missing".into()],
            grant_ids: vec![],
            credential_id: None,
        },
    };
    let result = dispatch(
        &mut fixture.db,
        fixture.clock.as_ref(),
        &fixture.claim,
        "no-store",
        &assignment,
        &denied,
    );
    assert_denied(&fixture.db, "no-store", &result, "authority_missing");

    let clear = DelegationAuthority {
        stores: None,
        refs: TaskAuthorityRefs::default(),
    };
    let result = dispatch(
        &mut fixture.db,
        fixture.clock.as_ref(),
        &fixture.claim,
        "empty-refs",
        &assignment,
        &clear,
    );
    assert_eq!(result.dispatched, 1);
    assert!(matches!(result.outcome, Ok(Resolution::Verified(_))));
}

#[test]
fn grant_failures_keep_fixed_order_before_locked_credential() {
    let mut fixture = setup();
    let assignment = assignment();
    let mut wrong_project = grant("grant-wrong-project", None);
    wrong_project.project_id = "other-project".into();
    fixture.broker.store_grant(wrong_project).unwrap();
    let mut wrong_task = grant("grant-wrong-task", None);
    wrong_task.task_id = Some("other-task".into());
    fixture.broker.store_grant(wrong_task).unwrap();
    fixture
        .broker
        .store_grant(grant("grant-revoked", None))
        .unwrap();
    fixture.broker.revoke_grant("grant-revoked").unwrap();
    let mut consumed = grant("grant-consumed", None);
    consumed.consumed = true;
    fixture.broker.store_grant(consumed).unwrap();
    let mut expired = grant("grant-expired", None);
    expired.expires_at = Some(NOW + 5);
    fixture.broker.store_grant(expired).unwrap();

    let cases = [
        ("missing", "missing-grant", "grant_missing"),
        ("wrong-project", "grant-wrong-project", "grant_denied"),
        ("wrong-task", "grant-wrong-task", "grant_denied"),
        ("revoked", "grant-revoked", "grant_revoked"),
        ("consumed", "grant-consumed", "grant_consumed"),
        ("expired", "grant-expired", "grant_expired"),
    ];
    fixture.broker.lock_vault();
    fixture.clock.advance(5);
    for (slot, grant_id, label) in cases {
        let authority = authority(
            fixture.approvals.as_ref(),
            &fixture.broker,
            TaskAuthorityRefs {
                approval_ids: vec![],
                grant_ids: vec![grant_id.into()],
                credential_id: Some(CREDENTIAL.into()),
            },
        );
        let result = dispatch(
            &mut fixture.db,
            fixture.clock.as_ref(),
            &fixture.claim,
            slot,
            &assignment,
            &authority,
        );
        assert_denied(&fixture.db, slot, &result, label);
    }
}

#[test]
fn approval_failures_and_grant_referenced_approval_status_are_checked() {
    let mut fixture = setup();
    let assignment = assignment();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    let pending_scope = canonical_scope(&fence, "pending-slot", &assignment);
    let pending_id = submit(&fixture.approvals, &pending_scope, None, false, false);
    let denied_scope = canonical_scope(&fence, "denied-slot", &assignment);
    let denied_id = submit(&fixture.approvals, &denied_scope, None, false, false);
    fixture.approvals.deny(&denied_id).unwrap();
    let expired_scope = canonical_scope(&fence, "expired-slot", &assignment);
    let expired_id = submit(
        &fixture.approvals,
        &expired_scope,
        Some(NOW + 5),
        false,
        true,
    );
    let invalidated_scope = canonical_scope(&fence, "invalidated-slot", &assignment);
    let invalidated_id = submit(&fixture.approvals, &invalidated_scope, None, false, true);
    fixture.approvals.withdraw(&invalidated_id).unwrap();
    let consumed_scope = canonical_scope(&fence, "consumed-slot", &assignment);
    let consumed_id = submit(&fixture.approvals, &consumed_scope, None, true, true);
    fixture
        .approvals
        .revalidate(&consumed_id, &consumed_scope)
        .unwrap();

    let pending_grant_scope = canonical_scope(&fence, "grant-approval-slot", &assignment);
    let pending_grant_approval_id =
        submit(&fixture.approvals, &pending_grant_scope, None, false, false);
    fixture
        .broker
        .store_grant(grant("grant-approval", Some(&pending_grant_approval_id)))
        .unwrap();

    let cases = [
        (
            "missing",
            vec!["approval-missing".to_string()],
            "approval_missing",
        ),
        ("pending", vec![pending_id], "approval_pending"),
        ("denied", vec![denied_id], "approval_denied"),
        ("consumed", vec![consumed_id], "approval_consumed"),
        ("invalidated", vec![invalidated_id], "approval_invalidated"),
    ];
    for (slot, approval_ids, label) in cases {
        let authority = authority(
            fixture.approvals.as_ref(),
            &fixture.broker,
            TaskAuthorityRefs {
                approval_ids,
                grant_ids: vec![],
                credential_id: None,
            },
        );
        let result = dispatch(
            &mut fixture.db,
            fixture.clock.as_ref(),
            &fixture.claim,
            slot,
            &assignment,
            &authority,
        );
        assert_denied(&fixture.db, slot, &result, label);
    }
    let grant_authority = authority(
        fixture.approvals.as_ref(),
        &fixture.broker,
        TaskAuthorityRefs {
            approval_ids: vec![],
            grant_ids: vec!["grant-approval".into()],
            credential_id: None,
        },
    );
    let result = dispatch(
        &mut fixture.db,
        fixture.clock.as_ref(),
        &fixture.claim,
        "grant-approval-slot",
        &assignment,
        &grant_authority,
    );
    assert_denied(
        &fixture.db,
        "grant-approval-slot",
        &result,
        "approval_pending",
    );

    fixture.clock.advance(5);
    let authority_expired = authority(
        fixture.approvals.as_ref(),
        &fixture.broker,
        TaskAuthorityRefs {
            approval_ids: vec![expired_id],
            grant_ids: vec![],
            credential_id: None,
        },
    );
    let result = dispatch(
        &mut fixture.db,
        fixture.clock.as_ref(),
        &fixture.claim,
        "expired-slot",
        &assignment,
        &authority_expired,
    );
    assert_denied(&fixture.db, "expired-slot", &result, "approval_expired");
}

#[test]
fn listed_approvals_must_match_the_exact_delegation_scope() {
    let mut fixture = setup();
    let assignment = assignment();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    let wrong_slot_scope =
        delegation_approval_scope(&fence, "other-slot", &assignment, Some(CREDENTIAL));
    let wrong_slot_id = submit(&fixture.approvals, &wrong_slot_scope, None, false, true);
    let wrong_objective_scope = {
        let mut changed = assignment.clone();
        changed.objective = "other-objective".into();
        canonical_scope(&fence, "objective-slot", &changed)
    };
    let wrong_objective_id = submit(
        &fixture.approvals,
        &wrong_objective_scope,
        None,
        false,
        true,
    );
    let wrong_credential_scope =
        delegation_approval_scope(&fence, "credential-slot", &assignment, None);
    let wrong_credential_id = submit(
        &fixture.approvals,
        &wrong_credential_scope,
        None,
        false,
        true,
    );
    let wrong_risk_scope =
        delegation_approval_scope(&fence, "risk-slot", &assignment, Some(CREDENTIAL));
    let wrong_risk_scope = ApprovalScope {
        risk: RiskTier::R0Observe,
        ..wrong_risk_scope
    };
    let wrong_risk_id = submit(&fixture.approvals, &wrong_risk_scope, None, false, true);

    let cases = [
        ("slot-mismatch", wrong_slot_id, None),
        ("objective-slot", wrong_objective_id, None),
        ("credential-slot", wrong_credential_id, Some(CREDENTIAL)),
        ("risk-slot", wrong_risk_id, Some(CREDENTIAL)),
    ];
    for (slot, approval_id, credential) in cases {
        let authority = authority(
            fixture.approvals.as_ref(),
            &fixture.broker,
            TaskAuthorityRefs {
                approval_ids: vec![approval_id],
                grant_ids: vec![],
                credential_id: credential.map(str::to_string),
            },
        );
        let result = dispatch(
            &mut fixture.db,
            fixture.clock.as_ref(),
            &fixture.claim,
            slot,
            &assignment,
            &authority,
        );
        assert_denied(&fixture.db, slot, &result, "approval_denied");
    }
}

#[test]
fn steering_invalidation_and_credential_state_block_dispatch() {
    let mut fixture = setup();
    let assignment = assignment();
    let fence = DelegationFence::from_claim(&fixture.claim).unwrap();
    let scope = canonical_scope(&fence, "steered-slot", &assignment);
    let approval_id = submit(&fixture.approvals, &scope, None, false, true);
    let steering = SteerUpdate {
        from_step: 0,
        invalidated_steps: vec![],
        invalidated_approvals: vec![approval_id.clone()],
        note: None,
    };
    fixture
        .db
        .steer_task(
            PROJECT,
            TASK,
            fixture.claim.task.version,
            &steering,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    let steered = authority(
        fixture.approvals.as_ref(),
        &fixture.broker,
        TaskAuthorityRefs {
            approval_ids: vec![approval_id.clone()],
            grant_ids: vec![],
            credential_id: None,
        },
    );
    let result = dispatch(
        &mut fixture.db,
        fixture.clock.as_ref(),
        &fixture.claim,
        "steered-slot",
        &assignment,
        &steered,
    );
    assert_denied(&fixture.db, "steered-slot", &result, "approval_invalidated");
    // The approval store still reports approved: the steering record is
    // authoritative even when no cross-store withdrawal happened.
    assert!(matches!(
        fixture.approvals.get(&approval_id).unwrap().status,
        ApprovalStatus::Approved { .. }
    ));
}

#[test]
fn credential_must_be_present_and_unlocked() {
    let mut fixture = setup();
    let assignment = assignment();
    let unavailable = authority(
        fixture.approvals.as_ref(),
        &fixture.broker,
        TaskAuthorityRefs {
            approval_ids: vec![],
            grant_ids: vec![],
            credential_id: Some("missing-cred".into()),
        },
    );
    let result = dispatch(
        &mut fixture.db,
        fixture.clock.as_ref(),
        &fixture.claim,
        "missing-cred",
        &assignment,
        &unavailable,
    );
    assert_denied(
        &fixture.db,
        "missing-cred",
        &result,
        "credential_unavailable",
    );

    fixture.broker.lock_vault();
    let locked = authority(
        fixture.approvals.as_ref(),
        &fixture.broker,
        TaskAuthorityRefs {
            approval_ids: vec![],
            grant_ids: vec![],
            credential_id: Some(CREDENTIAL.into()),
        },
    );
    let result = dispatch(
        &mut fixture.db,
        fixture.clock.as_ref(),
        &fixture.claim,
        "locked-cred",
        &assignment,
        &locked,
    );
    assert_denied(&fixture.db, "locked-cred", &result, "credential_locked");
    assert!(fixture.broker.vault_locked());

    fixture.broker.unlock_vault(b"fixture-passphrase").unwrap();
    let result = dispatch(
        &mut fixture.db,
        fixture.clock.as_ref(),
        &fixture.claim,
        "unlocked-cred",
        &assignment,
        &locked,
    );
    assert_eq!(result.dispatched, 1);
    assert!(matches!(result.outcome, Ok(Resolution::Verified(_))));
}

#[test]
fn grant_referenced_approval_need_not_match_delegation_scope() {
    let mut fixture = setup();
    let assignment = assignment();
    let tool_scope = ApprovalScope {
        project_id: PROJECT.into(),
        task_id: TASK.into(),
        tool: "other_tool".into(),
        operation: "other_operation".into(),
        target: "other-target".into(),
        parameters: serde_json::json!({}),
        credential_scope: vec![],
        risk: RiskTier::R2Modify,
    };
    let approval_id = submit(&fixture.approvals, &tool_scope, None, false, true);
    fixture
        .broker
        .store_grant(grant("grant-with-tool-approval", Some(&approval_id)))
        .unwrap();
    let authority = authority(
        fixture.approvals.as_ref(),
        &fixture.broker,
        TaskAuthorityRefs {
            approval_ids: vec![],
            grant_ids: vec!["grant-with-tool-approval".into()],
            credential_id: Some(CREDENTIAL.into()),
        },
    );
    let result = dispatch(
        &mut fixture.db,
        fixture.clock.as_ref(),
        &fixture.claim,
        "tool-approval",
        &assignment,
        &authority,
    );
    assert_eq!(result.dispatched, 1);
    assert!(matches!(result.outcome, Ok(Resolution::Verified(_))));
    assert_eq!(
        fixture.broker.credential_state(PROJECT, CREDENTIAL),
        CredentialState::Available
    );
}
struct FailEvent;
impl PayloadRedactor for FailEvent {
    fn redact(&self, _: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        Err(RedactionError::Failed)
    }
}

fn denied_host(
    fx: &mut Fixture,
    scope: &Scope<'_, '_>,
    required: bool,
    redactor: &dyn PayloadRedactor,
) -> DurableError {
    let mut child = assignment();
    child.required = required;
    scope
        .dispatch_durable(
            &mut fx.db,
            DurableAssignment {
                fence: DelegationFence::from_claim(&fx.claim).unwrap(),
                slot: "host-denied",
                assignment: &child,
                authority: &DelegationAuthority {
                    stores: None,
                    refs: TaskAuthorityRefs {
                        approval_ids: vec!["missing".into()],
                        ..Default::default()
                    },
                },
            },
            fx.clock.as_ref(),
            redactor,
            |_, _, _, _| panic!("denied worker"),
            |_, _, _| panic!("denied verifier"),
        )
        .unwrap_err()
}

#[test]
fn host_denial_blocks_once_and_survives_reopen() {
    for required in [true, false] {
        let mut fx = setup();
        let pool = DelegationPool::new(&Instant::now);
        let scope = pool
            .root(Budget {
                seconds: 30,
                ..budget()
            })
            .unwrap();
        let before = snapshot(&fx.db);
        let redactor = Redactor::empty();
        assert!(matches!(
            denied_host(&mut fx, &scope, required, &redactor),
            DurableError::Authority("authority_missing")
        ));
        fx.db = Database::open_migrated(
            fx._dir.path().join("db.sqlite"),
            fx.clock.as_ref(),
            &mut DeterministicRandom::new(4),
        )
        .unwrap();
        let after = snapshot(&fx.db);
        assert_eq!(after.0.status.as_str(), "blocked");
        assert_eq!(after.0.wait_reason.as_deref(), Some("authority_missing"));
        assert_eq!(after.0.version, before.0.version + 1);
        assert!(after.0.next_eligible_at.is_none());
        assert_eq!(after.1, before.1 + 1);
        assert_eq!(after.2, before.2);
        assert!(after.3.is_none());
        let impkeeper_storage::ReplayOutcome::Events(page) =
            fx.db.replay(PROJECT, TASK, None).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            page.events.last().unwrap().payload,
            serde_json::json!({"from":before.0.status.as_str(),"to":"blocked","reason":"authority_missing"})
        );
        assert!(
            fx.db
                .get_delegation(PROJECT, TASK, "host-denied")
                .unwrap()
                .is_none()
        );
        assert!(
            fx.db
                .claim_next_task(PROJECT, "other", 10, fx.clock.as_ref(), &redactor)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            denied_host(&mut fx, &scope, required, &redactor),
            DurableError::Storage(impkeeper_storage::StorageError::VersionConflict { .. })
        ));
        assert_eq!(snapshot(&fx.db), after);
    }
}

#[test]
fn host_denial_rolls_back_event_failure_and_rejects_expired_lease() {
    let mut fx = setup();
    let pool = DelegationPool::new(&Instant::now);
    let scope = pool
        .root(Budget {
            seconds: 30,
            ..budget()
        })
        .unwrap();
    let before = snapshot(&fx.db);
    assert!(matches!(
        denied_host(&mut fx, &scope, true, &FailEvent),
        DurableError::Storage(impkeeper_storage::StorageError::Redaction(
            RedactionError::Failed
        ))
    ));
    assert_eq!(snapshot(&fx.db), before);
    fx.clock.advance(10);
    assert!(matches!(
        denied_host(&mut fx, &scope, true, &Redactor::empty()),
        DurableError::Storage(impkeeper_storage::StorageError::LeaseExpired { .. })
    ));
    assert_eq!(snapshot(&fx.db), before);
}

#[test]
fn host_reuses_full_allowance_after_denial_on_another_parent() {
    let mut fx = setup();
    let pool = DelegationPool::new(&Instant::now);
    let scope = pool
        .root(Budget {
            seconds: 30,
            ..budget()
        })
        .unwrap();
    let redactor = Redactor::empty();
    assert!(matches!(
        denied_host(&mut fx, &scope, true, &redactor),
        DurableError::Authority(_)
    ));
    let mut other = setup();
    let before = snapshot(&other.db);
    let child = assignment();
    let authority = DelegationAuthority {
        stores: None,
        refs: Default::default(),
    };
    let request = || DurableAssignment {
        fence: DelegationFence::from_claim(&other.claim).unwrap(),
        slot: "allowed",
        assignment: &child,
        authority: &authority,
    };
    let result = scope.dispatch_durable(
        &mut other.db,
        request(),
        other.clock.as_ref(),
        &redactor,
        |id, _, worker, _| success(id, worker),
        |_, _, receipt| {
            (receipt.reference == "fixture-receipt").then(|| NonZeroU32::new(1).unwrap())
        },
    );
    assert!(matches!(result, Ok(Resolution::Verified(_))));
    assert!(matches!(
        scope.dispatch_durable(
            &mut other.db,
            request(),
            other.clock.as_ref(),
            &redactor,
            |_, _, _, _| panic!(),
            |_, _, _| panic!()
        ),
        Err(DurableError::Admission(_))
    ));
    assert_eq!(snapshot(&other.db), before);
}
#[test]
fn host_denial_interrupts_outstanding_work_and_fences_late_settlement() {
    let mut fx = setup();
    let pool = DelegationPool::new(&Instant::now);
    let scope = pool
        .root(Budget {
            seconds: 30,
            ..budget()
        })
        .unwrap();
    let clock = fx.clock.clone();
    fx.db
        .start_delegation(
            DelegationFence::from_claim(&fx.claim).unwrap(),
            "running",
            true,
            clock.as_ref(),
        )
        .unwrap();
    assert!(
        fx.db
            .list_interrupted_delegations(PROJECT, clock.as_ref())
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        denied_host(&mut fx, &scope, true, &Redactor::empty()),
        DurableError::Authority("authority_missing")
    ));
    let blocked = snapshot(&fx.db);
    let original = DelegationFence::from_claim(&fx.claim).unwrap();
    assert!(matches!(
        fx.db.settle_delegation(
            original,
            "running",
            DelegationState::Verified,
            clock.as_ref()
        ),
        Err(impkeeper_storage::StorageError::VersionConflict { .. })
    ));
    let slots = fx
        .db
        .list_delegations(PROJECT, TASK, clock.as_ref())
        .unwrap();
    assert_eq!(slots.len(), 1);
    assert_eq!(slots[0].slot, "running");
    assert_eq!(slots[0].state, DelegationState::Started);
    assert!(slots[0].interrupted);
    assert_eq!(snapshot(&fx.db), blocked);
}
