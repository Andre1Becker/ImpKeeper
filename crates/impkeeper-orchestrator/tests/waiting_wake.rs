use std::collections::HashMap;
mod support;
use std::num::NonZeroU32;
use std::path::Path;
use std::time::Instant;

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_orchestrator::delegation::{
    Assignment, Budget as DelegationBudget, Claim, DelegationAuthority, DelegationPool,
    DurableAssignment, Receipt,
};
use impkeeper_orchestrator::{
    CheckpointDraft, GoalContractDraft, Orchestrator, ProgressReportInput, TaskAuthorityRefs,
    TaskRevalidation, WaitingResume,
};
use impkeeper_security::policy::RiskTier;
use impkeeper_storage::{
    DelegationFence, EffectReceiver, EmergencyTaskRef, JournalState, NewEffect, ReadBack,
    ReceiverError, ReplayOutcome, STAGNATION_STOP_REASON, Task, WaitRequest, WriteCandidateInput,
};
use serde_json::{Value, json};

const PROJECT: &str = "project-a";
const NOW: i64 = 1_000;
const GOAL: &str = "Read the current project's report and return a JSON citation.";

fn open_orchestrator(db_path: &Path, clock: &dyn Clock) -> Orchestrator {
    let mut random = DeterministicRandom::new(7);
    let mut orch = Orchestrator::open(db_path, clock, &mut random).expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn create_task(orch: &mut Orchestrator, task: &str, clock: &dyn Clock, redactor: &Redactor) {
    orch.database_mut()
        .create_task(PROJECT, task, clock, redactor)
        .expect("create task");
}

fn save_goal_checkpoint(
    orch: &mut Orchestrator,
    task: &str,
    clock: &dyn Clock,
    redactor: &Redactor,
) {
    let draft = CheckpointDraft::minimal(
        1,
        GOAL,
        "read the bound test report and verify the citation",
    );
    orch.checkpoint(PROJECT, task, &draft, clock, redactor)
        .expect("save goal checkpoint");
}

fn task_row(orch: &Orchestrator, task: &str) -> Task {
    orch.database().get_task(PROJECT, task).expect("task")
}

fn wait_task(
    orch: &mut Orchestrator,
    task: &str,
    reason: WaitReason,
    policy: ResumePolicy,
    next_eligible_at: Option<i64>,
    clock: &dyn Clock,
    redactor: &Redactor,
) -> Task {
    let current = task_row(orch, task);
    orch.wait(
        &WaitRequest {
            project_id: PROJECT,
            task_id: task,
            expected_version: current.version,
            reason,
            resume_policy: policy,
            next_eligible_at,
        },
        clock,
        redactor,
    )
    .expect("wait")
}

fn replay_events(orch: &Orchestrator, task: &str) -> Vec<(String, Value)> {
    match orch
        .database()
        .replay(PROJECT, task, None)
        .expect("replay events")
    {
        ReplayOutcome::Events(page) => page
            .events
            .into_iter()
            .map(|event| (event.event_type.as_str().to_string(), event.payload))
            .collect(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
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
        Err(ReceiverError::Rejected("no_dispatch".to_string()))
    }

    fn read_back(&self, _idem_key: &str) -> ReadBack {
        ReadBack::Unavailable
    }
}

fn wake(
    orch: &mut Orchestrator,
    task: &str,
    check: Option<&TaskRevalidation>,
    clock: &dyn Clock,
    redactor: &Redactor,
) -> WaitingResume {
    orch.resume_waiting_task(PROJECT, task, check, None, clock, redactor)
        .expect("wake")
}

#[test]
fn wake_requeues_due_auto_wait_and_refuses_manual_future_and_non_waiting_tasks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("wake.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, &clock);
    let clear = TaskRevalidation::all_clear();

    create_task(&mut orch, "manual", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "manual", &clock, &redactor);
    let manual = wait_task(
        &mut orch,
        "manual",
        WaitReason::Approval,
        ResumePolicy::Manual,
        None,
        &clock,
        &redactor,
    );
    match wake(&mut orch, "manual", Some(&clear), &clock, &redactor) {
        WaitingResume::Refused { task, label } => {
            assert_eq!(label, "waiting_approval");
            assert_eq!(task.status, TaskStatus::Waiting);
            assert_eq!(task.version, manual.version);
        }
        other => panic!("expected refusal, got {other:?}"),
    }

    create_task(&mut orch, "future", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "future", &clock, &redactor);
    let future = wait_task(
        &mut orch,
        "future",
        WaitReason::Quota,
        ResumePolicy::Auto,
        Some(NOW + 12),
        &clock,
        &redactor,
    );
    match wake(&mut orch, "future", Some(&clear), &clock, &redactor) {
        WaitingResume::Refused { task, label } => {
            assert_eq!(label, "waiting_not_due");
            assert_eq!(task.status, TaskStatus::Waiting);
            assert_eq!(task.version, future.version);
        }
        other => panic!("expected refusal, got {other:?}"),
    }

    create_task(&mut orch, "queued", &clock, &redactor);
    let queued = task_row(&orch, "queued");
    match wake(&mut orch, "queued", Some(&clear), &clock, &redactor) {
        WaitingResume::Refused { task, label } => {
            assert_eq!(label, "not_waiting");
            assert_eq!(task.status, TaskStatus::Queued);
            assert_eq!(task.version, queued.version);
        }
        other => panic!("expected refusal, got {other:?}"),
    }

    create_task(&mut orch, "due", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "due", &clock, &redactor);
    let due = wait_task(
        &mut orch,
        "due",
        WaitReason::Quota,
        ResumePolicy::Auto,
        Some(NOW),
        &clock,
        &redactor,
    );
    match wake(&mut orch, "due", Some(&clear), &clock, &redactor) {
        WaitingResume::Requeued(task) => {
            assert_eq!(task.status, TaskStatus::Queued);
            assert_eq!(task.wait_reason, None);
            assert_eq!(task.next_eligible_at, None);
            assert_eq!(task.version, due.version + 1);
            let stored = task_row(&orch, "due");
            assert_eq!(stored.status, TaskStatus::Queued);
            assert_eq!(stored.version, task.version);
        }
        other => panic!("expected requeue, got {other:?}"),
    }
    let events = replay_events(&orch, "due");
    assert!(events.iter().any(|(kind, payload)| {
        kind == "task_status_changed"
            && payload["from"] == "waiting"
            && payload["to"] == "queued"
            && payload["reason"] == "waiting_resumed"
    }));

    // An absent due time on an auto wait is due immediately.
    create_task(&mut orch, "immediate", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "immediate", &clock, &redactor);
    wait_task(
        &mut orch,
        "immediate",
        WaitReason::Quota,
        ResumePolicy::Auto,
        None,
        &clock,
        &redactor,
    );
    assert!(matches!(
        wake(&mut orch, "immediate", Some(&clear), &clock, &redactor),
        WaitingResume::Requeued(task) if task.status == TaskStatus::Queued
    ));
}

#[test]
fn wake_blocks_on_trusted_fact_refusals_in_fixed_order() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("facts.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, &clock);

    let mut deadline = TaskRevalidation::all_clear();
    deadline.deadline_unix = Some(NOW);
    let mut both = deadline.clone();
    both.budget_remaining = Some(0);
    let mut budget = TaskRevalidation::all_clear();
    budget.budget_remaining = Some(0);
    let mut provider = TaskRevalidation::all_clear();
    provider.provider_available = false;
    provider.dependencies_met = false;
    let mut dependencies = TaskRevalidation::all_clear();
    dependencies.dependencies_met = false;

    let cases: [(&'static str, TaskRevalidation, &'static str); 5] = [
        ("deadline", deadline, "deadline_expired"),
        ("both", both, "deadline_expired"),
        ("budget", budget, "budget_exhausted"),
        ("provider", provider, "provider_unavailable"),
        ("dependencies", dependencies, "dependency_unmet"),
    ];
    for (name, facts, expected) in cases {
        create_task(&mut orch, name, &clock, &redactor);
        save_goal_checkpoint(&mut orch, name, &clock, &redactor);
        let waiting = wait_task(
            &mut orch,
            name,
            WaitReason::Quota,
            ResumePolicy::Auto,
            None,
            &clock,
            &redactor,
        );
        match wake(&mut orch, name, Some(&facts), &clock, &redactor) {
            WaitingResume::Refused { task, label } => {
                assert_eq!(label, expected, "case {name}");
                assert_eq!(task.status, TaskStatus::Blocked, "case {name}");
                assert_eq!(task.wait_reason.as_deref(), Some(expected), "case {name}");
                assert_eq!(task.version, waiting.version + 1, "case {name}");
                let stored = task_row(&orch, name);
                assert_eq!(stored.status, TaskStatus::Blocked, "case {name}");
                assert_eq!(stored.wait_reason.as_deref(), Some(expected), "case {name}");
            }
            other => panic!("case {name}: expected refusal, got {other:?}"),
        }
    }
}

#[test]
fn wake_refuses_missing_facts_authority_and_missing_checkpoint() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("refuse.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, &clock);

    create_task(&mut orch, "no-facts", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "no-facts", &clock, &redactor);
    let waiting = wait_task(
        &mut orch,
        "no-facts",
        WaitReason::Quota,
        ResumePolicy::Auto,
        None,
        &clock,
        &redactor,
    );
    match wake(&mut orch, "no-facts", None, &clock, &redactor) {
        WaitingResume::Refused { task, label } => {
            assert_eq!(label, "revalidation_missing");
            assert_eq!(task.status, TaskStatus::Blocked);
            assert_eq!(task.version, waiting.version + 1);
        }
        other => panic!("expected refusal, got {other:?}"),
    }

    // An auto-resumable approval wait still needs a WP02 authority context.
    create_task(&mut orch, "approval", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "approval", &clock, &redactor);
    wait_task(
        &mut orch,
        "approval",
        WaitReason::Approval,
        ResumePolicy::Auto,
        None,
        &clock,
        &redactor,
    );
    let clear = TaskRevalidation::all_clear();
    match wake(&mut orch, "approval", Some(&clear), &clock, &redactor) {
        WaitingResume::Refused { task, label } => {
            assert_eq!(label, "authority_missing");
            assert_eq!(task.status, TaskStatus::Blocked);
            assert_eq!(task.wait_reason.as_deref(), Some("authority_missing"));
        }
        other => panic!("expected refusal, got {other:?}"),
    }

    create_task(&mut orch, "no-checkpoint", &clock, &redactor);
    wait_task(
        &mut orch,
        "no-checkpoint",
        WaitReason::Quota,
        ResumePolicy::Auto,
        None,
        &clock,
        &redactor,
    );
    match wake(&mut orch, "no-checkpoint", Some(&clear), &clock, &redactor) {
        WaitingResume::Refused { task, label } => {
            assert_eq!(label, "missing_checkpoint");
            assert_eq!(task.status, TaskStatus::Blocked);
            assert_eq!(task.wait_reason.as_deref(), Some("missing_checkpoint"));
        }
        other => panic!("expected refusal, got {other:?}"),
    }
}

#[test]
fn wake_refuses_emergency_stop_tasks_without_mutation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("emergency.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, &clock);
    let clear = TaskRevalidation::all_clear();

    create_task(&mut orch, "halted", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "halted", &clock, &redactor);
    wait_task(
        &mut orch,
        "halted",
        WaitReason::Quota,
        ResumePolicy::Auto,
        None,
        &clock,
        &redactor,
    );
    let before = task_row(&orch, "halted");

    orch.activate_emergency_stop("owner", None, &clock)
        .expect("activate stop");
    match wake(&mut orch, "halted", Some(&clear), &clock, &redactor) {
        WaitingResume::Refused { task, label } => {
            assert_eq!(label, "emergency_stop_active");
            assert_eq!(task, before);
        }
        other => panic!("expected refusal, got {other:?}"),
    }

    let state = orch.emergency_stop_state().expect("state");
    assert!(state.active);
    orch.release_emergency_stop("owner", state.version, &[], None, &clock)
        .expect("release without selection");
    match wake(&mut orch, "halted", Some(&clear), &clock, &redactor) {
        WaitingResume::Refused { task, label } => {
            assert_eq!(label, "emergency_stop_not_released");
            assert_eq!(task, before);
        }
        other => panic!("expected refusal, got {other:?}"),
    }

    // Selecting the task lifts the gate and the wake requeues it.
    orch.activate_emergency_stop("owner", None, &clock)
        .expect("activate stop again");
    let state = orch.emergency_stop_state().expect("state");
    orch.release_emergency_stop(
        "owner",
        state.version,
        &[EmergencyTaskRef {
            project_id: PROJECT.to_string(),
            task_id: "halted".to_string(),
        }],
        None,
        &clock,
    )
    .expect("release selected");
    assert!(matches!(
        wake(&mut orch, "halted", Some(&clear), &clock, &redactor),
        WaitingResume::Requeued(task) if task.status == TaskStatus::Queued
    ));
}

#[test]
fn wake_blocks_dispatched_unconfirmed_read_uncertain_without_dispatch() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("dispatched.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, &clock);
    let clear = TaskRevalidation::all_clear();

    create_task(&mut orch, "dispatched", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "dispatched", &clock, &redactor);
    orch.claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    let idem_key = format!("{PROJECT}:dispatched:attempt1:read_test_report");
    let payload = json!({"project": PROJECT, "report": "report.json"});
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "dispatched",
                idem_key: &idem_key,
                effect_id: &idem_key,
                payload: &payload,
            },
            &clock,
            &redactor,
        )
        .expect("prepare effect");
    orch.database_mut()
        .try_mark_dispatched(&idem_key, &clock, &redactor)
        .expect("dispatch")
        .expect("claimed dispatch");
    let waiting = wait_task(
        &mut orch,
        "dispatched",
        WaitReason::Quota,
        ResumePolicy::Auto,
        None,
        &clock,
        &redactor,
    );
    assert_eq!(waiting.status, TaskStatus::Waiting);

    match wake(&mut orch, "dispatched", Some(&clear), &clock, &redactor) {
        WaitingResume::Refused { task, label } => {
            assert_eq!(label, "reconciliation_required");
            assert_eq!(task.status, TaskStatus::Reconciling);
            assert_eq!(task.wait_reason.as_deref(), Some("reconciliation_required"));
        }
        other => panic!("expected refusal, got {other:?}"),
    }
    let journal = orch.database().get_journal(&idem_key).expect("journal");
    assert_eq!(journal.state, JournalState::Uncertain);
    let events = replay_events(&orch, "dispatched");
    assert!(events.iter().any(|(kind, payload)| {
        kind == "effect_uncertain" && payload["reason"] == "read_back_unavailable"
    }));
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "effect_uncertain")
            .count(),
        1
    );
}

