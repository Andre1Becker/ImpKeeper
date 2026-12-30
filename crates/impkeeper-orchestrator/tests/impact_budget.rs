//! Fixture-backed orchestrator integration tests for the per-task impact
//! budget (orchestrator contract 40, schema 37, ADR 0151): config precedence,
//! over-budget waits with a WP02 pending approval, grant/consumption with zero
//! guarded side effects before approval, durable counts across restart and a
//! second approval on the next crossing, and unchanged precedence of emergency
//! stop, open conflict, schema mismatch and policy denial.

mod support;
use std::cell::Cell;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Arc;

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::event::EventType;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::impact::{ImpactBound, ImpactBudget, ImpactDeclaration};
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{TaskStatus, WaitReason};
use impkeeper_orchestrator::delegation::{
    Assignment, Budget as DelegationBudget, Claim, DelegationAuthority, DelegationPool,
    DurableAssignment, Receipt,
};
use impkeeper_orchestrator::{ImpactActionDraft, Orchestrator, impact_budget_approval_scope};
use impkeeper_security::approvals::ApprovalStore;
use impkeeper_security::policy::{
    Decision, PolicyEngine, PolicyRequest, Profile, ProjectPolicy, RiskTier,
};
use impkeeper_storage::{
    ClaimedTask, DelegationFence, EffectReceiver, FinishOutcome, LeaseProof, NewEffect, ReadBack,
    ReceiverError, ReplayOutcome, WriteCandidateInput,
};
use serde_json::{Value, json};

const PROJECT: &str = "project-a";
const TASK: &str = "task-a";
const T: i64 = 1_767_225_600;

struct SharedClock(Arc<FixedClock>);

impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    clock: Arc<FixedClock>,
    orch: Orchestrator,
    approvals: ApprovalStore,
    policy: PolicyEngine,
}

fn setup() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("impact.sqlite");
    let clock = Arc::new(FixedClock::new(T));
    let mut orch = Orchestrator::open(&path, clock.as_ref(), &mut DeterministicRandom::new(7))
        .expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    let approvals = ApprovalStore::open_durable(
        &path,
        Box::new(SharedClock(clock.clone())),
        Redactor::empty(),
    )
    .expect("durable approval store");
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &Redactor::empty())
        .expect("create task");
    Fixture {
        _dir: dir,
        path,
        clock,
        orch,
        approvals,
        policy: PolicyEngine::new(),
    }
}

fn claim(fixture: &mut Fixture, owner: &str) -> ClaimedTask {
    let clock = fixture.clock.clone();
    fixture
        .orch
        .claim_next(PROJECT, owner, 120, clock.as_ref(), &Redactor::empty())
        .expect("claim")
        .expect("claimed")
}

