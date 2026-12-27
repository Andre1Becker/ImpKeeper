//! Checkpoint fork (Q275, ADR 0179): schema 38, orchestrator contract 43.

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_orchestrator::{
    CheckpointDraft, ForkRequest, Orchestrator, OrchestratorError, TaskRevalidation,
};
use impkeeper_storage::{NewEffect, StorageError};
use serde_json::json;

const PROJECT: &str = "project-a";
const ORIGIN: &str = "origin";

fn open(path: &std::path::Path, clock: &FixedClock) -> Orchestrator {
    Orchestrator::open(path, clock, &mut DeterministicRandom::new(7)).expect("open")
}

fn seeded(orch: &mut Orchestrator, clock: &FixedClock) -> u32 {
    let redactor = Redactor::empty();
    orch.database_mut()
        .create_task(PROJECT, ORIGIN, clock, &redactor)
        .expect("task");
    let mut draft = CheckpointDraft::minimal(1, "goal", "next");
    draft.pending_approvals = vec!["approval-1".into()];
    orch.checkpoint(PROJECT, ORIGIN, &draft, clock, &redactor)
        .expect("checkpoint")
        .version
}

fn fork<'a>(version: u32, task: &'a str, worktree: &'a str) -> ForkRequest<'a> {
    ForkRequest {
        project_id: PROJECT,
        origin_task_id: ORIGIN,
        checkpoint_version: version,
        new_task_id: task,
        worktree_ref: worktree,
    }
}

fn run(
    orch: &mut Orchestrator,
    request: &ForkRequest<'_>,
) -> Result<impkeeper_storage::TaskFork, OrchestratorError> {
    orch.fork_task(
        request,
        &TaskRevalidation::all_clear(),
        None,
        &FixedClock::new(100),
        &Redactor::empty(),
    )
}

fn label(result: Result<impkeeper_storage::TaskFork, OrchestratorError>) -> &'static str {
    match result.expect_err("refused") {
        OrchestratorError::Storage(StorageError::Fork(label) | StorageError::Emergency(label)) => {
            label
        }
        other => panic!("unexpected error: {other}"),
    }
}

#[test]
fn fork_links_origin_is_idempotent_and_refuses_bad_requests() {
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = FixedClock::new(100);
    let mut orch = open(&dir.path().join("db"), &clock);
    let version = seeded(&mut orch, &clock);
    let origin = orch.database().get_task(PROJECT, ORIGIN).expect("origin");

    let first = run(&mut orch, &fork(version, "fork-1", "worktrees/fork-1")).expect("fork");
    assert_eq!(first.origin_task_id, ORIGIN);
    assert_eq!(first.root_task_id, ORIGIN);
    let again = run(&mut orch, &fork(version, "fork-1", "worktrees/fork-1")).expect("repeat");
    assert_eq!(first, again);
    let db = orch.database();
    assert_eq!(db.get_task(PROJECT, ORIGIN).expect("origin"), origin);
    let history = db
        .list_checkpoint_history(PROJECT, "fork-1")
        .expect("history");
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].state["goal"], "goal");
    assert_eq!(history[0].state["pending_approvals"], json!([]));

    assert!(matches!(
        run(&mut orch, &fork(version, "fork-1", "worktrees/other")),
        Err(OrchestratorError::Storage(
            StorageError::TaskAlreadyExists { .. }
        ))
    ));
    assert_eq!(
        label(run(&mut orch, &fork(version, "fork-2", "worktrees/fork-1"))),
        "fork_worktree_in_use"
    );
    assert_eq!(
        label(run(&mut orch, &fork(99, "fork-2", "worktrees/fork-2"))),
        "fork_checkpoint_unknown"
    );
    let mut foreign = fork(version, "fork-2", "worktrees/fork-2");
    foreign.project_id = "project-b";
    assert!(run(&mut orch, &foreign).is_err());
    assert!(run(&mut orch, &fork(version, "fork-2", "../escape")).is_err());
    let exhausted = TaskRevalidation {
        budget_remaining: Some(0),
        ..TaskRevalidation::all_clear()
    };
    assert!(matches!(
        orch.fork_task(
            &fork(version, "fork-2", "worktrees/fork-2"),
            &exhausted,
            None,
            &clock,
            &Redactor::empty(),
        ),
        Err(OrchestratorError::Authority("budget_exhausted"))
    ));
    assert!(orch.database().get_task(PROJECT, "fork-2").is_err());

    orch.activate_emergency_stop("owner", None, &clock)
        .expect("stop");
    assert_eq!(
        label(run(&mut orch, &fork(version, "fork-2", "worktrees/fork-2"))),
        "emergency_stop_active"
    );
}

#[test]
fn uncertain_effects_block_and_family_effects_are_not_dispatched_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("db");
    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut orch = open(&path, &clock);
    let version = seeded(&mut orch, &clock);
    let payload = json!({"target": "x"});
    let effect = |task: &'static str, key: &'static str| NewEffect {
        project_id: PROJECT,
        task_id: task,
        idem_key: key,
        effect_id: key,
        payload: &payload,
    };
    let db = orch.database_mut();
    db.prepare_effect(&effect(ORIGIN, "k1"), &clock, &redactor)
        .expect("prepare");
    db.try_mark_dispatched("k1", &clock, &redactor)
        .expect("dispatch");
    let request = fork(version, "fork-1", "worktrees/fork-1");
    assert_eq!(label(run(&mut orch, &request)), "fork_effect_uncertain");
    assert!(orch.database().get_task(PROJECT, "fork-1").is_err());

    orch.database_mut()
        .confirm_effect("k1", &json!({"ok": true}), &clock, &redactor)
        .expect("reconciled");
    run(&mut orch, &request).expect("fork after reconciliation");
    drop(orch);

    let mut orch = open(&path, &clock);
    let refused = orch
        .database_mut()
        .prepare_effect(&effect("fork-1", "k2"), &clock, &redactor);
    assert!(matches!(
        refused,
        Err(StorageError::Fork("fork_effect_already_executed"))
    ));
    assert_eq!(
        orch.database()
            .fork_family_receipt(PROJECT, "fork-1", &payload)
            .expect("receipt"),
        Some(json!({"ok": true}))
    );
}

#[test]
fn late_failure_leaves_no_partial_task() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("db");
    let clock = FixedClock::new(100);
    let mut orch = open(&path, &clock);
    let version = seeded(&mut orch, &clock);
    rusqlite::Connection::open(&path)
        .expect("raw")
        .execute_batch(
            "CREATE TRIGGER fail_fork BEFORE INSERT ON checkpoint_history
             WHEN NEW.task_id = 'fork-1' BEGIN SELECT RAISE(ABORT, 'injected'); END;",
        )
        .expect("trigger");
    assert!(run(&mut orch, &fork(version, "fork-1", "worktrees/fork-1")).is_err());
    assert!(orch.database().get_task(PROJECT, "fork-1").is_err());
    assert_eq!(
        orch.database().task_fork(PROJECT, "fork-1").expect("link"),
        None
    );
}