#[test]
fn wake_refuses_uncertain_journal_on_a_waiting_task() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("uncertain.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, &clock);
    let clear = TaskRevalidation::all_clear();

    create_task(&mut orch, "uncertain", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "uncertain", &clock, &redactor);
    let waiting = wait_task(
        &mut orch,
        "uncertain",
        WaitReason::Quota,
        ResumePolicy::Auto,
        None,
        &clock,
        &redactor,
    );
    drop(orch);
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw sqlite");
        raw.execute(
            "INSERT INTO journal (idem_key, task_id, project_id, effect_id, state, payload_json, receipt_json, updated_at)
             VALUES (?1, 'uncertain', ?2, ?1, 'uncertain', '{}', NULL, ?3)",
            rusqlite::params!["uncertain:attempt1:read_test_report", PROJECT, NOW],
        )
        .expect("seed uncertain journal");
    }
    let mut orch = open_orchestrator(&db_path, &clock);
    match wake(&mut orch, "uncertain", Some(&clear), &clock, &redactor) {
        WaitingResume::Refused { task, label } => {
            assert_eq!(label, "reconciliation_required");
            assert_eq!(task.status, TaskStatus::Reconciling);
            assert_eq!(task.wait_reason.as_deref(), Some("reconciliation_required"));
            assert_eq!(task.version, waiting.version + 1);
        }
        other => panic!("expected refusal, got {other:?}"),
    }
}

