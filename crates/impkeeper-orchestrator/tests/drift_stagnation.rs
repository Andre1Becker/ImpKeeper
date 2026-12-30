use std::cell::Cell;
mod support;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use impkeeper_core::clock::FixedClock;
use impkeeper_core::event::EventType;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::quota::FailureClass;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_orchestrator::{
    CheckpointDraft, ContextHandoverDraft, DriftKind, GoalContractDraft, HandoverDraft,
    Orchestrator, OrchestratorError, ProgressOutcome, ProgressReportInput, ProgressReportResult,
    ProjectPolicy, RotationReason, RotationResource, RouteMode, StepKind, StepOutcomeInput,
    StrategyChangeRequest, TaskRevalidation, ThresholdStage,
};
use impkeeper_storage::{
    ClaimedTask, DRIFT_STOP_REASON, Database, DelegationFence, EffectReceiver, FailoverActionDraft,
    FailoverApplyDraft, FailoverContextBuildDraft, FailoverDecisionDraft, FailoverHandoverDraft,
    JournalState, MAX_DRIFT_FINDINGS, MAX_PROGRESS_REPORTS_PER_ATTEMPT, MIGRATIONS, NewEffect,
    QuotaWaitDraft, ReadBack, ReceiverError, STAGNATION_ESCALATED_REASON, STAGNATION_STOP_REASON,
    StorageError, Transition, WaitRequest,
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

const PROJECT: &str = "project";
const OTHER_PROJECT: &str = "project-b";
const TASK: &str = "task";
const NOW: i64 = 1_767_225_600;
const CANARY: &str = "fixture-drift-canary-wp05";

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

#[derive(Clone, Copy)]
struct Goal {
    criteria: &'static [&'static str],
    non_goals: &'static [&'static str],
    scope: &'static [&'static str],
    token_budget: Option<u64>,
    cost_budget: Option<u64>,
    deadline_at: Option<i64>,
    window: Option<u32>,
}

const GOAL: Goal = Goal {
    criteria: &["crit-a", "crit-b", "crit-c"],
    non_goals: &["refactor-ui", "rewrite-docs"],
    scope: &["src", "tests/unit"],
    token_budget: None,
    cost_budget: None,
    deadline_at: None,
    window: None,
};

#[derive(Clone, Default)]
struct Spec {
    paths: Vec<&'static str>,
    tags: Vec<&'static str>,
    tokens: u64,
    cost: u64,
    criteria: Vec<&'static str>,
    evidence: Vec<&'static str>,
    artifacts: Vec<&'static str>,
}

fn spend(tokens: u64) -> Spec {
    Spec {
        paths: vec!["src/lib.rs"],
        tags: vec!["edit"],
        tokens,
        ..Spec::default()
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    path: PathBuf,
    clock: FixedClock,
    orch: Orchestrator,
    claim: ClaimedTask,
    task: &'static str,
}

fn open_orch(path: &Path, clock: &FixedClock) -> Orchestrator {
    let mut orch = Orchestrator::open(path, clock, &mut DeterministicRandom::new(7))
        .expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn goal_draft<'a>(task: &'a str, version: u32, goal: &'a Goal) -> GoalContractDraft<'a> {
    GoalContractDraft {
        project_id: PROJECT,
        task_id: task,
        expected_task_version: version,
        criteria: goal.criteria,
        non_goals: goal.non_goals,
        write_scope: goal.scope,
        token_budget: goal.token_budget,
        cost_budget_micros: goal.cost_budget,
        deadline_at: goal.deadline_at,
        stagnation_window: goal.window,
    }
}

fn task_version(orch: &Orchestrator, task: &str) -> u32 {
    orch.database()
        .get_task(PROJECT, task)
        .expect("task")
        .version
}

/// Create a task with a checkpoint and (optionally) a goal contract, then
/// claim it.
fn setup_task(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    task: &'static str,
    goal: Option<&Goal>,
    lease_seconds: u32,
) -> ClaimedTask {
    let redactor = Redactor::empty();
    orch.database_mut()
        .create_task(PROJECT, task, clock, &redactor)
        .expect("create task");
    orch.checkpoint(
        PROJECT,
        task,
        &CheckpointDraft::minimal(1, "drift fixture goal", "next step"),
        clock,
        &redactor,
    )
    .expect("checkpoint");
    if let Some(goal) = goal {
        let version = task_version(orch, task);
        orch.record_goal_contract(goal_draft(task, version, goal), clock, &redactor)
            .expect("goal contract");
    }
    orch.claim_next(PROJECT, "worker", lease_seconds, clock, &redactor)
        .expect("claim")
        .expect("claimed task")
}

fn fixture_with(goal: Option<&Goal>, lease_seconds: u32) -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("orchestrator.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&path, &clock);
    let claim = setup_task(&mut orch, &clock, TASK, goal, lease_seconds);
    Fixture {
        _dir: dir,
        path,
        clock,
        orch,
        claim,
        task: TASK,
    }
}

fn fixture(goal: &Goal) -> Fixture {
    fixture_with(Some(goal), 3600)
}

/// Save a fresh checkpoint for the claimed attempt and re-pair the fence with
/// the bumped task version. Returns the checkpoint version.
fn new_checkpoint(fx: &mut Fixture) -> u32 {
    let checkpoint = fx
        .orch
        .checkpoint(
            PROJECT,
            fx.task,
            &CheckpointDraft::minimal(2, "drift fixture goal", "next step"),
            &fx.clock,
            &Redactor::empty(),
        )
        .expect("checkpoint");
    fx.claim.task.version = task_version(&fx.orch, fx.task);
    checkpoint.version
}

fn try_report_at(
    fx: &mut Fixture,
    checkpoint_version: u32,
    spec: &Spec,
    redactor: &Redactor,
) -> Result<ProgressReportResult, OrchestratorError> {
    let fence = DelegationFence::from_claim(&fx.claim).expect("fence");
    fx.orch.record_checkpoint_progress(
        ProgressReportInput {
            fence,
            checkpoint_version,
            touched_paths: &spec.paths,
            step_tags: &spec.tags,
            tokens_spent: spec.tokens,
            cost_spent_micros: spec.cost,
            criteria: &spec.criteria,
            evidence: &spec.evidence,
            artifacts: &spec.artifacts,
        },
        &fx.clock,
        redactor,
    )
}

fn report(fx: &mut Fixture, spec: &Spec) -> ProgressReportResult {
    let checkpoint = new_checkpoint(fx);
    try_report_at(fx, checkpoint, spec, &Redactor::empty()).expect("progress report")
}

fn events(orch: &Orchestrator, task: &str) -> Vec<impkeeper_core::event::EventEnvelope> {
    let impkeeper_storage::ReplayOutcome::Events(page) =
        orch.database().replay(PROJECT, task, None).expect("replay")
    else {
        panic!("unexpected resync");
    };
    page.events
}

fn status_events(orch: &Orchestrator, task: &str, reason: &str) -> Vec<Value> {
    events(orch, task)
        .into_iter()
        .filter(|event| {
            event.event_type == EventType::TaskStatusChanged && event.payload["reason"] == reason
        })
        .map(|event| event.payload)
        .collect()
}

fn reclaim(fx: &mut Fixture, owner: &str) {
    fx.claim = fx
        .orch
        .claim_next(PROJECT, owner, 3600, &fx.clock, &Redactor::empty())
        .expect("claim")
        .expect("claimable");
}

#[test]
fn each_drift_kind_blocks_with_fixed_finding_order_lease_release_and_one_event() {
    // Write scope: a sibling prefix (`src2`) is outside the `src` scope.
    let mut fx = fixture(&GOAL);
    let before = fx.claim.task.version;
    let result = report(
        &mut fx,
        &Spec {
            paths: vec!["src/ok.rs", "src2/escape.rs"],
            ..spend(10)
        },
    );
    assert_eq!(result.report.outcome, ProgressOutcome::DriftDetected);
    assert_eq!(result.report.finding_count, 1);
    assert_eq!(result.report.findings[0].kind, DriftKind::WriteScope);
    assert_eq!(
        result.report.findings[0].subject.as_deref(),
        Some("src2/escape.rs")
    );
    assert!(result.stagnation_stop.is_none());
    let task = fx.orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.wait_reason.as_deref(), Some(DRIFT_STOP_REASON));
    assert_eq!(
        task.version,
        before + 2,
        "checkpoint bump plus one drift bump"
    );
    assert!(
        fx.orch
            .database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none()
    );
    let drift_events = status_events(&fx.orch, TASK, DRIFT_STOP_REASON);
    assert_eq!(drift_events.len(), 1);
    assert_eq!(drift_events[0]["to"], "blocked");
    assert_eq!(drift_events[0]["trigger"], "drift");
    assert_eq!(drift_events[0]["drift_finding_count"], 1);

    // Non-goal step tag.
    let mut fx = fixture(&GOAL);
    let result = report(
        &mut fx,
        &Spec {
            tags: vec!["edit", "refactor-ui"],
            ..spend(1)
        },
    );
    assert_eq!(result.report.findings.len(), 1);
    assert_eq!(result.report.findings[0].kind, DriftKind::NonGoal);
    assert_eq!(
        result.report.findings[0].subject.as_deref(),
        Some("refactor-ui")
    );

    // Cumulative token budget: 60 stays inside, 60 + 50 exceeds 100.
    let mut fx = fixture(&Goal {
        token_budget: Some(100),
        ..GOAL
    });
    let inside = report(&mut fx, &spend(60));
    assert_eq!(inside.report.outcome, ProgressOutcome::None);
    let over = report(&mut fx, &spend(50));
    assert_eq!(over.report.outcome, ProgressOutcome::DriftDetected);
    assert_eq!(over.report.findings[0].kind, DriftKind::TokenBudget);
    assert_eq!(over.report.findings[0].observed, Some(110));
    assert_eq!(over.report.findings[0].limit, Some(100));

    // Cumulative cost budget.
    let mut fx = fixture(&Goal {
        cost_budget: Some(1_000),
        ..GOAL
    });
    let inside = report(
        &mut fx,
        &Spec {
            cost: 1_000,
            ..spend(0)
        },
    );
    assert_eq!(inside.report.outcome, ProgressOutcome::None);
    let over = report(
        &mut fx,
        &Spec {
            cost: 1,
            ..spend(0)
        },
    );
    assert_eq!(over.report.findings[0].kind, DriftKind::CostBudget);
    assert_eq!(over.report.findings[0].observed, Some(1_001));

    // Deadline: a report exactly at the deadline drifts.
    let mut fx = fixture(&Goal {
        deadline_at: Some(NOW + 100),
        ..GOAL
    });
    fx.clock.advance(99);
    assert_eq!(
        report(&mut fx, &spend(0)).report.outcome,
        ProgressOutcome::None
    );
    fx.clock.advance(1);
    let late = report(&mut fx, &spend(0));
    assert_eq!(late.report.findings[0].kind, DriftKind::Deadline);
    assert_eq!(late.report.findings[0].observed, Some(NOW + 100));
    assert_eq!(late.report.findings[0].limit, Some(NOW + 100));

    // All kinds at once are stored in the fixed order.
    let mut fx = fixture(&Goal {
        token_budget: Some(5),
        cost_budget: Some(5),
        deadline_at: Some(NOW),
        ..GOAL
    });
    let all = report(
        &mut fx,
        &Spec {
            paths: vec!["docs/readme.md"],
            tags: vec!["rewrite-docs"],
            tokens: 6,
            cost: 6,
            ..Spec::default()
        },
    );
    let kinds: Vec<DriftKind> = all.report.findings.iter().map(|item| item.kind).collect();
    assert_eq!(
        kinds,
        vec![
            DriftKind::WriteScope,
            DriftKind::NonGoal,
            DriftKind::TokenBudget,
            DriftKind::CostBudget,
            DriftKind::Deadline
        ]
    );
    let positions: Vec<u8> = all
        .report
        .findings
        .iter()
        .map(|item| item.position)
        .collect();
    assert_eq!(positions, vec![0, 1, 2, 3, 4]);
    assert_eq!(
        status_events(&fx.orch, TASK, DRIFT_STOP_REASON)[0]["drift_finding_count"],
        5
    );
    let listed = fx
        .orch
        .list_progress_reports(PROJECT, TASK)
        .expect("reports");
    assert_eq!(listed.last().expect("report").findings, all.report.findings);
}

#[test]
fn in_scope_report_without_findings_changes_nothing() {
    let mut fx = fixture(&GOAL);
    let checkpoint = new_checkpoint(&mut fx);
    let before = fx.orch.database().get_task(PROJECT, TASK).expect("task");
    let events_before = events(&fx.orch, TASK).len();
    let lease_before = fx.orch.database().get_lease(PROJECT, TASK).expect("lease");
    let result = try_report_at(
        &mut fx,
        checkpoint,
        &Spec {
            paths: vec!["src", "src/a/b.rs", "tests/unit/x.rs"],
            tags: vec!["edit", "test"],
            tokens: 10,
            cost: 10,
            criteria: vec!["crit-a"],
            evidence: vec!["ev-1"],
            artifacts: vec!["art-1"],
        },
        &Redactor::empty(),
    )
    .expect("report");
    assert_eq!(result.report.outcome, ProgressOutcome::None);
    assert_eq!(result.report.finding_count, 0);
    assert!(result.report.made_progress);
    assert!(result.report.spending);
    let after = fx.orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(after, before);
    assert_eq!(events(&fx.orch, TASK).len(), events_before);
    assert_eq!(
        fx.orch.database().get_lease(PROJECT, TASK).expect("lease"),
        lease_before
    );
}

#[test]
fn finding_cap_stores_eight_with_the_true_total() {
    let mut fx = fixture(&GOAL);
    let paths: Vec<&'static str> = vec![
        "out/0", "out/1", "out/2", "out/3", "out/4", "out/5", "out/6", "out/7", "out/8", "out/9",
        "out/10",
    ];
    let result = report(
        &mut fx,
        &Spec {
            paths,
            tags: vec!["refactor-ui"],
            ..spend(1)
        },
    );
    assert_eq!(result.report.finding_count, 12);
    assert_eq!(result.report.findings.len(), MAX_DRIFT_FINDINGS);
    assert!(
        result
            .report
            .findings
            .iter()
            .enumerate()
            .all(|(index, item)| item.position as usize == index
                && item.kind == DriftKind::WriteScope)
    );
    assert_eq!(result.report.findings[7].subject.as_deref(), Some("out/7"));
    let reopened = {
        let path = fx.path.clone();
        drop(fx.orch);
        open_orch(&path, &fx.clock)
    };
    let listed = reopened
        .list_progress_reports(PROJECT, TASK)
        .expect("reports");
    assert_eq!(listed[0].finding_count, 12);
    assert_eq!(listed[0].findings.len(), 8);
    assert_eq!(
        status_events(&reopened, TASK, DRIFT_STOP_REASON)[0]["drift_finding_count"],
        12
    );
}