fn save_checkpoint(fixture: &mut Fixture) {
    fixture
        .orch
        .database_mut()
        .save_checkpoint(
            PROJECT,
            TASK,
            0,
            &json!({"step": 0, "goal": "impact budget fixture"}),
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .expect("checkpoint");
}

fn decl(files: &[&str], effect: bool, targets: &[&str]) -> ImpactDeclaration {
    ImpactDeclaration {
        changed_files: files.iter().map(|value| (*value).to_string()).collect(),
        external_effect: effect,
        external_effect_key: None,
        targets: targets.iter().map(|value| (*value).to_string()).collect(),
    }
}

fn zero_budget() -> ImpactBudget {
    ImpactBudget {
        max_changed_files: 0,
        max_external_effects: 0,
        max_distinct_targets: 0,
    }
}

fn events(fixture: &Fixture) -> Vec<impkeeper_core::event::EventEnvelope> {
    match fixture
        .orch
        .database()
        .replay(PROJECT, TASK, None)
        .expect("replay")
    {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

struct CountingReceiver {
    dispatch_calls: Cell<u32>,
}

impl EffectReceiver for CountingReceiver {
    fn dispatch(
        &mut self,
        _idem_key: &str,
        _effect_id: &str,
        payload_json: &str,
    ) -> Result<Value, ReceiverError> {
        self.dispatch_calls.set(self.dispatch_calls.get() + 1);
        Ok(json!({"applied": payload_json.len()}))
    }

    fn read_back(&self, _idem_key: &str) -> ReadBack {
        ReadBack::Unavailable
    }
}

fn candidate_input<'a>(fence: DelegationFence<'a>, name: &'a str) -> WriteCandidateInput<'a> {
    WriteCandidateInput {
        fence,
        candidate: name,
        write_target: "src/lib.rs",
        base_revision: "rev-1",
        writer_id: "writer-a",
        intended_scope: "src/lib.rs",
        artifact_reference: "src/lib.rs",
        integrity: "sha256-abc",
        evidence_id: NonZeroU32::new(42).unwrap(),
        verified: true,
        merge_ready: true,
    }
}

fn approve_scope(
    scope: &impkeeper_security::approvals::ApprovalScope,
    id: &str,
    fixture: &Fixture,
) {
    fixture
        .approvals
        .approve(id, scope, "owner", None)
        .expect("owner approve");
}

fn admit_draft<'a>(
    fixture: &mut Fixture,
    action_id: &'a str,
    declaration: &'a ImpactDeclaration,
    approval_id: Option<&'a str>,
    proof: LeaseProof<'a>,
) -> Result<impkeeper_storage::ImpactAdmissionOutcome, impkeeper_orchestrator::OrchestratorError> {
    admit_draft_for(fixture, "edit", action_id, declaration, approval_id, proof)
}

fn admit_draft_for<'a>(
    fixture: &mut Fixture,
    operation: &'a str,
    action_id: &'a str,
    declaration: &'a ImpactDeclaration,
    approval_id: Option<&'a str>,
    proof: LeaseProof<'a>,
) -> Result<impkeeper_storage::ImpactAdmissionOutcome, impkeeper_orchestrator::OrchestratorError> {
    let Fixture {
        orch,
        policy,
        clock,
        ..
    } = fixture;
    let draft = ImpactActionDraft {
        project_id: PROJECT,
        task_id: TASK,
        action_id,
        operation,
        declaration,
        approval_id,
        approval_expires_at: None,
    };
    orch.admit_impact_action(&draft, policy, proof, clock.as_ref(), &Redactor::empty())
}

#[test]
fn over_budget_action_parks_task_and_dispatches_only_after_owner_approval_is_consumed() {
    let mut fixture = setup();
    let claimed = claim(&mut fixture, "owner-a");
    save_checkpoint(&mut fixture);

    // Configuration path inside the boundary: the WP02 project policy
    // override is resolved by the boundary itself (the caller supplies no
    // budget), absent projects use the named defaults, and the policy decision
    // itself is unchanged by the budget configuration.
    let zero = zero_budget();
    fixture.policy.set_project_policy(
        PROJECT,
        ProjectPolicy {
            denied_operations: vec![],
            preauthorized_r3_operations: vec![],
            impact_budget: Some(zero),
        },
    );
    assert_eq!(fixture.policy.impact_budget_for(PROJECT), Some(zero));
    assert_eq!(fixture.policy.impact_budget_for("project-b"), None);
    let mut denied_engine = PolicyEngine::new();
    denied_engine.set_project_policy(
        PROJECT,
        ProjectPolicy {
            denied_operations: vec!["edit".into()],
            preauthorized_r3_operations: vec![],
            impact_budget: Some(zero),
        },
    );
    assert_eq!(
        denied_engine.evaluate(&PolicyRequest {
            profile: Profile::Autonomous,
            risk: RiskTier::R2Modify,
            operation: "edit".into(),
            caller_project: PROJECT.into(),
            target_project: PROJECT.into(),
            isolation_required: false,
            isolation_satisfied: true,
            budget_exhausted: false,
            untrusted_context: None,
        }),
        Decision::Deny {
            reason: "denied_by_project_policy".into()
        }
    );
    let configured = zero;
    assert_eq!(
        fixture
            .orch
            .resolved_impact_budget(&fixture.policy, PROJECT),
        zero
    );
    assert_eq!(
        fixture
            .orch
            .resolved_impact_budget(&fixture.policy, "project-b"),
        ImpactBudget::defaults()
    );

    let declaration = decl(&["src/a.rs"], true, &["target-a"]);
    let declared_evaluation = fixture
        .orch
        .evaluate_impact_budget(
            PROJECT,
            TASK,
            "action-1",
            "edit",
            &declaration,
            &fixture.policy,
        )
        .expect("evaluate");
    assert_eq!(declared_evaluation.exceeded.len(), 3);
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };

    // Over budget: task waits visibly and one pending approval is created.
    let waiting =
        admit_draft(&mut fixture, "action-1", &declaration, None, proof).expect("over budget wait");
    let impkeeper_storage::ImpactAdmissionOutcome::WaitingApproval {
        task: waiting_task,
        approval_id,
        counts,
        prospective,
        exceeded,
    } = waiting
    else {
        panic!("expected waiting approval");
    };
    assert_eq!(counts, Default::default());
    assert_eq!(prospective.changed_files, 1);
    assert_eq!(prospective.external_effects, 1);
    assert_eq!(prospective.distinct_targets, 1);
    assert_eq!(
        exceeded,
        vec![
            ImpactBound::ChangedFiles,
            ImpactBound::ExternalEffects,
            ImpactBound::DistinctTargets
        ]
    );
    assert_eq!(waiting_task.status, TaskStatus::Waiting);
    assert_eq!(waiting_task.wait_reason.as_deref(), Some("budget"));
    assert_eq!(
        waiting_task.status.boundary_label(Some(WaitReason::Budget)),
        "waitingForBudget"
    );
    assert_eq!(waiting_task.resume_policy.as_str(), "manual");
    assert!(
        fixture
            .orch
            .database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none()
    );

    // Zero guarded side effects before approval: no journal row and no
    // committed ledger row exist yet; only the proposed ledger rows do.
    let mut receiver = CountingReceiver {
        dispatch_calls: Cell::new(0),
    };
    let journal_count = |raw: &Path| -> i64 {
        rusqlite::Connection::open(raw)
            .expect("raw")
            .query_row("SELECT COUNT(*) FROM journal", [], |row| row.get(0))
            .expect("count")
    };
    assert_eq!(journal_count(&fixture.path), 0);
    let proposed_ledger = fixture
        .orch
        .list_impact_ledger(PROJECT, TASK)
        .expect("ledger");
    assert!(!proposed_ledger.is_empty());
    assert!(proposed_ledger.iter().all(|row| row.state == "proposed"));

    // The pending approval is bound to the exact action scope.
    let pending = fixture.approvals.try_list_pending().expect("pending");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, approval_id);
    let expected_scope = impact_budget_approval_scope(
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &configured,
        &declared_evaluation.exceeded,
    );
    assert_eq!(pending[0].scope, expected_scope);
    assert_eq!(pending[0].scope_hash, expected_scope.request_hash());
    assert!(pending[0].one_time);
    assert_eq!(pending[0].scope.tool, "impact_budget");
    assert_eq!(pending[0].scope.operation, "impact_budget_exceeded");
    assert_eq!(pending[0].scope.target, "action-1");
    assert_eq!(pending[0].scope.risk, RiskTier::R2Modify);
    assert!(pending[0].scope.credential_scope.is_empty());

    // Events are metadata-only and ordered: status change then approval_required.
    let events_after_wait = events(&fixture);
    let tail: Vec<EventType> = events_after_wait
        .iter()
        .rev()
        .take(2)
        .map(|event| event.event_type)
        .collect();
    assert_eq!(
        tail,
        vec![EventType::ImpactBudgetChanged, EventType::TaskStatusChanged]
    );
    let approval_event = events_after_wait.last().expect("event");
    assert_eq!(approval_event.payload["action"], "approval_required");
    assert_eq!(approval_event.payload["action_id"], "action-1");
    assert_eq!(approval_event.payload["approval_id"], approval_id.as_str());
    assert_eq!(
        approval_event.payload["exceeded"],
        json!(["changed_files", "external_effects", "distinct_targets"])
    );
    assert!(approval_event.payload.get("changed_files").is_none());

    // Pending approval alone is not authority; an exact owner approval is.
    let reclaimed = {
        let waiting = fixture
            .orch
            .database()
            .get_task(PROJECT, TASK)
            .expect("task");
        let clock = fixture.clock.clone();
        fixture
            .orch
            .resume(
                PROJECT,
                TASK,
                waiting.version,
                clock.as_ref(),
                &Redactor::empty(),
            )
            .expect("resume");
        claim(&mut fixture, "owner-b")
    };
    let proof_b = LeaseProof {
        owner: "owner-b",
        lease_epoch: reclaimed.lease.lease_epoch,
    };
    let pending_refusal = admit_draft(
        &mut fixture,
        "action-1",
        &declaration,
        Some(&approval_id),
        proof_b,
    );
    assert_eq!(
        pending_refusal.expect_err("pending refuses").label(),
        "impact_approval_pending"
    );
    assert_eq!(journal_count(&fixture.path), 0);
    approve_scope(&expected_scope, &approval_id, &fixture);
    let approved = admit_draft(
        &mut fixture,
        "action-1",
        &declaration,
        Some(&approval_id),
        proof_b,
    )
    .expect("approved dispatch");
    let impkeeper_storage::ImpactAdmissionOutcome::Admitted {
        approval_id: consumed,
        already_recorded,
        counts: admitted_counts,
        prospective: admitted_prospective,
    } = approved
    else {
        panic!("expected admitted");
    };
    assert!(!already_recorded);
    assert_eq!(consumed.as_deref(), Some(approval_id.as_str()));
    assert_eq!(admitted_counts, Default::default());
    assert_eq!(admitted_prospective, prospective);
    assert!(matches!(
        fixture
            .approvals
            .try_get(&approval_id)
            .expect("get")
            .expect("record")
            .status,
        impkeeper_security::approvals::ApprovalStatus::Consumed { at } if at == T
    ));
    let events_after_dispatch = events(&fixture);
    let dispatch_tail: Vec<EventType> = events_after_dispatch
        .iter()
        .rev()
        .take(3)
        .map(|event| event.event_type)
        .collect();
    assert_eq!(
        dispatch_tail,
        vec![
            EventType::ImpactBudgetChanged,
            EventType::TaskStatusChanged,
            EventType::TaskStatusChanged
        ],
        "approved_dispatch follows the lease claim"
    );
    let dispatch_event = events_after_dispatch.last().expect("event");
    assert_eq!(dispatch_event.payload["action"], "approved_dispatch");
    assert_eq!(dispatch_event.payload["approval_id"], approval_id.as_str());

    // Now the guarded action is prepared, dispatched once and confirmed.
    let effect = NewEffect {
        project_id: PROJECT,
        task_id: TASK,
        idem_key: "idem-impact-1",
        effect_id: "effect-impact-1",
        payload: &json!({"tool": "edit", "changed_files": ["src/a.rs"]}),
    };
    let clock = fixture.clock.clone();
    let redactor = Redactor::empty();
    let prepared = fixture
        .orch
        .database_mut()
        .prepare_effect(&effect, clock.as_ref(), &redactor)
        .expect("prepare");
    assert_eq!(prepared.state, impkeeper_storage::JournalState::Prepared);
    assert!(receiver.dispatch_calls.get() == 0);
    let dispatched = fixture
        .orch
        .database_mut()
        .try_mark_dispatched("idem-impact-1", clock.as_ref(), &redactor)
        .expect("mark dispatched")
        .expect("claimed dispatch");
    assert_eq!(
        dispatched.state,
        impkeeper_storage::JournalState::Dispatched
    );
    let record = receiver
        .dispatch("idem-impact-1", "effect-impact-1", "{}")
        .expect("dispatch");
    fixture
        .orch
        .database_mut()
        .confirm_effect("idem-impact-1", &record, clock.as_ref(), &redactor)
        .expect("confirm");
    assert_eq!(receiver.dispatch_calls.get(), 1);
    let ledger = fixture
        .orch
        .list_impact_ledger(PROJECT, TASK)
        .expect("ledger");
    assert_eq!(
        ledger.len(),
        3,
        "one file, one target and one external effect"
    );
    assert!(ledger.iter().all(|row| row.state == "committed"));

    // Re-admission of the same bounded action is idempotent.
    let repeated =
        admit_draft(&mut fixture, "action-1", &declaration, None, proof_b).expect("idempotent");
    assert!(matches!(
        repeated,
        impkeeper_storage::ImpactAdmissionOutcome::Admitted {
            already_recorded: true,
            ..
        }
    ));
    // A second crossing action needs a second approval.
    let second_declaration = decl(&["src/b.rs"], true, &["target-b"]);
    let second = admit_draft(&mut fixture, "action-2", &second_declaration, None, proof_b)
        .expect("second wait");
    let impkeeper_storage::ImpactAdmissionOutcome::WaitingApproval {
        approval_id: second_id,
        ..
    } = second
    else {
        panic!("expected second wait");
    };
    assert_ne!(second_id, approval_id);
    assert!(
        fixture
            .approvals
            .try_get(&second_id)
            .expect("get")
            .is_some()
    );
}