#[test]
fn wake_refuses_delegation_join_block_and_persists_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("join.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, &clock);
    let clear = TaskRevalidation::all_clear();

    create_task(&mut orch, "joined", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "joined", &clock, &redactor);
    let claim = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    orch.database_mut()
        .start_delegation(fence, "req", true, &clock)
        .expect("start delegation");
    wait_task(
        &mut orch,
        "joined",
        WaitReason::Quota,
        ResumePolicy::Auto,
        None,
        &clock,
        &redactor,
    );
    match wake(&mut orch, "joined", Some(&clear), &clock, &redactor) {
        WaitingResume::Refused { task, label } => {
            assert_eq!(label, "delegation_interrupted_required");
            assert_eq!(task.status, TaskStatus::Blocked);
            assert_eq!(
                task.wait_reason.as_deref(),
                Some("delegation_interrupted_required")
            );
        }
        other => panic!("expected refusal, got {other:?}"),
    }
}

#[test]
fn wake_refuses_open_conflict_and_blocks_conflict_review_required() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("conflict.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, &clock);
    let clear = TaskRevalidation::all_clear();

    create_task(&mut orch, "conflict", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "conflict", &clock, &redactor);
    let claim = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    let evidence_id = verified_evidence(&mut orch, &claim, &clock);
    let candidate = |name: &'static str| WriteCandidateInput {
        fence: DelegationFence::from_claim(&claim).expect("fence"),
        candidate: name,
        write_target: "src/lib.rs",
        base_revision: "rev-1",
        writer_id: "writer-a",
        intended_scope: "src/lib.rs",
        artifact_reference: "src/lib.rs",
        integrity: "sha256-abc",
        evidence_id,
        verified: true,
        merge_ready: true,
    };
    orch.database_mut()
        .register_write_candidate(candidate("alpha"), &clock)
        .expect("first candidate");
    orch.database_mut()
        .register_write_candidate(candidate("beta"), &clock)
        .expect("second candidate");
    assert!(
        orch.database()
            .has_open_conflict(PROJECT, "conflict")
            .unwrap()
    );
    wait_task(
        &mut orch,
        "conflict",
        WaitReason::Quota,
        ResumePolicy::Auto,
        None,
        &clock,
        &redactor,
    );
    match wake(&mut orch, "conflict", Some(&clear), &clock, &redactor) {
        WaitingResume::Refused { task, label } => {
            assert_eq!(label, "conflict_review_required");
            assert_eq!(task.status, TaskStatus::Blocked);
            assert_eq!(
                task.wait_reason.as_deref(),
                Some("conflict_review_required")
            );
        }
        other => panic!("expected refusal, got {other:?}"),
    }
}