fn snapshot(fx: &Fixture) -> (u32, usize, usize) {
    (
        task_version(&fx.orch, fx.task),
        events(&fx.orch, fx.task).len(),
        fx.orch
            .list_progress_reports(PROJECT, fx.task)
            .expect("reports")
            .len(),
    )
}

#[test]
fn progress_validation_labels_follow_the_recorded_order_without_partial_writes() {
    let redactor = Redactor::empty();
    // Goal contract missing precedes the checkpoint binding.
    let mut no_goal = fixture_with(None, 3600);
    let checkpoint = new_checkpoint(&mut no_goal);
    let before = snapshot(&no_goal);
    let error = try_report_at(&mut no_goal, 99, &spend(1), &redactor).expect_err("no goal");
    assert_eq!(error.label(), "goal_contract_missing");
    let error = try_report_at(&mut no_goal, checkpoint, &spend(1), &redactor).expect_err("no goal");
    assert_eq!(error.label(), "goal_contract_missing");
    assert_eq!(snapshot(&no_goal), before);

    let mut fx = fixture(&GOAL);
    let checkpoint = new_checkpoint(&mut fx);
    let before = snapshot(&fx);

    // Fence first: a stale task version beats every later check.
    let stale_version = fx.claim.task.version;
    fx.claim.task.version = stale_version - 1;
    let error = try_report_at(&mut fx, 99, &spend(1), &redactor).expect_err("stale");
    assert_eq!(error.label(), "version_conflict");
    fx.claim.task.version = stale_version;

    // Checkpoint binding precedes the input shape.
    let bad_shape = Spec {
        paths: vec!["../escape"],
        ..spend(1)
    };
    let error = try_report_at(&mut fx, 99, &bad_shape, &redactor).expect_err("no checkpoint");
    assert_eq!(error.label(), "progress_checkpoint");

    // Input shape precedes criterion membership; membership precedes redaction.
    let shape_and_unknown = Spec {
        paths: vec!["/abs"],
        criteria: vec!["crit-unknown"],
        ..spend(1)
    };
    assert_eq!(
        try_report_at(&mut fx, checkpoint, &shape_and_unknown, &redactor)
            .expect_err("shape")
            .label(),
        "progress_input"
    );
    let canary_redactor = Redactor::new([CANARY]).expect("redactor");
    let unknown_and_canary = Spec {
        criteria: vec!["crit-unknown"],
        evidence: vec![CANARY],
        ..spend(1)
    };
    assert_eq!(
        try_report_at(&mut fx, checkpoint, &unknown_and_canary, &canary_redactor)
            .expect_err("unknown")
            .label(),
        "progress_criterion_unknown"
    );
    let invalid_inputs: Vec<Spec> = vec![
        Spec {
            paths: vec!["a//b"],
            ..spend(1)
        },
        Spec {
            paths: vec!["src/./x"],
            ..spend(1)
        },
        Spec {
            paths: vec!["src/x", "src/x"],
            ..spend(1)
        },
        Spec {
            tags: vec!["bad tag"],
            ..spend(1)
        },
        Spec {
            evidence: vec!["ev", "ev"],
            ..spend(1)
        },
        Spec {
            artifacts: vec![""],
            ..spend(1)
        },
        Spec {
            tokens: u64::MAX,
            ..spend(1)
        },
        Spec {
            cost: u64::MAX,
            ..spend(1)
        },
        Spec {
            tags: vec![
                "t0", "t1", "t2", "t3", "t4", "t5", "t6", "t7", "t8", "t9", "t10", "t11", "t12",
                "t13", "t14", "t15", "t16", "t17", "t18", "t19", "t20", "t21", "t22", "t23", "t24",
                "t25", "t26", "t27", "t28", "t29", "t30", "t31", "t32",
            ],
            ..spend(1)
        },
    ];
    for spec in &invalid_inputs {
        assert_eq!(
            try_report_at(&mut fx, checkpoint, spec, &redactor)
                .expect_err("invalid input")
                .label(),
            "progress_input"
        );
    }
    let long_token = "x".repeat(129);
    let long_tag: &'static str = Box::leak(long_token.into_boxed_str());
    assert_eq!(
        try_report_at(
            &mut fx,
            checkpoint,
            &Spec {
                tags: vec![long_tag],
                ..spend(1)
            },
            &redactor
        )
        .expect_err("long tag")
        .label(),
        "progress_input"
    );
    for spec in [
        Spec {
            evidence: vec![CANARY],
            ..spend(1)
        },
        Spec {
            paths: vec!["src/fixture-drift-canary-wp05"],
            ..spend(1)
        },
        Spec {
            tags: vec![CANARY],
            ..spend(1)
        },
    ] {
        assert_eq!(
            try_report_at(&mut fx, checkpoint, &spec, &canary_redactor)
                .expect_err("redaction")
                .label(),
            "drift_redaction"
        );
    }
    assert_eq!(snapshot(&fx), before);

    // Duplicate report precedes the input shape.
    try_report_at(&mut fx, checkpoint, &spend(0), &redactor).expect("first report");
    let after_first = snapshot(&fx);
    assert_eq!(
        try_report_at(&mut fx, checkpoint, &bad_shape, &redactor)
            .expect_err("duplicate")
            .label(),
        "progress_report_exists"
    );
    assert_eq!(snapshot(&fx), after_first);

    // Expired lease fails the fence.
    let mut expired = fixture_with(Some(&GOAL), 30);
    let checkpoint = new_checkpoint(&mut expired);
    expired.clock.advance(31);
    assert_eq!(
        try_report_at(&mut expired, checkpoint, &spend(1), &redactor)
            .expect_err("expired")
            .label(),
        "lease_expired"
    );
    assert!(
        expired
            .orch
            .list_progress_reports(PROJECT, TASK)
            .expect("reports")
            .is_empty()
    );
}