#[test]
fn cross_bound_wait_then_restart_keeps_counts_and_requires_the_next_approval() {
    let mut fixture = setup();
    let claimed = claim(&mut fixture, "owner-a");
    save_checkpoint(&mut fixture);
    // Configured override smaller than the defaults (config precedence path).
    let tight = ImpactBudget {
        max_changed_files: 1,
        max_external_effects: 0,
        max_distinct_targets: 1,
    };
    fixture.policy.set_project_policy(
        PROJECT,
        ProjectPolicy {
            denied_operations: vec![],
            preauthorized_r3_operations: vec![],
            impact_budget: Some(tight),
        },
    );
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };
    // Within budget: one file and one target.
    let first = decl(&["src/a.rs"], false, &["target-a"]);
    let admitted =
        admit_draft(&mut fixture, "action-1", &first, None, proof).expect("within budget");
    assert!(matches!(
        admitted,
        impkeeper_storage::ImpactAdmissionOutcome::Admitted {
            already_recorded: false,
            ..
        }
    ));
    // The next action crosses changed files and distinct targets at once.
    let second = decl(&["src/b.rs"], false, &["target-b"]);
    let waiting =
        admit_draft(&mut fixture, "action-2", &second, None, proof).expect("crossing both bounds");
    let impkeeper_storage::ImpactAdmissionOutcome::WaitingApproval {
        approval_id,
        exceeded,
        counts,
        prospective,
        ..
    } = waiting
    else {
        panic!("expected waiting approval");
    };
    assert_eq!(
        exceeded,
        vec![ImpactBound::ChangedFiles, ImpactBound::DistinctTargets]
    );
    assert_eq!(counts.changed_files, 1);
    assert_eq!(prospective.changed_files, 2);
    assert_eq!(prospective.distinct_targets, 2);
    let pending = fixture.approvals.try_list_pending().expect("pending");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, approval_id);

    // Restart: reopen the orchestrator on the same database; durable rows keep
    // the counts and the park survives.
    let path = fixture.path.clone();
    let clock = fixture.clock.clone();
    drop(fixture.orch);
    fixture.orch = Orchestrator::open(&path, clock.as_ref(), &mut DeterministicRandom::new(9))
        .expect("reopen");
    let task = fixture
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task");
    assert_eq!(task.status, TaskStatus::Waiting);
    assert_eq!(task.wait_reason.as_deref(), Some("budget"));
    let evaluation = fixture
        .orch
        .evaluate_impact_budget(
            PROJECT,
            TASK,
            "action-3",
            "edit",
            &decl(&["src/c.rs"], false, &[]),
            &fixture.policy,
        )
        .expect("evaluate after restart");
    assert_eq!(evaluation.confirmed.changed_files, 1);
    assert_eq!(evaluation.confirmed.distinct_targets, 1);
    assert_eq!(evaluation.exceeded, vec![ImpactBound::ChangedFiles]);

    // Restart the approval store over the same database on a later clock: a
    // crashed task cannot reset or bypass the budget, and the pending approval
    // is still the only one.
    let approvals = ApprovalStore::open_durable(
        &path,
        Box::new(SharedClock(clock.clone())),
        Redactor::empty(),
    )
    .expect("reopen approvals");
    fixture.approvals = approvals;
    assert_eq!(
        fixture.approvals.try_list_pending().expect("pending").len(),
        1
    );
    let ledger = fixture
        .orch
        .list_impact_ledger(PROJECT, TASK)
        .expect("ledger");
    assert_eq!(
        ledger.iter().filter(|row| row.state == "committed").count(),
        2,
        "action-1 one file and one target are committed"
    );
    assert!(
        ledger
            .iter()
            .filter(|row| row.state == "proposed" && row.action_id == "action-2")
            .count()
            >= 2
    );
}