fn verified_evidence(
    orch: &mut Orchestrator,
    claim: &impkeeper_storage::ClaimedTask,
    clock: &FixedClock,
) -> NonZeroU32 {
    let fence = DelegationFence::from_claim(claim).expect("fence");
    let origin = Instant::now();
    let now = || origin;
    let pool = DelegationPool::new(&now);
    let scope = pool
        .root(DelegationBudget {
            tokens: 10,
            seconds: 30,
            micros_eur: 0,
        })
        .expect("root budget");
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
        refs: TaskAuthorityRefs::default(),
    };
    let outcome = scope
        .run_durable(
            orch.database_mut(),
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
                    reference: "ref-1".into(),
                }],
            },
            |_, _, receipt| {
                (receipt.criterion == "tests" && receipt.reference == "ref-1")
                    .then(|| NonZeroU32::new(42).expect("id"))
            },
        )
        .expect("verified delegation");
    assert!(matches!(
        outcome,
        impkeeper_orchestrator::delegation::Resolution::Verified(_)
    ));
    NonZeroU32::new(42).expect("evidence id")
}

#[test]
fn wake_refuses_stagnation_stop_without_mutation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("stagnant.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, &clock);
    let clear = TaskRevalidation::all_clear();

    create_task(&mut orch, "stagnant", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "stagnant", &clock, &redactor);
    let version = task_row(&orch, "stagnant").version;
    orch.record_goal_contract(
        GoalContractDraft {
            project_id: PROJECT,
            task_id: "stagnant",
            expected_task_version: version,
            criteria: &["tests"],
            non_goals: &[],
            write_scope: &["src"],
            token_budget: None,
            cost_budget_micros: None,
            deadline_at: None,
            stagnation_window: Some(2),
        },
        &clock,
        &redactor,
    )
    .expect("goal contract");
    let mut claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    let mut last = None;
    for _ in 0..2 {
        let checkpoint = orch
            .checkpoint(
                PROJECT,
                "stagnant",
                &CheckpointDraft::minimal(2, GOAL, "next step"),
                &clock,
                &redactor,
            )
            .expect("checkpoint");
        claim.task.version = task_row(&orch, "stagnant").version;
        let fence = DelegationFence::from_claim(&claim).expect("fence");
        last = Some(
            orch.record_checkpoint_progress(
                ProgressReportInput {
                    fence,
                    checkpoint_version: checkpoint.version,
                    touched_paths: &["src/lib.rs"],
                    step_tags: &["edit"],
                    tokens_spent: 10,
                    cost_spent_micros: 0,
                    criteria: &[],
                    evidence: &[],
                    artifacts: &[],
                },
                &clock,
                &redactor,
            )
            .expect("progress report"),
        );
    }
    let stop = last
        .and_then(|result| result.stagnation_stop)
        .expect("stagnation stop");
    assert_eq!(stop.ordinal, 1);
    let before = task_row(&orch, "stagnant");
    assert_eq!(before.status, TaskStatus::Blocked);
    assert_eq!(before.wait_reason.as_deref(), Some(STAGNATION_STOP_REASON));

    match wake(&mut orch, "stagnant", Some(&clear), &clock, &redactor) {
        WaitingResume::Refused { task, label } => {
            assert_eq!(label, STAGNATION_STOP_REASON);
            assert_eq!(task, before);
        }
        other => panic!("expected refusal, got {other:?}"),
    }
    assert_eq!(task_row(&orch, "stagnant"), before);
}