#[test]
fn per_attempt_report_limit_rejects_the_sixty_fifth_report() {
    let mut fx = fixture(&GOAL);
    for _ in 0..MAX_PROGRESS_REPORTS_PER_ATTEMPT {
        let result = report(&mut fx, &spend(0));
        assert_eq!(result.report.outcome, ProgressOutcome::None);
    }
    let checkpoint = new_checkpoint(&mut fx);
    let before = snapshot(&fx);
    assert_eq!(
        try_report_at(
            &mut fx,
            checkpoint,
            &Spec {
                paths: vec!["../bad"],
                ..spend(0)
            },
            &Redactor::empty()
        )
        .expect_err("limit")
        .label(),
        "progress_record_limit"
    );
    assert_eq!(snapshot(&fx), before);
    assert_eq!(before.2, MAX_PROGRESS_REPORTS_PER_ATTEMPT);
}

#[test]
fn goal_contract_validation_labels_and_versioning() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("goal.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);
    orch.database_mut()
        .create_task(PROJECT, TASK, &clock, &redactor)
        .expect("task");
    let version = task_version(&orch, TASK);
    let events_before = events(&orch, TASK).len();
    let many: Vec<&str> = (0..33)
        .map(|index| &*Box::leak(format!("c{index}").into_boxed_str()))
        .collect();
    let long_path: &str = Box::leak(format!("src/{}", "p".repeat(253)).into_boxed_str());
    let long_token: &str = Box::leak("t".repeat(129).into_boxed_str());
    let long_tokens = [long_token];
    let long_paths = [long_path];
    let cases: Vec<(GoalContractDraft<'_>, &str)> = vec![
        (
            GoalContractDraft {
                expected_task_version: version + 1,
                criteria: &[],
                ..goal_draft(TASK, version, &GOAL)
            },
            "version_conflict",
        ),
        (
            GoalContractDraft {
                criteria: &[],
                non_goals: &["bad token"],
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_criteria",
        ),
        (
            GoalContractDraft {
                criteria: &many,
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_criteria",
        ),
        (
            GoalContractDraft {
                criteria: &["a", "a"],
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_criteria",
        ),
        (
            GoalContractDraft {
                criteria: &long_tokens,
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_criteria",
        ),
        (
            GoalContractDraft {
                non_goals: &["bad token"],
                write_scope: &[],
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_non_goals",
        ),
        (
            GoalContractDraft {
                non_goals: &many,
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_non_goals",
        ),
        (
            GoalContractDraft {
                write_scope: &[],
                token_budget: Some(0),
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_scope",
        ),
        (
            GoalContractDraft {
                write_scope: &["/abs"],
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_scope",
        ),
        (
            GoalContractDraft {
                write_scope: &["src/../etc"],
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_scope",
        ),
        (
            GoalContractDraft {
                write_scope: &["src/"],
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_scope",
        ),
        (
            GoalContractDraft {
                write_scope: &long_paths,
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_scope",
        ),
        (
            GoalContractDraft {
                token_budget: Some(0),
                stagnation_window: Some(1),
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_budget",
        ),
        (
            GoalContractDraft {
                cost_budget_micros: Some(0),
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_budget",
        ),
        (
            GoalContractDraft {
                token_budget: Some(u64::MAX),
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_budget",
        ),
        (
            GoalContractDraft {
                deadline_at: Some(0),
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_budget",
        ),
        (
            GoalContractDraft {
                stagnation_window: Some(1),
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_window",
        ),
        (
            GoalContractDraft {
                stagnation_window: Some(17),
                ..goal_draft(TASK, version, &GOAL)
            },
            "goal_contract_window",
        ),
    ];
    for (draft, expected) in cases {
        let error = orch
            .record_goal_contract(draft, &clock, &redactor)
            .expect_err("invalid goal");
        assert_eq!(error.label(), expected);
    }
    // The canary path is shape-valid; only the redactor change rejects it.
    let canary_redactor = Redactor::new([CANARY]).expect("redactor");
    for draft in [
        GoalContractDraft {
            criteria: &[CANARY],
            ..goal_draft(TASK, version, &GOAL)
        },
        GoalContractDraft {
            write_scope: &["src/fixture-drift-canary-wp05"],
            ..goal_draft(TASK, version, &GOAL)
        },
    ] {
        assert_eq!(
            orch.record_goal_contract(draft, &clock, &canary_redactor)
                .expect_err("redaction")
                .label(),
            "goal_contract_redaction"
        );
    }
    assert_eq!(task_version(&orch, TASK), version);
    assert_eq!(events(&orch, TASK).len(), events_before);
    assert!(
        orch.list_goal_contracts(PROJECT, TASK)
            .expect("goals")
            .is_empty()
    );
    assert_eq!(
        orch.record_goal_contract(
            GoalContractDraft {
                project_id: OTHER_PROJECT,
                ..goal_draft(TASK, version, &GOAL)
            },
            &clock,
            &redactor
        )
        .expect_err("cross project")
        .label(),
        "project_mismatch"
    );

    let first = orch
        .record_goal_contract(goal_draft(TASK, version, &GOAL), &clock, &redactor)
        .expect("goal v1");
    assert_eq!(first.goal_version, 1);
    assert_eq!(first.stagnation_window, 3);
    let second = orch
        .record_goal_contract(
            GoalContractDraft {
                write_scope: &["docs"],
                token_budget: Some(500),
                deadline_at: Some(NOW + 10),
                stagnation_window: Some(5),
                ..goal_draft(TASK, version + 1, &GOAL)
            },
            &clock,
            &redactor,
        )
        .expect("goal v2");
    assert_eq!(second.goal_version, 2);
    assert_eq!(task_version(&orch, TASK), version + 2);
    let goals = orch.list_goal_contracts(PROJECT, TASK).expect("goals");
    assert_eq!(goals, vec![first, second]);
    let goal_events: Vec<_> = events(&orch, TASK)
        .into_iter()
        .filter(|event| event.event_type == EventType::TaskGoalRecorded)
        .collect();
    assert_eq!(goal_events.len(), 2);
    assert_eq!(goal_events[1].payload["goal_version"], 2);
    assert_eq!(goal_events[1].payload["write_scope_count"], 1);
    assert_eq!(goal_events[1].payload["token_budget"], true);
    assert_eq!(goal_events[1].payload["stagnation_window"], 5);
    assert_eq!(
        "task_goal_recorded".parse::<EventType>().expect("event"),
        EventType::TaskGoalRecorded
    );
    assert_eq!(EventType::TaskGoalRecorded.as_str(), "task_goal_recorded");

    // Reopen and replay reproduce the goal events and contracts.
    drop(orch);
    let mut orch = open_orch(&path, &clock);
    assert_eq!(
        orch.list_goal_contracts(PROJECT, TASK)
            .expect("goals")
            .len(),
        2
    );
    assert_eq!(
        events(&orch, TASK)
            .iter()
            .filter(|event| event.event_type == EventType::TaskGoalRecorded)
            .count(),
        2
    );
    // Terminal tasks refuse new goal versions.
    let current = task_version(&orch, TASK);
    orch.cancel(PROJECT, TASK, current, &clock, &redactor)
        .expect("cancel");
    assert_eq!(
        orch.record_goal_contract(goal_draft(TASK, current + 1, &GOAL), &clock, &redactor)
            .expect_err("terminal")
            .label(),
        "invalid_transition"
    );
}

#[test]
fn default_window_stops_then_requires_strategy_change_then_escalates_to_pause() {
    let mut fx = fixture(&GOAL);
    let redactor = Redactor::empty();
    assert!(report(&mut fx, &spend(10)).stagnation_stop.is_none());
    assert!(report(&mut fx, &spend(10)).stagnation_stop.is_none());
    let third = report(&mut fx, &spend(10));
    let stop = third.stagnation_stop.expect("first stop");
    assert_eq!(stop.ordinal, 1);
    assert_eq!(stop.window, 3);
    assert_eq!(stop.report_seq, 3);
    assert_eq!(stop.outcome, ProgressOutcome::StagnationDetected);
    assert_eq!(stop.strategy_version_at_stop, 0);
    assert_eq!(third.report.outcome, ProgressOutcome::StagnationDetected);
    let blocked = fx.orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(blocked.status, TaskStatus::Blocked);
    assert_eq!(blocked.wait_reason.as_deref(), Some(STAGNATION_STOP_REASON));
    assert!(
        fx.orch
            .database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none()
    );
    let stop_events = status_events(&fx.orch, TASK, STAGNATION_STOP_REASON);
    assert_eq!(stop_events.len(), 1);
    assert_eq!(stop_events[0]["trigger"], "stagnation");
    assert_eq!(stop_events[0]["stagnation_ordinal"], 1);

    let plain = fx
        .orch
        .resume(PROJECT, TASK, blocked.version, &fx.clock, &redactor)
        .expect_err("plain resume");
    assert_eq!(plain.label(), "stagnation_strategy_required");
    assert_eq!(
        fx.orch.database().get_task(PROJECT, TASK).expect("task"),
        blocked
    );
    let change = fx
        .orch
        .record_strategy_change(
            StrategyChangeRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: blocked.version,
                attempt: 1,
                strategy: "smaller-steps",
                note: "split the work",
            },
            &fx.clock,
            &redactor,
        )
        .expect("strategy change for a stagnation stop");
    assert_eq!(change.version, 1);
    let resumed = fx
        .orch
        .resume(PROJECT, TASK, blocked.version + 1, &fx.clock, &redactor)
        .expect("resume after strategy change");
    assert_eq!(resumed.status, TaskStatus::Queued);
    reclaim(&mut fx, "worker-2");
    assert_eq!(fx.claim.task.attempt, 1);

    // The next window counts only reports after the stop.
    assert!(report(&mut fx, &spend(10)).stagnation_stop.is_none());
    assert!(report(&mut fx, &spend(10)).stagnation_stop.is_none());
    let second = report(&mut fx, &spend(10))
        .stagnation_stop
        .expect("second stop");
    assert_eq!(second.ordinal, 2);
    assert_eq!(second.outcome, ProgressOutcome::StagnationEscalated);
    assert_eq!(second.strategy_version_at_stop, 1);
    let paused = fx.orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(paused.status, TaskStatus::Paused);
    assert_eq!(
        paused.wait_reason.as_deref(),
        Some(STAGNATION_ESCALATED_REASON)
    );
    assert_eq!(
        status_events(&fx.orch, TASK, STAGNATION_ESCALATED_REASON)[0]["to"],
        "paused"
    );

    for error in [
        fx.orch
            .resume(PROJECT, TASK, paused.version, &fx.clock, &redactor)
            .expect_err("resume refused"),
        fx.orch
            .retry(PROJECT, TASK, paused.version, None, &fx.clock, &redactor)
            .expect_err("retry refused"),
    ] {
        assert_eq!(error.label(), "stagnation_escalation_required");
    }
    // Strategy changes, pause and claims leave the escalated pause intact.
    assert_eq!(
        fx.orch
            .record_strategy_change(
                StrategyChangeRequest {
                    project_id: PROJECT,
                    task_id: TASK,
                    expected_task_version: paused.version,
                    attempt: 1,
                    strategy: "another-plan",
                    note: "not allowed while paused",
                },
                &fx.clock,
                &redactor,
            )
            .expect_err("paused")
            .label(),
        "loop_not_blocked"
    );
    assert_eq!(
        fx.orch
            .database_mut()
            .pause_task(PROJECT, TASK, paused.version, &fx.clock, &redactor)
            .map_err(OrchestratorError::from)
            .expect_err("already paused")
            .label(),
        "invalid_transition"
    );
    assert!(
        fx.orch
            .claim_next(PROJECT, "worker-3", 30, &fx.clock, &redactor)
            .expect("claim")
            .is_none()
    );
    assert_eq!(
        fx.orch.database().get_task(PROJECT, TASK).expect("task"),
        paused
    );
    // Cancel then retry cannot bypass the escalation either.
    let cancelled = fx
        .orch
        .cancel(PROJECT, TASK, paused.version, &fx.clock, &redactor)
        .expect("cancel");
    assert_eq!(
        fx.orch
            .retry(PROJECT, TASK, cancelled.version, None, &fx.clock, &redactor)
            .expect_err("retry after cancel")
            .label(),
        "stagnation_escalation_required"
    );
    let restarted = fx
        .orch
        .restart(
            PROJECT,
            TASK,
            cancelled.version,
            &json!({"strategy": "fresh-start"}),
            &fx.clock,
            &redactor,
        )
        .expect("restart with changed settings");
    assert_eq!(restarted.status, TaskStatus::Queued);
    assert_eq!(restarted.attempt, 2);
    reclaim(&mut fx, "worker-4");
    assert_eq!(fx.claim.task.attempt, 2);
    assert!(report(&mut fx, &spend(10)).stagnation_stop.is_none());
    assert_eq!(
        fx.orch
            .list_stagnation_stops(PROJECT, TASK)
            .expect("stops")
            .len(),
        2
    );
}

#[test]
fn escalated_pause_cannot_be_laundered_by_stop_and_first_stop_permits_retry() {
    // Stopping an escalated pause clears the wait reason, but the guard reads
    // the persisted stop records, so resume and retry stay refused.
    let mut fx = fixture(&Goal {
        window: Some(2),
        ..GOAL
    });
    let redactor = Redactor::empty();
    for _ in 0..2 {
        report(&mut fx, &spend(1));
    }
    let blocked = fx.orch.database().get_task(PROJECT, TASK).expect("task");
    fx.orch
        .record_strategy_change(
            StrategyChangeRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: blocked.version,
                attempt: 1,
                strategy: "plan-b",
                note: "change approach",
            },
            &fx.clock,
            &redactor,
        )
        .expect("strategy");
    fx.orch
        .resume(PROJECT, TASK, blocked.version + 1, &fx.clock, &redactor)
        .expect("resume");
    reclaim(&mut fx, "worker-2");
    for _ in 0..2 {
        report(&mut fx, &spend(1));
    }
    let paused = fx.orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(paused.status, TaskStatus::Paused);
    let handover = |version: u32| HandoverDraft {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: version,
        kind: "provider_change",
        source_provider: "prov-a",
        source_model: "model-a",
        target_provider: "prov-b",
        target_model: "model-b",
        source_session: "session-a",
        target_session: "session-b",
        checkpoint_version: 1,
        context_version: 1,
        target_context_tokens: None,
        actor: "owner",
        note: "switch provider",
    };
    assert_eq!(
        fx.orch
            .handover_task(handover(paused.version), &fx.clock, &redactor)
            .expect_err("handover of an escalated pause")
            .label(),
        "handover_task_state"
    );
    let stopped = fx
        .orch
        .stop(PROJECT, TASK, paused.version, None, &fx.clock, &redactor)
        .expect("stop");
    assert_eq!(stopped.wait_reason, None);
    assert_eq!(
        fx.orch
            .resume(PROJECT, TASK, stopped.version, &fx.clock, &redactor)
            .expect_err("resume after stop")
            .label(),
        "stagnation_escalation_required"
    );
    assert_eq!(
        fx.orch
            .handover_task(handover(stopped.version), &fx.clock, &redactor)
            .expect_err("handover after stop")
            .label(),
        "handover_task_state"
    );
    assert_eq!(
        fx.orch.database().get_task(PROJECT, TASK).expect("task"),
        stopped
    );
    // A first stop allows retry into a fresh attempt; old checkpoints do not
    // bind to the new attempt.
    let mut retry_fx = fixture(&GOAL);
    for _ in 0..3 {
        report(&mut retry_fx, &spend(1));
    }
    let blocked = retry_fx
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task");
    let retried = retry_fx
        .orch
        .retry(
            PROJECT,
            TASK,
            blocked.version,
            None,
            &retry_fx.clock,
            &redactor,
        )
        .expect("first stop permits retry");
    assert_eq!(retried.attempt, 2);
    reclaim(&mut retry_fx, "worker-2");
    assert_eq!(
        try_report_at(&mut retry_fx, 1, &spend(1), &redactor)
            .expect_err("old attempt checkpoint")
            .label(),
        "progress_checkpoint"
    );
    assert!(report(&mut retry_fx, &spend(1)).stagnation_stop.is_none());
}

#[test]
fn strategy_change_recorded_before_the_stop_does_not_count() {
    let mut fx = fixture(&GOAL);
    let redactor = Redactor::empty();
    // Loop stop first, then a strategy change and resume on attempt 1.
    for step in 1..=2 {
        let fence = DelegationFence::from_claim(&fx.claim).expect("fence");
        fx.orch
            .record_step_outcome(
                StepOutcomeInput {
                    fence,
                    kind: StepKind::Failure,
                    fingerprint: "same-failure",
                    step,
                },
                &fx.clock,
                &redactor,
            )
            .expect("outcome");
    }
    let loop_blocked = fx.orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(loop_blocked.wait_reason.as_deref(), Some("loop_detected"));
    let request = |version: u32, strategy: &'static str| StrategyChangeRequest {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: version,
        attempt: 1,
        strategy,
        note: "change approach",
    };
    fx.orch
        .record_strategy_change(
            request(loop_blocked.version, "plan-a"),
            &fx.clock,
            &redactor,
        )
        .expect("loop strategy");
    fx.orch
        .resume(
            PROJECT,
            TASK,
            loop_blocked.version + 1,
            &fx.clock,
            &redactor,
        )
        .expect("loop resume");
    reclaim(&mut fx, "worker-2");
    for _ in 0..3 {
        report(&mut fx, &spend(1));
    }
    let stop = fx.orch.list_stagnation_stops(PROJECT, TASK).expect("stops");
    assert_eq!(stop[0].strategy_version_at_stop, 1);
    let blocked = fx.orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(
        fx.orch
            .resume(PROJECT, TASK, blocked.version, &fx.clock, &redactor)
            .expect_err("old strategy does not count")
            .label(),
        "stagnation_strategy_required"
    );
    let change = fx
        .orch
        .record_strategy_change(request(blocked.version, "plan-b"), &fx.clock, &redactor)
        .expect("new strategy");
    assert_eq!(change.version, 2);
    fx.orch
        .resume(PROJECT, TASK, blocked.version + 1, &fx.clock, &redactor)
        .expect("resume after new strategy");
}

#[test]
fn new_tokens_prevent_the_stop_and_repeated_tokens_do_not_count() {
    let mut fx = fixture(&GOAL);
    let specs = [
        Spec {
            evidence: vec!["ev-1"],
            ..spend(5)
        },
        spend(5),
        Spec {
            criteria: vec!["crit-a"],
            ..spend(5)
        },
        Spec {
            artifacts: vec!["art-1"],
            ..spend(5)
        },
        Spec {
            evidence: vec!["ev-1"],
            ..spend(5)
        },
        Spec {
            criteria: vec!["crit-a"],
            ..spend(5)
        },
    ];
    let mut progress = Vec::new();
    for spec in &specs {
        let result = report(&mut fx, spec);
        assert!(result.stagnation_stop.is_none());
        progress.push(result.report.made_progress);
    }
    assert_eq!(progress, vec![true, false, true, true, false, false]);
    let stop = report(
        &mut fx,
        &Spec {
            artifacts: vec!["art-1"],
            ..spend(5)
        },
    );
    assert!(!stop.report.made_progress);
    let stop = stop.stagnation_stop.expect("repeated tokens stop");
    assert_eq!(stop.report_seq, 7);
}

#[test]
fn configured_windows_of_two_and_five_stop_accordingly() {
    let mut two = fixture(&Goal {
        window: Some(2),
        ..GOAL
    });
    assert!(report(&mut two, &spend(1)).stagnation_stop.is_none());
    let stop = report(&mut two, &spend(1))
        .stagnation_stop
        .expect("window 2 stop");
    assert_eq!(stop.window, 2);
    assert_eq!(stop.report_seq, 2);

    let mut five = fixture(&Goal {
        window: Some(5),
        ..GOAL
    });
    for _ in 0..4 {
        assert!(report(&mut five, &spend(1)).stagnation_stop.is_none());
    }
    let stop = report(&mut five, &spend(1))
        .stagnation_stop
        .expect("window 5 stop");
    assert_eq!(stop.window, 5);
    assert_eq!(stop.report_seq, 5);
}

#[test]
fn zero_spend_reports_and_a_heartbeating_slow_job_never_stop() {
    let mut fx = fixture_with(
        Some(&Goal {
            window: Some(2),
            ..GOAL
        }),
        60,
    );
    let redactor = Redactor::empty();
    for index in 0..20 {
        fx.clock.advance(20);
        let proof = impkeeper_storage::LeaseProof {
            owner: &fx.claim.lease.owner,
            lease_epoch: fx.claim.lease.lease_epoch,
        };
        fx.orch
            .heartbeat(PROJECT, TASK, proof, 60, &fx.clock)
            .expect("heartbeat");
        // Alternate zero-spend and spending reports; no window of two is
        // entirely spending without progress.
        let spec = if index % 2 == 0 { spend(0) } else { spend(7) };
        let result = report(&mut fx, &spec);
        assert_eq!(result.report.outcome, ProgressOutcome::None);
        assert_eq!(
            fx.orch
                .database()
                .get_task(PROJECT, TASK)
                .expect("task")
                .status,
            TaskStatus::Running
        );
    }
    assert!(
        fx.orch
            .list_stagnation_stops(PROJECT, TASK)
            .expect("stops")
            .is_empty()
    );
    // Only zero-spend reports never stop, however many there are.
    let mut zero = fixture(&Goal {
        window: Some(2),
        ..GOAL
    });
    for _ in 0..10 {
        zero.clock.advance(300);
        assert!(report(&mut zero, &spend(0)).stagnation_stop.is_none());
    }
    // After lease expiry recovery reclaims the slow job and it stays claimable.
    fx.clock.advance(61);
    let mut receiver = NoopReceiver;
    let checks = HashMap::from([(TASK.to_string(), TaskRevalidation::all_clear())]);
    let recovered = fx
        .orch
        .recover(PROJECT, &mut receiver, &checks, None, &fx.clock, &redactor)
        .expect("recover");
    assert!(
        recovered
            .resumed
            .iter()
            .any(|entry| entry.task_id == TASK && entry.reason == "stale_lease_reclaimed")
    );
    assert!(
        fx.orch
            .claim_next(PROJECT, "worker-2", 30, &fx.clock, &redactor)
            .expect("claim")
            .is_some()
    );
}

#[test]
fn stops_survive_reopen_and_recovery_reports_persisted_reasons() {
    let mut fx = fixture(&Goal {
        window: Some(2),
        ..GOAL
    });
    let redactor = Redactor::empty();
    // Task 1 drifts.
    report(
        &mut fx,
        &Spec {
            paths: vec!["outside/file"],
            ..spend(1)
        },
    );
    // Task 2 stagnates once.
    fx.claim = setup_task(
        &mut fx.orch,
        &fx.clock,
        "task-stagnant",
        Some(&Goal {
            window: Some(2),
            ..GOAL
        }),
        3600,
    );
    fx.task = "task-stagnant";
    report(&mut fx, &spend(1));
    report(&mut fx, &spend(1));
    // Task 3 stagnates twice and is paused.
    fx.claim = setup_task(
        &mut fx.orch,
        &fx.clock,
        "task-escalated",
        Some(&Goal {
            window: Some(2),
            ..GOAL
        }),
        3600,
    );
    fx.task = "task-escalated";
    report(&mut fx, &spend(1));
    report(&mut fx, &spend(1));
    let blocked = task_version(&fx.orch, "task-escalated");
    fx.orch
        .record_strategy_change(
            StrategyChangeRequest {
                project_id: PROJECT,
                task_id: "task-escalated",
                expected_task_version: blocked,
                attempt: 1,
                strategy: "plan-b",
                note: "try again",
            },
            &fx.clock,
            &redactor,
        )
        .expect("strategy");
    fx.orch
        .resume(PROJECT, "task-escalated", blocked + 1, &fx.clock, &redactor)
        .expect("resume");
    reclaim(&mut fx, "worker-2");
    report(&mut fx, &spend(1));
    report(&mut fx, &spend(1));

    let before: Vec<_> = [TASK, "task-stagnant", "task-escalated"]
        .iter()
        .map(|task| fx.orch.database().get_task(PROJECT, task).expect("task"))
        .collect();
    let path = fx.path.clone();
    drop(fx.orch);
    let mut reopened = open_orch(&path, &fx.clock);
    assert_eq!(
        reopened
            .list_stagnation_stops(PROJECT, "task-escalated")
            .expect("stops")
            .iter()
            .map(|stop| stop.outcome)
            .collect::<Vec<_>>(),
        vec![
            ProgressOutcome::StagnationDetected,
            ProgressOutcome::StagnationEscalated
        ]
    );
    fx.clock.advance(7200);
    let mut receiver = NoopReceiver;
    let checks: HashMap<String, TaskRevalidation> = [TASK, "task-stagnant", "task-escalated"]
        .iter()
        .map(|task| (task.to_string(), TaskRevalidation::all_clear()))
        .collect();
    let recovery = reopened
        .recover(PROJECT, &mut receiver, &checks, None, &fx.clock, &redactor)
        .expect("recover");
    assert!(recovery.resumed.is_empty());
    let reason = |task: &str| {
        recovery
            .blocked
            .iter()
            .find(|entry| entry.task_id == task)
            .map(|entry| (entry.status, entry.reason.clone()))
            .expect("blocked entry")
    };
    assert_eq!(
        reason(TASK),
        (TaskStatus::Blocked, DRIFT_STOP_REASON.to_string())
    );
    assert_eq!(
        reason("task-stagnant"),
        (TaskStatus::Blocked, STAGNATION_STOP_REASON.to_string())
    );
    assert_eq!(
        reason("task-escalated"),
        (TaskStatus::Paused, STAGNATION_ESCALATED_REASON.to_string())
    );
    let after: Vec<_> = [TASK, "task-stagnant", "task-escalated"]
        .iter()
        .map(|task| reopened.database().get_task(PROJECT, task).expect("task"))
        .collect();
    assert_eq!(after, before);
    assert!(
        reopened
            .claim_next(PROJECT, "worker-9", 30, &fx.clock, &redactor)
            .expect("claim")
            .is_none()
    );
    // Drift-blocked tasks resume through the ordinary path.
    let resumed = reopened
        .resume(PROJECT, TASK, before[0].version, &fx.clock, &redactor)
        .expect("drift resume");
    assert_eq!(resumed.status, TaskStatus::Queued);
}

#[test]
fn goal_versions_scope_the_window_and_tasks_and_projects_stay_isolated() {
    let mut fx = fixture(&GOAL);
    let redactor = Redactor::empty();
    report(
        &mut fx,
        &Spec {
            evidence: vec!["ev-shared"],
            ..spend(1)
        },
    );
    report(&mut fx, &spend(1));
    // A new goal version resets the stagnation window and changes the scope.
    let version = task_version(&fx.orch, TASK);
    let v2 = fx
        .orch
        .record_goal_contract(
            GoalContractDraft {
                write_scope: &["lib"],
                ..goal_draft(TASK, version, &GOAL)
            },
            &fx.clock,
            &redactor,
        )
        .expect("goal v2");
    assert_eq!(v2.goal_version, 2);
    let r3 = report(
        &mut fx,
        &Spec {
            paths: vec!["lib/x.rs"],
            ..spend(1)
        },
    );
    assert_eq!(r3.report.goal_version, 2);
    assert!(r3.stagnation_stop.is_none());
    assert!(
        report(
            &mut fx,
            &Spec {
                paths: vec!["lib/x.rs"],
                ..spend(1)
            }
        )
        .stagnation_stop
        .is_none()
    );
    let stop = report(
        &mut fx,
        &Spec {
            paths: vec!["lib/x.rs"],
            evidence: vec!["ev-shared"],
            ..spend(1)
        },
    )
    .stagnation_stop
    .expect("stop on goal v2");
    assert_eq!(stop.goal_version, 2);

    // Task B in the same project names the same token as progress.
    fx.claim = setup_task(&mut fx.orch, &fx.clock, "task-b", Some(&GOAL), 3600);
    fx.task = "task-b";
    let b = report(
        &mut fx,
        &Spec {
            evidence: vec!["ev-shared"],
            ..spend(1)
        },
    );
    assert!(b.report.made_progress);
    assert_eq!(b.report.seq, 1);
    // v1 scope still applies to task B; task A's v2 does not leak.
    let b2 = report(
        &mut fx,
        &Spec {
            paths: vec!["lib/x.rs"],
            ..spend(0)
        },
    );
    assert_eq!(b2.report.outcome, ProgressOutcome::DriftDetected);
    for error in [
        fx.orch
            .list_goal_contracts(OTHER_PROJECT, TASK)
            .expect_err("cross project"),
        fx.orch
            .list_progress_reports(OTHER_PROJECT, TASK)
            .expect_err("cross project"),
        fx.orch
            .list_stagnation_stops(OTHER_PROJECT, TASK)
            .expect_err("cross project"),
    ] {
        assert_eq!(error.label(), "project_mismatch");
    }
    assert_eq!(
        fx.orch
            .list_progress_reports(PROJECT, TASK)
            .expect("a")
            .len(),
        5
    );
    assert_eq!(
        fx.orch
            .list_progress_reports(PROJECT, "task-b")
            .expect("b")
            .len(),
        2
    );
}

#[test]
fn canary_tokens_rejected_by_redaction_never_reach_storage_events_or_listings() {
    let mut fx = fixture(&GOAL);
    let canary_redactor = Redactor::new([CANARY]).expect("redactor");
    let version = task_version(&fx.orch, TASK);
    fx.orch
        .record_goal_contract(
            GoalContractDraft {
                non_goals: &[CANARY],
                ..goal_draft(TASK, version, &GOAL)
            },
            &fx.clock,
            &canary_redactor,
        )
        .expect_err("goal redaction");
    let checkpoint = new_checkpoint(&mut fx);
    for spec in [
        Spec {
            artifacts: vec![CANARY],
            ..spend(1)
        },
        Spec {
            tags: vec![CANARY],
            ..spend(1)
        },
        Spec {
            paths: vec!["src/fixture-drift-canary-wp05"],
            ..spend(1)
        },
    ] {
        assert_eq!(
            try_report_at(&mut fx, checkpoint, &spec, &canary_redactor)
                .expect_err("progress redaction")
                .label(),
            "drift_redaction"
        );
    }
    try_report_at(&mut fx, checkpoint, &spend(1), &canary_redactor).expect("clean report");
    let listings = json!({
        "goals": fx.orch.list_goal_contracts(PROJECT, TASK).expect("goals"),
        "reports": fx.orch.list_progress_reports(PROJECT, TASK).expect("reports"),
        "stops": fx.orch.list_stagnation_stops(PROJECT, TASK).expect("stops"),
        "events": events(&fx.orch, TASK).iter().map(|event| event.payload.clone()).collect::<Vec<_>>(),
    })
    .to_string();
    assert!(!listings.contains(CANARY));
    let path = fx.path.clone();
    drop(fx.orch);
    for file in [
        path.clone(),
        PathBuf::from(format!("{}-wal", path.display())),
    ] {
        if let Ok(bytes) = std::fs::read(&file) {
            assert!(
                !bytes
                    .windows(CANARY.len())
                    .any(|window| window == CANARY.as_bytes()),
                "canary found in {}",
                file.display()
            );
        }
    }
}

#[test]
fn late_sqlite_failures_roll_back_every_drift_and_stagnation_write() {
    // Drift: abort the second finding after the report row and first finding.
    let mut fx = fixture(&GOAL);
    let checkpoint = new_checkpoint(&mut fx);
    let before_task = fx.orch.database().get_task(PROJECT, TASK).expect("task");
    let before_events = events(&fx.orch, TASK).len();
    let raw = Connection::open(&fx.path).expect("raw");
    raw.execute_batch(
        "CREATE TRIGGER late_drift BEFORE INSERT ON drift_findings WHEN NEW.position = 1
         BEGIN
           SELECT CASE
             WHEN (SELECT count(*) FROM drift_findings WHERE seq = NEW.seq) = 1
              AND (SELECT count(*) FROM progress_reports WHERE seq = NEW.seq
                     AND outcome = 'drift_detected') = 1
             THEN RAISE(ABORT, 'late drift refusal')
             ELSE RAISE(ABORT, 'fixture not late')
           END;
         END;",
    )
    .expect("trigger");
    let spec = Spec {
        paths: vec!["out/a", "out/b"],
        ..spend(1)
    };
    let error =
        try_report_at(&mut fx, checkpoint, &spec, &Redactor::empty()).expect_err("late failure");
    assert!(error.to_string().contains("late drift refusal"), "{error}");
    let reopened = {
        let path = fx.path.clone();
        drop(std::mem::replace(&mut fx.orch, open_orch(&path, &fx.clock)));
        &fx.orch
    };
    assert_eq!(
        reopened.database().get_task(PROJECT, TASK).expect("task"),
        before_task
    );
    assert_eq!(events(reopened, TASK).len(), before_events);
    assert!(
        reopened
            .list_progress_reports(PROJECT, TASK)
            .expect("reports")
            .is_empty()
    );
    let findings: i64 = raw
        .query_row("SELECT count(*) FROM drift_findings", [], |row| row.get(0))
        .expect("findings");
    assert_eq!(findings, 0);
    raw.execute_batch("DROP TRIGGER late_drift").expect("drop");
    let ok = try_report_at(&mut fx, checkpoint, &spec, &Redactor::empty()).expect("succeeds");
    assert_eq!(ok.report.finding_count, 2);

    // Stagnation: abort the stop row after the third report was written.
    let mut fx = fixture(&GOAL);
    report(&mut fx, &spend(1));
    report(&mut fx, &spend(1));
    let checkpoint = new_checkpoint(&mut fx);
    let before_task = fx.orch.database().get_task(PROJECT, TASK).expect("task");
    let before_events = events(&fx.orch, TASK).len();
    let raw = Connection::open(&fx.path).expect("raw");
    raw.execute_batch(
        "CREATE TRIGGER late_stop BEFORE INSERT ON stagnation_stops
         BEGIN
           SELECT CASE
             WHEN (SELECT outcome FROM progress_reports WHERE seq = NEW.report_seq)
                  = 'stagnation_detected'
             THEN RAISE(ABORT, 'late stagnation refusal')
             ELSE RAISE(ABORT, 'fixture not late')
           END;
         END;",
    )
    .expect("trigger");
    let error = try_report_at(&mut fx, checkpoint, &spend(1), &Redactor::empty())
        .expect_err("late stop failure");
    assert!(
        error.to_string().contains("late stagnation refusal"),
        "{error}"
    );
    assert_eq!(
        fx.orch.database().get_task(PROJECT, TASK).expect("task"),
        before_task
    );
    assert_eq!(events(&fx.orch, TASK).len(), before_events);
    assert_eq!(
        fx.orch
            .list_progress_reports(PROJECT, TASK)
            .expect("reports")
            .len(),
        2
    );
    assert!(
        fx.orch
            .database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_some()
    );
    raw.execute_batch("DROP TRIGGER late_stop").expect("drop");
    assert!(
        try_report_at(&mut fx, checkpoint, &spend(1), &Redactor::empty())
            .expect("stop succeeds")
            .stagnation_stop
            .is_some()
    );

    // Goal contract: abort the event after the goal row and version bump.
    let mut fx = fixture(&GOAL);
    let version = task_version(&fx.orch, TASK);
    let raw = Connection::open(&fx.path).expect("raw");
    raw.execute_batch(&format!(
        "CREATE TRIGGER late_goal BEFORE INSERT ON events WHEN NEW.type = 'task_goal_recorded'
         BEGIN
           SELECT CASE
             WHEN (SELECT count(*) FROM task_goal_contracts WHERE goal_version = 2) = 1
              AND (SELECT version FROM tasks WHERE task_id = '{TASK}') = {}
             THEN RAISE(ABORT, 'late goal refusal')
             ELSE RAISE(ABORT, 'fixture not late')
           END;
         END;",
        version + 1
    ))
    .expect("trigger");
    let error = fx
        .orch
        .record_goal_contract(
            goal_draft(TASK, version, &GOAL),
            &fx.clock,
            &Redactor::empty(),
        )
        .expect_err("late goal");
    assert!(error.to_string().contains("late goal refusal"), "{error}");
    assert_eq!(task_version(&fx.orch, TASK), version);
    assert_eq!(
        fx.orch
            .list_goal_contracts(PROJECT, TASK)
            .expect("goals")
            .len(),
        1
    );
    raw.execute_batch("DROP TRIGGER late_goal").expect("drop");
}

#[test]
fn schema_thirty_one_fails_closed_then_upgrades_without_backfill() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("legacy.sqlite");
    let raw = Connection::open(&path).expect("raw sqlite");
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .expect("schema table");
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 31) {
        raw.execute_batch(migration.sql).expect("migration");
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            params![migration.version, migration.name],
        )
        .expect("migration row");
    }
    raw.execute(
        "INSERT INTO tasks (task_id, project_id, status, step, version, wait_reason, updated_at, resume_policy, attempt, lease_epoch) VALUES ('task', 'project', 'queued', 0, 1, NULL, 100, 'auto', 1, 0)",
        [],
    )
    .expect("task");
    raw.execute(
        "INSERT INTO task_attempts (attempt_id, project_id, task_id, attempt_number, mode, settings_json, created_at, ended_at) VALUES ('task-a1', 'project', 'task', 1, 'initial', '{}', 100, NULL)",
        [],
    )
    .expect("attempt");
    drop(raw);

    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut db = Database::open(&path).expect("open legacy");
    assert_eq!(db.schema_version().expect("schema"), 31);
    db.save_checkpoint(
        PROJECT,
        TASK,
        1,
        &json!({"legacy": true}),
        &clock,
        &redactor,
    )
    .expect("legacy checkpoint skips the attempt map");
    let claim = support::legacy_claim(
        &mut db,
        &path,
        (PROJECT, TASK),
        "worker",
        30,
        &clock,
        &redactor,
    );
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    let version = claim.task.version;
    let refusals = [
        db.record_goal_contract(goal_draft(TASK, version, &GOAL), &clock, &redactor)
            .expect_err("goal"),
        db.record_checkpoint_progress(
            ProgressReportInput {
                fence,
                checkpoint_version: 1,
                touched_paths: &[],
                step_tags: &[],
                tokens_spent: 1,
                cost_spent_micros: 0,
                criteria: &[],
                evidence: &[],
                artifacts: &[],
            },
            &clock,
            &redactor,
        )
        .expect_err("progress"),
        db.list_goal_contracts(PROJECT, TASK).expect_err("goals"),
        db.list_progress_reports(PROJECT, TASK)
            .expect_err("reports"),
        db.list_stagnation_stops(PROJECT, TASK).expect_err("stops"),
    ];
    for error in refusals {
        assert!(
            matches!(&error, StorageError::InvalidInput(reason) if reason == "drift_schema"),
            "unexpected refusal: {error:?}"
        );
    }
    assert_eq!(db.get_task(PROJECT, TASK).expect("task").version, version);

    // Guards skip cleanly without the new tables, even with stored reasons.
    let blocked = db
        .block_task(
            PROJECT,
            TASK,
            version,
            STAGNATION_STOP_REASON,
            &clock,
            &redactor,
        )
        .expect("legacy block");
    let resumed = db
        .resume_task(PROJECT, TASK, blocked.version, &clock, &redactor)
        .expect("legacy resume skips drift guards");
    assert_eq!(resumed.status, TaskStatus::Queued);
    let blocked_again = db
        .block_task(
            PROJECT,
            TASK,
            resumed.version,
            STAGNATION_ESCALATED_REASON,
            &clock,
            &redactor,
        )
        .expect("legacy block again");
    let retried = db
        .retry_task(
            PROJECT,
            TASK,
            blocked_again.version,
            None,
            &clock,
            &redactor,
        )
        .expect("legacy retry skips drift guards");
    assert_eq!(retried.attempt, 2);

    // A legacy reason is not stop evidence, before or after migration.
    let legacy = db
        .stop_task(PROJECT, TASK, retried.version, &clock, &redactor)
        .unwrap();
    let legacy_conn = Connection::open(&path).unwrap();
    legacy_conn
        .execute(
            "UPDATE tasks SET wait_reason = ?1 WHERE task_id = ?2",
            params![STAGNATION_ESCALATED_REASON, TASK],
        )
        .unwrap();
    assert_eq!(
        handover_refusals(&mut db, legacy.version, &clock),
        ["handover_actor"; 4]
    );
    let applied = db.migrate(&clock).expect("migrate");
    assert_eq!(applied.len(), 20);
    assert_eq!(
        handover_refusals(&mut db, legacy.version, &clock),
        ["handover_actor"; 4]
    );
    assert_eq!(applied[0].version, 32);
    assert_eq!(applied[0].name, "0032_drift_stagnation");
    assert_eq!(db.schema_version().expect("schema"), 51);
    assert!(
        db.list_goal_contracts(PROJECT, TASK)
            .expect("goals")
            .is_empty()
    );
    assert!(
        db.list_progress_reports(PROJECT, TASK)
            .expect("reports")
            .is_empty()
    );
    assert!(
        db.list_stagnation_stops(PROJECT, TASK)
            .expect("stops")
            .is_empty()
    );
    let mapped: i64 = Connection::open(&path)
        .expect("raw")
        .query_row("SELECT count(*) FROM checkpoint_attempts", [], |row| {
            row.get(0)
        })
        .expect("count");
    assert_eq!(mapped, 0, "no checkpoint attempt rows are backfilled");
    let preserved = db.get_task(PROJECT, TASK).expect("task");
    assert_eq!(preserved.status, TaskStatus::Stopped);
    assert_eq!(
        preserved.wait_reason.as_deref(),
        Some(STAGNATION_ESCALATED_REASON)
    );
    assert_eq!(preserved.attempt, 2);
    let resumed = db
        .resume_task(PROJECT, TASK, preserved.version, &clock, &redactor)
        .unwrap();
    assert_eq!(resumed.status, TaskStatus::Queued);
}

#[test]
fn drift_modules_have_no_process_network_sleep_or_wall_clock_surface() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in [
        "crates/impkeeper-storage/src/drift.rs",
        "crates/impkeeper-orchestrator/src/drift.rs",
    ] {
        let source = std::fs::read_to_string(root.join(file)).expect("source");
        for forbidden in [
            "std::process",
            "std::net",
            "thread::sleep",
            "SystemTime",
            "Instant::now",
            "std::fs",
        ] {
            assert!(
                !source.contains(forbidden),
                "{file} contains forbidden surface {forbidden}"
            );
        }
    }
}

#[derive(Default)]
struct CountingReceiver {
    read_backs: Cell<u32>,
    dispatches: u32,
}

impl EffectReceiver for CountingReceiver {
    fn dispatch(&mut self, _: &str, _: &str, _: &str) -> Result<Value, ReceiverError> {
        self.dispatches += 1;
        Ok(json!({"fixture": true}))
    }

    fn read_back(&self, _: &str) -> ReadBack {
        self.read_backs.set(self.read_backs.get() + 1);
        ReadBack::NotApplied
    }
}

fn seed_dispatched(fx: &mut Fixture, key: &str) {
    let redactor = Redactor::empty();
    let db = fx.orch.database_mut();
    db.prepare_effect(
        &NewEffect {
            project_id: PROJECT,
            task_id: TASK,
            idem_key: key,
            effect_id: key,
            payload: &Value::Null,
        },
        &fx.clock,
        &redactor,
    )
    .expect("prepare");
    db.mark_dispatched(key, &fx.clock, &redactor)
        .expect("dispatch state");
}

fn force_status(fx: &Fixture, status: &str, reason: Option<&str>) {
    assert_eq!(Connection::open(&fx.path).expect("raw sqlite").execute(
        "UPDATE tasks SET status = ?1, wait_reason = ?2, next_eligible_at = ?3 WHERE task_id = ?4",
        params![status, reason, NOW, TASK],
    ).expect("simulate stale status metadata"), 1);
}

#[test]
fn first_stop_fences_storage_admission_and_recovery_until_strategy_changes() {
    let mut fx = fixture(&Goal {
        window: Some(2),
        ..GOAL
    });
    let redactor = Redactor::empty();
    seed_dispatched(&mut fx, "effect-a");
    for _ in 0..2 {
        report(&mut fx, &spend(1));
    }
    let blocked = fx.orch.database().get_task(PROJECT, TASK).expect("blocked");
    let before = snapshot(&fx);
    let wait = WaitRequest {
        project_id: PROJECT,
        task_id: TASK,
        expected_version: blocked.version,
        reason: WaitReason::Dependency,
        resume_policy: ResumePolicy::Auto,
        next_eligible_at: Some(NOW),
    };
    let db = fx.orch.database_mut();
    let strategy_required = |error| {
        assert!(
            matches!(error, StorageError::Drift("stagnation_strategy_required")),
            "{error:?}"
        )
    };
    strategy_required(db.mark_waiting(&wait, &fx.clock, &redactor).unwrap_err());
    strategy_required(
        db.wait_for_quota(
            QuotaWaitDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_version: blocked.version,
                reason: WaitReason::Quota,
                resume_policy: ResumePolicy::Auto,
                next_eligible_at: Some(NOW + 1),
                wait_source: "reported_reset",
            },
            &fx.clock,
            &redactor,
        )
        .unwrap_err(),
    );
    for new_status in [
        TaskStatus::Queued,
        TaskStatus::Retrying,
        TaskStatus::Waiting,
        TaskStatus::Running,
    ] {
        strategy_required(
            db.transition_task(
                &Transition {
                    project_id: PROJECT,
                    task_id: TASK,
                    expected_version: blocked.version,
                    new_status,
                    wait_reason: None,
                    step: None,
                    events: vec![],
                },
                &fx.clock,
                &redactor,
            )
            .unwrap_err(),
        );
    }
    assert_eq!(snapshot(&fx), before);
    let checks = HashMap::from([(TASK.to_string(), TaskRevalidation::all_clear())]);
    let mut receiver = CountingReceiver::default();
    for (status, reason) in [
        ("waiting", Some("dependency")),
        ("queued", None),
        ("retrying", None),
    ] {
        force_status(&fx, status, reason);
        let before = fx
            .orch
            .database()
            .get_task(PROJECT, TASK)
            .expect("forced task");
        if status == "waiting" {
            strategy_required(
                fx.orch
                    .database_mut()
                    .requeue_waiting(PROJECT, TASK, before.version, &fx.clock, &redactor)
                    .unwrap_err(),
            );
        }
        strategy_required(
            fx.orch
                .database_mut()
                .recover_task(PROJECT, TASK, &mut receiver, &fx.clock, &redactor)
                .unwrap_err(),
        );
        let recovered = fx
            .orch
            .recover(PROJECT, &mut receiver, &checks, None, &fx.clock, &redactor)
            .expect("recover");
        assert!(recovered.resumed.is_empty());
        assert_eq!(recovered.blocked.len(), 1);
        assert_eq!(recovered.blocked[0].reason, STAGNATION_STOP_REASON);
        assert_eq!(
            fx.orch
                .database()
                .get_task(PROJECT, TASK)
                .expect("unchanged"),
            before
        );
        assert!(
            fx.orch
                .claim_next(PROJECT, "worker", 30, &fx.clock, &redactor)
                .expect("claim")
                .is_none()
        );
        assert_eq!(
            fx.orch.database().get_journal("effect-a").unwrap().state,
            JournalState::Dispatched
        );
        assert_eq!((receiver.read_backs.get(), receiver.dispatches), (0, 0));
    }
    // A fenced FIFO head does not hide another eligible task.
    let other = setup_task(&mut fx.orch, &fx.clock, "other-task", None, 3600);
    assert_eq!(other.task.task_id, "other-task");
    force_status(&fx, "blocked", Some(STAGNATION_STOP_REASON));
    fx.orch
        .record_strategy_change(
            StrategyChangeRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: blocked.version,
                attempt: 1,
                strategy: "plan-b",
                note: "try another approach",
            },
            &fx.clock,
            &redactor,
        )
        .expect("authorize same-attempt resume");
    let resumed = fx
        .orch
        .resume(PROJECT, TASK, blocked.version + 1, &fx.clock, &redactor)
        .expect("resume");
    let waiting = fx
        .orch
        .database_mut()
        .mark_waiting(
            &WaitRequest {
                expected_version: resumed.version,
                ..wait
            },
            &fx.clock,
            &redactor,
        )
        .expect("wait after resolution");
    assert_eq!(waiting.status, TaskStatus::Waiting);
    let recovered = fx
        .orch
        .recover(PROJECT, &mut receiver, &checks, None, &fx.clock, &redactor)
        .expect("authorized recovery");
    assert_eq!(recovered.resumed.len(), 1);
    assert_eq!(recovered.resumed[0].reason, "waiting_due");
    assert_eq!((receiver.read_backs.get(), receiver.dispatches), (1, 1));
    assert_eq!(
        fx.orch.database().get_journal("effect-a").unwrap().state,
        JournalState::Confirmed
    );
    reclaim(&mut fx, "worker-2");
    assert_eq!(fx.claim.task.attempt, 1);
}

#[test]
fn emergency_and_uncertain_journal_take_precedence_without_callbacks() {
    let mut fx = fixture(&Goal {
        window: Some(2),
        ..GOAL
    });
    let redactor = Redactor::empty();
    seed_dispatched(&mut fx, "effect-a");
    seed_dispatched(&mut fx, "effect-z");
    for _ in 0..2 {
        report(&mut fx, &spend(1));
    }
    fx.orch
        .database_mut()
        .mark_effect_uncertain("effect-z", "fixture_uncertain", &fx.clock, &redactor)
        .expect("uncertain");
    force_status(&fx, "waiting", Some("dependency"));
    let checks = HashMap::from([(TASK.to_string(), TaskRevalidation::all_clear())]);
    let mut receiver = CountingReceiver::default();
    assert!(
        matches!(fx.orch.database_mut().recover_task(PROJECT, TASK, &mut receiver, &fx.clock, &redactor).unwrap().as_slice(),
        [impkeeper_storage::RecoveryOutcome::SkippedUncertain { idem_key }] if idem_key == "effect-z")
    );
    let report = fx
        .orch
        .recover(PROJECT, &mut receiver, &checks, None, &fx.clock, &redactor)
        .expect("recover");
    assert_eq!(report.blocked[0].reason, "reconciliation_required");
    assert!(report.resumed.is_empty());
    let task = fx.orch.database().get_task(PROJECT, TASK).unwrap();
    assert_eq!(task.status, TaskStatus::Reconciling);
    assert_eq!(task.next_eligible_at, None);
    fx.orch
        .activate_emergency_stop("owner", None, &fx.clock)
        .unwrap();
    let report = fx
        .orch
        .recover(PROJECT, &mut receiver, &checks, None, &fx.clock, &redactor)
        .expect("halted recovery");
    assert_eq!(report.blocked[0].reason, "emergency_stop_active");
    assert_eq!(
        OrchestratorError::from(
            fx.orch
                .database_mut()
                .recover_task(PROJECT, TASK, &mut receiver, &fx.clock, &redactor)
                .unwrap_err()
        )
        .label(),
        "emergency_stop_active"
    );
    assert_eq!(
        OrchestratorError::from(
            fx.orch
                .database_mut()
                .requeue_waiting(PROJECT, TASK, task.version, &fx.clock, &redactor)
                .unwrap_err()
        )
        .label(),
        "emergency_stop_active"
    );
    assert_eq!((receiver.read_backs.get(), receiver.dispatches), (0, 0));
    assert_eq!(
        fx.orch.database().get_journal("effect-a").unwrap().state,
        JournalState::Dispatched
    );
}

#[test]
fn stale_lease_reclaim_checks_unreleased_emergency_before_stagnation() {
    let mut fx = fixture(&Goal {
        window: Some(2),
        ..GOAL
    });
    let redactor = Redactor::empty();
    for _ in 0..2 {
        report(&mut fx, &spend(1));
    }
    // Simulate stale runnable metadata; the durable stop and missing lease remain.
    force_status(&fx, "running", None);
    assert!(
        fx.orch
            .database()
            .get_lease(PROJECT, TASK)
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        fx.orch
            .database_mut()
            .reclaim_stale_lease(PROJECT, TASK, &fx.clock, &redactor),
        Err(StorageError::Drift("stagnation_strategy_required"))
    ));
    fx.orch
        .activate_emergency_stop("owner", None, &fx.clock)
        .unwrap();
    assert!(matches!(
        fx.orch
            .database_mut()
            .reclaim_stale_lease(PROJECT, TASK, &fx.clock, &redactor),
        Err(StorageError::Emergency("emergency_stop_active"))
    ));
    let released = fx
        .orch
        .release_emergency_stop("owner", 1, &[], None, &fx.clock)
        .unwrap();
    assert!(!released.state.active);
    let task_before = fx.orch.database().get_task(PROJECT, TASK).unwrap();
    let events_before = events(&fx.orch, TASK);
    assert!(matches!(
        fx.orch
            .database_mut()
            .reclaim_stale_lease(PROJECT, TASK, &fx.clock, &redactor),
        Err(StorageError::Emergency("emergency_stop_not_released"))
    ));
    assert_eq!(
        fx.orch.database().get_task(PROJECT, TASK).unwrap(),
        task_before
    );
    assert_eq!(events(&fx.orch, TASK), events_before);
}

#[test]
fn budget_equality_passes_and_overflow_is_explicit_in_both_persisted_findings() {
    let max = i64::MAX as u64;
    let mut fx = fixture(&Goal {
        token_budget: Some(max),
        cost_budget: Some(max),
        ..GOAL
    });
    let equal = report(
        &mut fx,
        &Spec {
            tokens: max,
            cost: max,
            ..Spec::default()
        },
    );
    assert_eq!(equal.report.outcome, ProgressOutcome::None);
    assert!(equal.report.findings.is_empty());
    let over = report(
        &mut fx,
        &Spec {
            tokens: 1,
            cost: 1,
            ..Spec::default()
        },
    );
    assert_eq!(over.report.outcome, ProgressOutcome::DriftDetected);
    assert_eq!(
        over.report
            .findings
            .iter()
            .map(|f| f.kind)
            .collect::<Vec<_>>(),
        [DriftKind::TokenBudget, DriftKind::CostBudget]
    );
    let reopened = open_orch(&fx.path, &fx.clock);
    let persisted = reopened
        .list_progress_reports(PROJECT, TASK)
        .expect("read reports");
    assert_eq!(persisted, vec![equal.report, over.report]);
    for finding in &persisted[1].findings {
        assert_eq!(finding.limit, Some(i64::MAX));
        assert_eq!(finding.observed, None);
        assert!(finding.observed_overflow);
        let encoded = serde_json::to_value(finding).unwrap();
        assert_eq!(encoded["observed_overflow"], true);
        assert_eq!(encoded["observed"], Value::Null);
    }
}

fn handover_refusals(db: &mut Database, version: u32, clock: &FixedClock) -> [&'static str; 4] {
    let redactor = Redactor::empty();
    let standalone = HandoverDraft {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: version,
        kind: "provider_change",
        source_provider: "source",
        source_model: "source-model",
        target_provider: "target",
        target_model: "target-model",
        source_session: "session-a",
        target_session: "session-b",
        checkpoint_version: 1,
        context_version: 1,
        target_context_tokens: Some(100_000),
        actor: "invalid actor",
        note: "fixture",
    };
    let build = FailoverContextBuildDraft {
        rotation_reason: RotationReason::ProviderChange,
        resource: RotationResource {
            tokens_before: 100,
            tokens_after: 40,
        },
        authority_entries: &[],
        semantic_entries: &[],
        loss_notes: &[],
    };
    let combined = ContextHandoverDraft {
        project_id: PROJECT,
        task_id: TASK,
        expected_task_version: version,
        kind: standalone.kind,
        source_provider: standalone.source_provider,
        source_model: standalone.source_model,
        target_provider: standalone.target_provider,
        target_model: standalone.target_model,
        source_session: standalone.source_session,
        target_session: standalone.target_session,
        checkpoint_version: standalone.checkpoint_version,
        target_context_tokens: standalone.target_context_tokens,
        actor: standalone.actor,
        note: standalone.note,
        rotation_reason: build.rotation_reason,
        resource: build.resource,
        authority_entries: &[],
        semantic_entries: &[],
        loss_notes: &[],
    };
    let failover = |build_snapshot| {
        let build = if build_snapshot { Some(build) } else { None };
        FailoverApplyDraft {
            project_id: PROJECT,
            task_id: TASK,
            expected_task_version: version,
            decision: FailoverDecisionDraft {
                project_id: PROJECT,
                task_id: TASK,
                failure_class: FailureClass::Quota,
                route_mode: RouteMode::Automatic,
                policy: ProjectPolicy::Standard,
                selected_provider: Some(standalone.target_provider),
                selected_model: Some(standalone.target_model),
                selected_effort: None,
                threshold_stage: ThresholdStage::Normal,
                paid_fallback_authorized: false,
                paid_fallback_billed: false,
                exclusions: &[],
                note: "fixture",
            },
            action: FailoverActionDraft::Handover(FailoverHandoverDraft {
                source_provider: standalone.source_provider,
                source_model: standalone.source_model,
                target_provider: standalone.target_provider,
                target_model: standalone.target_model,
                source_session: standalone.source_session,
                target_session: standalone.target_session,
                checkpoint_version: standalone.checkpoint_version,
                context_version: if build.is_some() {
                    0
                } else {
                    standalone.context_version
                },
                target_context_tokens: standalone.target_context_tokens,
                actor: standalone.actor,
                note: standalone.note,
                build,
            }),
        }
    };
    let existing = failover(false);
    let built = failover(true);
    [
        db.handover_task(standalone, clock, &redactor).unwrap_err(),
        db.context_handover_task(combined, clock, &redactor)
            .unwrap_err(),
        db.apply_failover(existing, clock, &redactor).unwrap_err(),
        db.apply_failover(built, clock, &redactor).unwrap_err(),
    ]
    .map(|error| OrchestratorError::from(error).label())
}

#[test]
fn all_handover_paths_check_durable_stop_before_bad_envelope_after_version_and_emergency() {
    let mut fx = fixture(&Goal {
        window: Some(2),
        ..GOAL
    });
    let redactor = Redactor::empty();
    for _ in 0..2 {
        report(&mut fx, &spend(1));
    }
    let version = task_version(&fx.orch, TASK);
    fx.orch
        .record_strategy_change(
            StrategyChangeRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: version,
                attempt: 1,
                strategy: "plan-b",
                note: "switch approach",
            },
            &fx.clock,
            &redactor,
        )
        .unwrap();
    fx.orch
        .resume(PROJECT, TASK, version + 1, &fx.clock, &redactor)
        .unwrap();
    reclaim(&mut fx, "worker-2");
    for _ in 0..2 {
        report(&mut fx, &spend(1));
    }
    let version = task_version(&fx.orch, TASK);
    let stopped = fx
        .orch
        .stop(PROJECT, TASK, version, None, &fx.clock, &redactor)
        .unwrap();
    assert_eq!(stopped.status, TaskStatus::Stopped);
    assert_eq!(stopped.wait_reason, None);
    let before = snapshot(&fx);
    let db = fx.orch.database_mut();
    assert_eq!(
        handover_refusals(db, version, &fx.clock),
        ["version_conflict"; 4]
    );
    assert_eq!(
        handover_refusals(db, stopped.version, &fx.clock),
        ["handover_task_state"; 4]
    );
    assert_eq!(snapshot(&fx), before);
    assert!(fx.orch.list_handovers(PROJECT, TASK).unwrap().is_empty());
    assert!(
        fx.orch
            .list_failover_decisions(PROJECT, TASK)
            .unwrap()
            .is_empty()
    );
    fx.orch
        .activate_emergency_stop("owner", None, &fx.clock)
        .unwrap();
    assert_eq!(
        handover_refusals(fx.orch.database_mut(), version, &fx.clock),
        ["emergency_stop_active"; 4]
    );
}

#[test]
fn dedup_uses_reports_older_than_the_listing_cap() {
    let mut fx = fixture(&Goal {
        window: Some(2),
        ..GOAL
    });
    let redactor = Redactor::empty();
    let old = Spec {
        evidence: vec!["old-evidence"],
        ..Spec::default()
    };
    assert!(report(&mut fx, &old).report.made_progress);
    for count in [
        MAX_PROGRESS_REPORTS_PER_ATTEMPT - 1,
        MAX_PROGRESS_REPORTS_PER_ATTEMPT,
        1,
    ] {
        for _ in 0..count {
            report(&mut fx, &Spec::default());
        }
        if count != 1 {
            let version = task_version(&fx.orch, TASK);
            let stopped = fx
                .orch
                .stop(PROJECT, TASK, version, None, &fx.clock, &redactor)
                .unwrap();
            fx.orch
                .restart(
                    PROJECT,
                    TASK,
                    stopped.version,
                    &json!({"fixture_count": count}),
                    &fx.clock,
                    &redactor,
                )
                .unwrap();
            reclaim(&mut fx, "worker-2");
        }
    }
    let listed = fx.orch.list_progress_reports(PROJECT, TASK).unwrap();
    assert_eq!(listed.len(), impkeeper_storage::MAX_DRIFT_LIST);
    assert_eq!(listed[0].seq, 2);
    assert!(listed.iter().all(|report| report.evidence.is_empty()));
    let repeated = Spec { tokens: 1, ..old };
    assert!(!report(&mut fx, &repeated).report.made_progress);
    assert_eq!(
        report(&mut fx, &repeated).report.outcome,
        ProgressOutcome::StagnationDetected
    );
}