#[test]
fn precedence_emergency_stop_open_conflict_schema_and_policy_are_unchanged() {
    let mut fixture = setup();
    let claimed = claim(&mut fixture, "owner-a");
    let budget = ImpactBudget::defaults();
    let declaration = decl(&["src/a.rs"], false, &[]);
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };

    // Open conflict: the existing guard refuses completion and claims with the
    // accepted labels before any impact admission can run.
    let fence = DelegationFence::from_claim(&claimed).expect("fence");
    let origin = std::time::Instant::now();
    let now = || origin;
    let pool = DelegationPool::new(&now);
    let scope = pool
        .root(DelegationBudget {
            tokens: 10,
            seconds: 30,
            micros_eur: 0,
        })
        .expect("root");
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
        risk: RiskTier::R2Modify,
        budget: DelegationBudget {
            tokens: 5,
            seconds: 10,
            micros_eur: 0,
        },
    };
    let authority = DelegationAuthority {
        stores: None,
        refs: Default::default(),
    };
    let canary = "fixture-worker-reference-canary-impact";
    let resolution = scope
        .run_durable(
            fixture.orch.database_mut(),
            DurableAssignment {
                fence,
                slot: "writer-a",
                assignment: &assignment,
                authority: &authority,
            },
            fixture.clock.as_ref(),
            |id, _, _, _| Claim::Succeeded {
                evidence: vec![Receipt {
                    assignment: id,
                    criterion: "tests".into(),
                    reference: canary.into(),
                }],
            },
            |_, _, receipt| {
                (receipt.criterion == "tests" && receipt.reference == canary)
                    .then(|| NonZeroU32::new(42).unwrap())
            },
        )
        .expect("durable delegation");
    assert!(matches!(
        resolution,
        impkeeper_orchestrator::delegation::Resolution::Verified(_)
    ));
    let fence = DelegationFence::from_claim(&claimed).expect("fence");
    fixture
        .orch
        .database_mut()
        .register_write_candidate(candidate_input(fence, "alpha"), fixture.clock.as_ref())
        .expect("first candidate");
    fixture
        .orch
        .database_mut()
        .register_write_candidate(candidate_input(fence, "beta"), fixture.clock.as_ref())
        .expect("second candidate opens conflict");
    let conflict_task = fixture
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task");
    let clock = fixture.clock.clone();
    let finish = fixture.orch.database_mut().finish_task(
        PROJECT,
        TASK,
        conflict_task.version,
        proof,
        FinishOutcome::Completed,
        clock.as_ref(),
        &Redactor::empty(),
    );
    assert!(matches!(
        finish,
        Err(impkeeper_storage::StorageError::ConflictReviewBlocked { .. })
    ));
    // Real admission under the open conflict: the existing conflict guard
    // refuses with its accepted label and writes no ledger, approval or event.
    fn raw_count(path: &Path, table: &str) -> i64 {
        rusqlite::Connection::open(path)
            .expect("raw")
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("count")
    }
    let conflict_refusal = admit_draft(&mut fixture, "action-1", &declaration, None, proof);
    assert_eq!(
        conflict_refusal.expect_err("open conflict").label(),
        "conflict_review_required"
    );
    assert_eq!(raw_count(&fixture.path, "task_impact_ledger"), 0);
    assert_eq!(raw_count(&fixture.path, "task_impact_actions"), 0);
    assert_eq!(raw_count(&fixture.path, "approvals"), 0);
    assert!(
        !events(&fixture)
            .iter()
            .any(|event| event.event_type == EventType::ImpactBudgetChanged)
    );

    // Policy denial: a project policy that denies the operation refuses the
    // real admission boundary with the existing policy label before any
    // budget work, and the configuration does not change that decision.
    fixture.policy.set_project_policy(
        PROJECT,
        ProjectPolicy {
            denied_operations: vec!["edit".into()],
            preauthorized_r3_operations: vec![],
            impact_budget: Some(budget),
        },
    );
    assert_eq!(
        fixture.policy.evaluate(&PolicyRequest {
            profile: Profile::Autonomous,
            risk: RiskTier::R2Modify,
            operation: "edit".into(),
            caller_project: PROJECT.into(),
            target_project: PROJECT.into(),
            isolation_required: true,
            isolation_satisfied: true,
            budget_exhausted: false,
            untrusted_context: None,
        }),
        Decision::Deny {
            reason: "denied_by_project_policy".into()
        }
    );
    let denied_admission = admit_draft(&mut fixture, "action-1", &declaration, None, proof);
    assert_eq!(
        denied_admission.expect_err("policy denial").label(),
        "denied_by_project_policy"
    );
    let denied_evaluation = fixture.orch.evaluate_impact_budget(
        PROJECT,
        TASK,
        "action-1",
        "edit",
        &declaration,
        &fixture.policy,
    );
    assert_eq!(
        denied_evaluation.expect_err("policy denial").label(),
        "denied_by_project_policy"
    );
    assert_eq!(raw_count(&fixture.path, "task_impact_ledger"), 0);
    assert_eq!(raw_count(&fixture.path, "task_impact_actions"), 0);
    assert_eq!(raw_count(&fixture.path, "approvals"), 0);
    assert!(
        !events(&fixture)
            .iter()
            .any(|event| event.event_type == EventType::ImpactBudgetChanged)
    );

    // Persistent emergency stop keeps its existing label and writes nothing.
    fixture.policy = PolicyEngine::new();
    let stopped_before = events(&fixture).len();
    fixture
        .orch
        .database_mut()
        .activate_emergency_stop("owner", clock.as_ref())
        .expect("activate emergency stop");
    let stopped = admit_draft(&mut fixture, "action-1", &declaration, None, proof);
    assert_eq!(
        stopped.expect_err("emergency stop").label(),
        "emergency_stop_active"
    );
    assert!(
        !events(&fixture)
            .iter()
            .any(|event| event.event_type == EventType::ImpactBudgetChanged)
    );
    assert!(
        fixture
            .orch
            .list_impact_ledger(PROJECT, TASK)
            .expect("ledger")
            .is_empty()
    );
    assert_eq!(raw_count(&fixture.path, "approvals"), 0);
    assert_eq!(raw_count(&fixture.path, "task_impact_actions"), 0);
    assert!(events(&fixture).len() >= stopped_before);

    // Schema mismatch fails closed with the fixed schema label.
    {
        let raw = rusqlite::Connection::open(&fixture.path).expect("raw");
        raw.execute_batch("DROP TABLE task_impact_ledger;")
            .expect("drop ledger");
    }
    let schema_refusal = fixture.orch.evaluate_impact_budget(
        PROJECT,
        TASK,
        "action-1",
        "edit",
        &declaration,
        &fixture.policy,
    );
    assert_eq!(
        schema_refusal.expect_err("schema guard").label(),
        "impact_budget_schema"
    );
}