#[test]
fn recover_waiting_path_reuses_the_wake_labels() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("recover.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, &clock);

    create_task(&mut orch, "recover-due", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "recover-due", &clock, &redactor);
    wait_task(
        &mut orch,
        "recover-due",
        WaitReason::Quota,
        ResumePolicy::Auto,
        None,
        &clock,
        &redactor,
    );
    create_task(&mut orch, "recover-manual", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "recover-manual", &clock, &redactor);
    wait_task(
        &mut orch,
        "recover-manual",
        WaitReason::Approval,
        ResumePolicy::Manual,
        None,
        &clock,
        &redactor,
    );
    let mut checks = HashMap::new();
    checks.insert("recover-due".to_string(), TaskRevalidation::all_clear());
    checks.insert("recover-manual".to_string(), TaskRevalidation::all_clear());
    let mut receiver = NoopReceiver;
    let report = orch
        .recover(PROJECT, &mut receiver, &checks, None, &clock, &redactor)
        .expect("recover");

    assert!(report.resumed.iter().any(|task| {
        task.task_id == "recover-due"
            && task.status == TaskStatus::Queued
            && task.reason == "waiting_due"
    }));
    assert!(report.blocked.iter().any(|blocked| {
        blocked.task_id == "recover-manual" && blocked.reason == "waiting_approval"
    }));
    assert_eq!(task_row(&orch, "recover-due").status, TaskStatus::Queued);
    assert_eq!(
        task_row(&orch, "recover-manual").status,
        TaskStatus::Waiting
    );
}