#[test]
fn tighter_policy_override_is_resolved_inside_the_boundary_and_cannot_be_bypassed() {
    // With no configured override the same one-file action is within the
    // named defaults and admits.
    let mut fixture = setup();
    let claimed = claim(&mut fixture, "owner-a");
    save_checkpoint(&mut fixture);
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };
    let declaration = decl(&["src/a.rs"], false, &[]);
    let admitted = admit_draft(&mut fixture, "action-1", &declaration, None, proof)
        .expect("defaults admit one file");
    assert!(matches!(
        admitted,
        impkeeper_storage::ImpactAdmissionOutcome::Admitted {
            already_recorded: false,
            ..
        }
    ));

    // With a tighter policy override (zero changed files) the boundary
    // resolves it itself: there is no caller budget argument to widen or omit,
    // and the action is parked with a pending approval.
    let mut strict = setup();
    let claimed = claim(&mut strict, "owner-a");
    save_checkpoint(&mut strict);
    strict.policy.set_project_policy(
        PROJECT,
        ProjectPolicy {
            denied_operations: vec![],
            preauthorized_r3_operations: vec![],
            impact_budget: Some(zero_budget()),
        },
    );
    assert_eq!(
        strict.orch.resolved_impact_budget(&strict.policy, PROJECT),
        zero_budget()
    );
    assert_eq!(
        strict
            .orch
            .resolved_impact_budget(&strict.policy, "project-b"),
        ImpactBudget::defaults()
    );
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };
    let waiting = admit_draft(&mut strict, "action-1", &declaration, None, proof)
        .expect("tight override waits");
    let impkeeper_storage::ImpactAdmissionOutcome::WaitingApproval {
        approval_id,
        exceeded,
        ..
    } = waiting
    else {
        panic!("expected waiting approval");
    };
    assert_eq!(exceeded, vec![ImpactBound::ChangedFiles]);
    let pending = strict.approvals.try_list_pending().expect("pending");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, approval_id);
    assert!(
        strict
            .approvals
            .try_get(&approval_id)
            .expect("get")
            .is_some()
    );
    let journal_rows: i64 = rusqlite::Connection::open(&strict.path)
        .expect("raw")
        .query_row("SELECT COUNT(*) FROM journal", [], |row| row.get(0))
        .expect("count");
    assert_eq!(journal_rows, 0, "no side effect before approval");
}