#[test]
fn wake_refuses_a_reconciling_task_as_not_waiting() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("reconciling.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, &clock);

    create_task(&mut orch, "reconciling", &clock, &redactor);
    save_goal_checkpoint(&mut orch, "reconciling", &clock, &redactor);
    orch.claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    let idem_key = format!("{PROJECT}:reconciling:attempt1:read_test_report");
    let payload = json!({"project": PROJECT, "report": "report.json"});
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "reconciling",
                idem_key: &idem_key,
                effect_id: &idem_key,
                payload: &payload,
            },
            &clock,
            &redactor,
        )
        .expect("prepare effect");
    orch.database_mut()
        .try_mark_dispatched(&idem_key, &clock, &redactor)
        .expect("dispatch")
        .expect("claimed dispatch");
    orch.database_mut()
        .mark_effect_uncertain(&idem_key, "read_back_unavailable", &clock, &redactor)
        .expect("mark uncertain");
    let before = task_row(&orch, "reconciling");
    assert_eq!(before.status, TaskStatus::Reconciling);

    let clear = TaskRevalidation::all_clear();
    match wake(&mut orch, "reconciling", Some(&clear), &clock, &redactor) {
        WaitingResume::Refused { task, label } => {
            assert_eq!(label, "not_waiting");
            assert_eq!(task, before);
        }
        other => panic!("expected refusal, got {other:?}"),
    }
    assert_eq!(task_row(&orch, "reconciling"), before);
}
