use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::ValueEnum;
use serde_json::{Value, json};
use synapbench_core::ORCHESTRATOR_CONTRACT_VERSION;
use synapbench_core::clock::FixedClock;
use synapbench_core::event::{EventType, NewEvent};
use synapbench_core::ids::DeterministicRandom;
use synapbench_core::redaction::Redactor;
use synapbench_core::task::{ResumePolicy, TaskStatus, WaitReason};
use synapbench_orchestrator::{
    CheckpointDraft, FinishRequest, Orchestrator, OrchestratorError, TaskRevalidation,
};
use synapbench_storage::{
    EffectReceiver, FinishOutcome, LeaseProof, NewEffect, ReadBackMode, ReplayOutcome,
    SqliteEffectReceiver, Transition, WaitRequest,
};

const PROJECT: &str = "project-a";
const NOW: i64 = 1_767_225_600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Scenario {
    QueueLeases,
    RestartNoDuplicate,
    CrashWorker,
    ControlsRecovery,
    AuthorityBlocks,
    JournalRecovery,
}

pub fn run(
    scenario: Scenario,
    db: Option<PathBuf>,
    receiver_db: Option<PathBuf>,
) -> Result<Value, Box<dyn std::error::Error>> {
    if scenario == Scenario::CrashWorker {
        let db = db.ok_or("crash-worker requires --db")?;
        let receiver = receiver_db.ok_or("crash-worker requires --receiver-db")?;
        return crash_worker(&db, &receiver);
    }
    if db.is_some() || receiver_db.is_some() {
        return Err("--db and --receiver-db are only valid for crash-worker".into());
    }
    match scenario {
        Scenario::QueueLeases => queue_leases(),
        Scenario::RestartNoDuplicate => restart_no_duplicate(),
        Scenario::CrashWorker => unreachable!("handled above"),
        Scenario::ControlsRecovery => controls_recovery(),
        Scenario::AuthorityBlocks => authority_blocks(),
        Scenario::JournalRecovery => journal_recovery(),
    }
}

fn new_orchestrator(
    path: &Path,
    clock: &FixedClock,
) -> Result<Orchestrator, Box<dyn std::error::Error>> {
    let mut random = DeterministicRandom::new(7);
    Ok(Orchestrator::open(path, clock, &mut random)?)
}

fn error_label<T>(result: Result<T, OrchestratorError>) -> String {
    match result {
        Ok(_) => "ok".to_string(),
        Err(error) => error.label().to_string(),
    }
}

fn queue_leases() -> Result<Value, Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let db_path = dir.path().join("orchestrator.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = new_orchestrator(&db_path, &clock)?;
    orch.database_mut()
        .create_task(PROJECT, "task-a", &clock, &redactor)?;
    orch.database_mut()
        .create_task(PROJECT, "task-b", &clock, &redactor)?;

    let first = orch
        .claim_next(PROJECT, "worker-1", 60, &clock, &redactor)?
        .ok_or("first claim missing")?;
    let second = orch
        .claim_next(PROJECT, "worker-1", 60, &clock, &redactor)?
        .ok_or("second claim missing")?;
    let third = orch.claim_next(PROJECT, "worker-1", 60, &clock, &redactor)?;

    // Active status without a lease row must fail heartbeat with lease_not_found.
    orch.database_mut()
        .create_task(PROJECT, "task-c", &clock, &redactor)?;
    orch.database_mut().transition_task(
        &Transition {
            project_id: PROJECT,
            task_id: "task-c",
            expected_version: 1,
            new_status: TaskStatus::Running,
            wait_reason: None,
            step: None,
            events: vec![NewEvent::new(
                EventType::TaskStatusChanged,
                json!({"from": "queued", "to": "running", "reason": "fixture_no_lease"}),
            )],
        },
        &clock,
        &redactor,
    )?;
    let lease_not_found = error_label(orch.heartbeat(
        PROJECT,
        "task-c",
        LeaseProof {
            owner: "worker-1",
            lease_epoch: 1,
        },
        60,
        &clock,
    ));

    clock.advance(30);
    let renewed = orch.heartbeat(
        PROJECT,
        &first.task.task_id,
        LeaseProof {
            owner: "worker-1",
            lease_epoch: first.lease.lease_epoch,
        },
        60,
        &clock,
    )?;
    let stale_owner = error_label(orch.heartbeat(
        PROJECT,
        &first.task.task_id,
        LeaseProof {
            owner: "worker-x",
            lease_epoch: first.lease.lease_epoch,
        },
        60,
        &clock,
    ));
    let wrong_epoch = error_label(orch.heartbeat(
        PROJECT,
        &first.task.task_id,
        LeaseProof {
            owner: "worker-1",
            lease_epoch: first.lease.lease_epoch + 1,
        },
        60,
        &clock,
    ));
    clock.advance(70);
    let expired = error_label(orch.heartbeat(
        PROJECT,
        &second.task.task_id,
        LeaseProof {
            owner: "worker-1",
            lease_epoch: second.lease.lease_epoch,
        },
        60,
        &clock,
    ));
    let leases = orch.database().get_lease(PROJECT, &first.task.task_id)?;

    Ok(json!({
        "claim_order": [first.task.task_id, second.task.task_id],
        "third_claim_none": third.is_none(),
        "first_epoch": first.lease.lease_epoch,
        "second_epoch": second.lease.lease_epoch,
        "heartbeat_expires_at": renewed.expires_at,
        "expected_heartbeat_expires_at": NOW + 90,
        "stale_owner": stale_owner,
        "wrong_epoch": wrong_epoch,
        "expired": expired,
        "lease_epoch_after_heartbeat": leases.map(|lease| lease.lease_epoch),
        "lease_not_found": lease_not_found,
        "contract_version": ORCHESTRATOR_CONTRACT_VERSION
    }))
}

fn crash_worker(db_path: &Path, receiver_path: &Path) -> Result<Value, Box<dyn std::error::Error>> {
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = new_orchestrator(db_path, &clock)?;
    orch.database_mut()
        .create_task(PROJECT, "task-1", &clock, &redactor)?;
    let claim = orch
        .claim_next(PROJECT, "worker-1", 30, &clock, &redactor)?
        .ok_or("claim missing")?;
    orch.checkpoint(
        PROJECT,
        "task-1",
        &CheckpointDraft::minimal(1, "apply fixture effect once", "confirm effect"),
        &clock,
        &redactor,
    )?;
    let payload = json!({"action": "fixture-effect"});
    orch.database_mut().prepare_effect(
        &NewEffect {
            project_id: PROJECT,
            task_id: "task-1",
            idem_key: "idem-1",
            effect_id: "effect-1",
            payload: &payload,
        },
        &clock,
        &redactor,
    )?;
    orch.database_mut()
        .mark_dispatched("idem-1", &clock, &redactor)?;
    let mut receiver = SqliteEffectReceiver::open(receiver_path, ReadBackMode::Authoritative)?;
    let payload_json = serde_json::to_string(&payload)?;
    let _receipt = receiver.dispatch("idem-1", "effect-1", &payload_json)?;
    let _ = claim;
    // Simulate a hard crash after the remote effect succeeded but before local
    // confirmation; the lease stays behind and expires.
    std::process::exit(86);
}

fn event_summary(
    orch: &Orchestrator,
    project: &str,
    task: &str,
) -> Result<(usize, Vec<String>), Box<dyn std::error::Error>> {
    let events = match orch.database().replay(project, task, None)? {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => return Err("unexpected resync".into()),
    };
    let labels = events
        .iter()
        .map(|event| match event.event_type {
            EventType::TaskCreated => "task_created".to_string(),
            EventType::CheckpointSaved => "checkpoint_saved".to_string(),
            EventType::TaskStatusChanged => {
                let reason = event
                    .payload
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                format!("task_status_changed:{reason}")
            }
            other => other.as_str().to_string(),
        })
        .collect::<Vec<_>>();
    Ok((events.len(), labels))
}

fn restart_no_duplicate() -> Result<Value, Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let db_path = dir.path().join("orchestrator.sqlite");
    let receiver_path = dir.path().join("receiver.sqlite");
    let exe = std::env::current_exe()?;
    let status = Command::new(exe)
        .args([
            "orchestrator-fixture",
            "--scenario",
            "crash-worker",
            "--db",
            db_path.to_str().ok_or("db path")?,
            "--receiver-db",
            receiver_path.to_str().ok_or("receiver path")?,
        ])
        .status()?;
    if status.code() != Some(86) {
        return Err(format!("crash worker exited with {:?}", status.code()).into());
    }

    let clock = FixedClock::new(NOW + 31);
    let redactor = Redactor::empty();
    let mut orch = new_orchestrator(&db_path, &clock)?;
    let task_after_crash = orch.database().get_task(PROJECT, "task-1")?;
    let journal_after_crash = orch.database().get_journal("idem-1")?;

    let mut receiver = SqliteEffectReceiver::open(&receiver_path, ReadBackMode::Authoritative)?;
    let applied_after_crash = receiver.applied_count("idem-1")?;

    let mut checks = HashMap::new();
    let mut revalidation = TaskRevalidation::all_clear();
    revalidation.deadline_unix = Some(NOW + 3600);
    revalidation.budget_remaining = Some(50);
    checks.insert("task-1".to_string(), revalidation);
    let report = orch.recover(PROJECT, &mut receiver, &checks, &clock, &redactor)?;
    let recovery_dispatch_calls = receiver.dispatch_calls();
    let recovery_read_back_calls = receiver.read_back_calls();
    let journal_after_recovery = orch.database().get_journal("idem-1")?;

    let claim = orch
        .claim_next(PROJECT, "worker-2", 30, &clock, &redactor)?
        .ok_or("re-claim missing")?;
    let mut draft = CheckpointDraft::minimal(2, "resume after crash", "complete task");
    draft
        .progress
        .push("effect reconciled without replay".to_string());
    draft.external_effects.push("idem-1".to_string());
    orch.checkpoint(PROJECT, "task-1", &draft, &clock, &redactor)?;
    let before_finish = orch.database().get_task(PROJECT, "task-1")?;
    let completed = orch.finish(
        &FinishRequest {
            project_id: PROJECT,
            task_id: "task-1",
            expected_version: before_finish.version,
            proof: LeaseProof {
                owner: "worker-2",
                lease_epoch: claim.lease.lease_epoch,
            },
            outcome: FinishOutcome::Completed,
        },
        &clock,
        &redactor,
    )?;
    let final_applied = receiver.applied_count("idem-1")?;
    let history = orch.database().list_checkpoint_history(PROJECT, "task-1")?;
    let final_attempts = orch.database().list_attempts(PROJECT, "task-1")?;
    let final_attempt_ended = final_attempts
        .last()
        .and_then(|attempt| attempt.ended_at)
        .is_some();
    let (event_count, event_labels) = event_summary(&orch, PROJECT, "task-1")?;
    let baseline = uninterrupted_baseline()?;

    Ok(json!({
        "crash_exit_code": 86,
        "status_after_crash": task_after_crash.status.as_str(),
        "journal_after_crash": journal_after_crash.state.as_str(),
        "applied_after_crash": applied_after_crash,
        "recovery_resumed": report.resumed,
        "recovery_blocked": report.blocked,
        "recovery_terminal_skipped": report.terminal_skipped,
        "journal_after_recovery": journal_after_recovery.state.as_str(),
        "recovery_dispatch_calls": recovery_dispatch_calls,
        "recovery_read_back_calls": recovery_read_back_calls,
        "claim_owner": claim.lease.owner,
        "claim_epoch": claim.lease.lease_epoch,
        "checkpoint_versions": history.iter().map(|item| item.version).collect::<Vec<_>>(),
        "final_status": completed.status.as_str(),
        "final_attempt_ended": final_attempt_ended,
        "applied_final": final_applied,
        "event_count": event_count,
        "event_labels": event_labels,
        "baseline_applied": baseline.0,
        "baseline_final_status": baseline.1,
        "baseline_event_count": baseline.2
    }))
}

fn uninterrupted_baseline() -> Result<(u64, &'static str, usize), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let db_path = dir.path().join("baseline.sqlite");
    let receiver_path = dir.path().join("baseline-receiver.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = new_orchestrator(&db_path, &clock)?;
    orch.database_mut()
        .create_task(PROJECT, "task-1", &clock, &redactor)?;
    let claim = orch
        .claim_next(PROJECT, "worker-1", 30, &clock, &redactor)?
        .ok_or("baseline claim")?;
    orch.checkpoint(
        PROJECT,
        "task-1",
        &CheckpointDraft::minimal(1, "apply fixture effect once", "confirm effect"),
        &clock,
        &redactor,
    )?;
    let payload = json!({"action": "fixture-effect"});
    orch.database_mut().prepare_effect(
        &NewEffect {
            project_id: PROJECT,
            task_id: "task-1",
            idem_key: "idem-1",
            effect_id: "effect-1",
            payload: &payload,
        },
        &clock,
        &redactor,
    )?;
    orch.database_mut()
        .mark_dispatched("idem-1", &clock, &redactor)?;
    let mut receiver = SqliteEffectReceiver::open(&receiver_path, ReadBackMode::Authoritative)?;
    let payload_json = serde_json::to_string(&payload)?;
    let receipt = receiver.dispatch("idem-1", "effect-1", &payload_json)?;
    orch.database_mut()
        .confirm_effect("idem-1", &receipt, &clock, &redactor)?;
    let mut draft = CheckpointDraft::minimal(2, "resume after crash", "complete task");
    draft
        .progress
        .push("effect reconciled without replay".to_string());
    draft.external_effects.push("idem-1".to_string());
    orch.checkpoint(PROJECT, "task-1", &draft, &clock, &redactor)?;
    let before_finish = orch.database().get_task(PROJECT, "task-1")?;
    let completed = orch.finish(
        &FinishRequest {
            project_id: PROJECT,
            task_id: "task-1",
            expected_version: before_finish.version,
            proof: LeaseProof {
                owner: "worker-1",
                lease_epoch: claim.lease.lease_epoch,
            },
            outcome: FinishOutcome::Completed,
        },
        &clock,
        &redactor,
    )?;
    let applied = receiver.applied_count("idem-1")?;
    let (event_count, _) = event_summary(&orch, PROJECT, "task-1")?;
    Ok((applied, completed.status.as_str(), event_count))
}

fn controls_recovery() -> Result<Value, Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let db_path = dir.path().join("orchestrator.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = new_orchestrator(&db_path, &clock)?;
    // Create and lease the stale-running task first so it owns the earliest
    // FIFO position and can be claimed without contending with another queued
    // task.
    orch.database_mut()
        .create_task(PROJECT, "stale-running", &clock, &redactor)?;
    let stale_claim = orch
        .claim_next(PROJECT, "dead-worker", 10, &clock, &redactor)?
        .ok_or("stale claim missing")?;
    if stale_claim.task.task_id != "stale-running" {
        return Err("stale-running was not claimed".into());
    }
    orch.checkpoint(
        PROJECT,
        "stale-running",
        &CheckpointDraft::minimal(1, "stale lease mid task", "reclaim and resume"),
        &clock,
        &redactor,
    )?;
    orch.database_mut()
        .create_task(PROJECT, "active-lease", &clock, &redactor)?;
    let active_claim = orch
        .claim_next(PROJECT, "live-worker", 100, &clock, &redactor)?
        .ok_or("active lease claim missing")?;
    if active_claim.task.task_id != "active-lease" {
        return Err("active-lease was not claimed".into());
    }
    for task in [
        "eligible",
        "paused-task",
        "stopped-task",
        "cancelled-task",
        "blocked-task",
        "waiting-task",
        "failed-task",
        "restart-task",
    ] {
        orch.database_mut()
            .create_task(PROJECT, task, &clock, &redactor)?;
    }

    let (paused_checkpoint, paused_returned) = orch.pause(
        PROJECT,
        "paused-task",
        1,
        &CheckpointDraft::minimal(1, "paused fixture", "resume paused fixture"),
        &clock,
        &redactor,
    )?;
    orch.stop(PROJECT, "stopped-task", 1, None, &clock, &redactor)?;
    orch.cancel(PROJECT, "cancelled-task", 1, &clock, &redactor)?;
    orch.block(
        PROJECT,
        "blocked-task",
        1,
        "grant_revoked",
        &clock,
        &redactor,
    )?;
    orch.wait(
        &WaitRequest {
            project_id: PROJECT,
            task_id: "waiting-task",
            expected_version: 1,
            reason: WaitReason::Approval,
            resume_policy: ResumePolicy::Manual,
            next_eligible_at: Some(NOW + 100),
        },
        &clock,
        &redactor,
    )?;
    for (task_id, reason) in [
        ("waiting-input", WaitReason::Input),
        ("waiting-credential", WaitReason::Credential),
        ("waiting-quota", WaitReason::Quota),
        ("waiting-budget", WaitReason::Budget),
        ("waiting-dependency", WaitReason::Dependency),
        ("waiting-resource", WaitReason::Resource),
    ] {
        orch.database_mut()
            .create_task(PROJECT, task_id, &clock, &redactor)?;
        orch.wait(
            &WaitRequest {
                project_id: PROJECT,
                task_id,
                expected_version: 1,
                reason,
                resume_policy: ResumePolicy::Auto,
                next_eligible_at: Some(NOW),
            },
            &clock,
            &redactor,
        )?;
    }

    orch.checkpoint(
        PROJECT,
        "failed-task",
        &CheckpointDraft::minimal(1, "failed evidence kept", "retry from evidence"),
        &clock,
        &redactor,
    )?;
    let payload = json!({"action": "retained-effect"});
    orch.database_mut().prepare_effect(
        &NewEffect {
            project_id: PROJECT,
            task_id: "failed-task",
            idem_key: "idem-retained",
            effect_id: "effect-retained",
            payload: &payload,
        },
        &clock,
        &redactor,
    )?;
    orch.database_mut()
        .mark_dispatched("idem-retained", &clock, &redactor)?;
    let retained_receipt = json!({"effect_id": "effect-retained", "idem_key": "idem-retained"});
    orch.database_mut()
        .confirm_effect("idem-retained", &retained_receipt, &clock, &redactor)?;
    fail_via_transition(&mut orch, "failed-task", "failed evidence kept")?;

    orch.checkpoint(
        PROJECT,
        "restart-task",
        &CheckpointDraft::minimal(1, "restart evidence kept", "restart with new settings"),
        &clock,
        &redactor,
    )?;
    fail_via_transition(&mut orch, "restart-task", "restart evidence kept")?;
    orch.database_mut()
        .create_task(PROJECT, "retrying-due", &clock, &redactor)?;
    orch.retry_later(
        PROJECT,
        "retrying-due",
        1,
        Some(NOW + 10),
        &clock,
        &redactor,
    )?;
    orch.database_mut()
        .create_task(PROJECT, "retrying-not-due", &clock, &redactor)?;
    orch.retry_later(
        PROJECT,
        "retrying-not-due",
        1,
        Some(NOW + 100),
        &clock,
        &redactor,
    )?;

    clock.advance(20);
    let mut receiver = SqliteEffectReceiver::open(
        dir.path().join("receiver.sqlite"),
        ReadBackMode::Authoritative,
    )?;
    let checks = [
        "stale-running",
        "eligible",
        "active-lease",
        "paused-task",
        "stopped-task",
        "cancelled-task",
        "blocked-task",
        "waiting-task",
        "waiting-input",
        "waiting-credential",
        "waiting-quota",
        "waiting-budget",
        "waiting-dependency",
        "waiting-resource",
        "failed-task",
        "restart-task",
        "retrying-due",
        "retrying-not-due",
    ]
    .into_iter()
    .map(|task| (task.to_string(), TaskRevalidation::all_clear()))
    .collect::<HashMap<_, _>>();
    let report = orch.recover(PROJECT, &mut receiver, &checks, &clock, &redactor)?;

    let forbidden_draft = CheckpointDraft::minimal(1, "must not persist", "must not persist");
    let cancelled_before = orch.database().get_task(PROJECT, "cancelled-task")?;
    let cancelled_events_before = event_summary(&orch, PROJECT, "cancelled-task")?.0;
    let pause_terminal_error = error_label(orch.pause(
        PROJECT,
        "cancelled-task",
        cancelled_before.version,
        &forbidden_draft,
        &clock,
        &redactor,
    ));
    let cancelled_after = orch.database().get_task(PROJECT, "cancelled-task")?;
    let pause_terminal_checkpoint_absent = orch
        .database()
        .latest_checkpoint_version(PROJECT, "cancelled-task")?
        .is_none();
    let pause_terminal_version_unchanged = cancelled_after.version == cancelled_before.version;
    let pause_terminal_events_unchanged =
        event_summary(&orch, PROJECT, "cancelled-task")?.0 == cancelled_events_before;
    let blocked_before = orch.database().get_task(PROJECT, "blocked-task")?;
    let blocked_events_before = event_summary(&orch, PROJECT, "blocked-task")?.0;
    let stop_blocked_error = error_label(orch.stop(
        PROJECT,
        "blocked-task",
        blocked_before.version,
        Some(&forbidden_draft),
        &clock,
        &redactor,
    ));
    let blocked_after = orch.database().get_task(PROJECT, "blocked-task")?;
    let stop_blocked_checkpoint_absent = orch
        .database()
        .latest_checkpoint_version(PROJECT, "blocked-task")?
        .is_none();
    let stop_blocked_version_unchanged = blocked_after.version == blocked_before.version;
    let stop_blocked_events_unchanged =
        event_summary(&orch, PROJECT, "blocked-task")?.0 == blocked_events_before;

    let paused_task = orch.database().get_task(PROJECT, "paused-task")?;
    let resumed_paused = orch.resume(
        PROJECT,
        "paused-task",
        paused_task.version,
        &clock,
        &redactor,
    )?;

    let stopped_task = orch.database().get_task(PROJECT, "stopped-task")?;
    let stopped_resume_without_checkpoint = error_label(orch.resume(
        PROJECT,
        "stopped-task",
        stopped_task.version,
        &clock,
        &redactor,
    ));
    orch.checkpoint(
        PROJECT,
        "stopped-task",
        &CheckpointDraft::minimal(1, "stopped fixture", "resume stopped fixture"),
        &clock,
        &redactor,
    )?;
    let stopped_task = orch.database().get_task(PROJECT, "stopped-task")?;
    let resumed_stopped = orch.resume(
        PROJECT,
        "stopped-task",
        stopped_task.version,
        &clock,
        &redactor,
    )?;

    let failed_task = orch.database().get_task(PROJECT, "failed-task")?;
    let retried = orch.retry(
        PROJECT,
        "failed-task",
        failed_task.version,
        None,
        &clock,
        &redactor,
    )?;
    let failed_attempts = orch.database().list_attempts(PROJECT, "failed-task")?;
    let failed_checkpoint = orch
        .database()
        .latest_checkpoint_version(PROJECT, "failed-task")?;
    let retained_journal = orch.database().get_journal("idem-retained")?;

    let restart_task = orch.database().get_task(PROJECT, "restart-task")?;
    let restart_non_object = error_label(orch.restart(
        PROJECT,
        "restart-task",
        restart_task.version,
        &json!("not-an-object"),
        &clock,
        &redactor,
    ));
    let restart_unchanged = error_label(orch.restart(
        PROJECT,
        "restart-task",
        restart_task.version,
        &json!({}),
        &clock,
        &redactor,
    ));
    let restarted = orch.restart(
        PROJECT,
        "restart-task",
        restart_task.version,
        &json!({"model": "fixture-b"}),
        &clock,
        &redactor,
    )?;
    let restart_attempts = orch.database().list_attempts(PROJECT, "restart-task")?;
    let restart_checkpoint = orch
        .database()
        .latest_checkpoint_version(PROJECT, "restart-task")?;

    let next_claim = orch
        .claim_next(PROJECT, "worker-1", 30, &clock, &redactor)?
        .ok_or("claim after controls missing")?;

    Ok(json!({
        "recovery_resumed": report.resumed,
        "recovery_blocked": report.blocked,
        "recovery_terminal_skipped": report.terminal_skipped,
        "pause_returned_step": paused_returned.step,
        "pause_returned_version": paused_returned.version,
        "pause_checkpoint_step": paused_checkpoint.step,
        "pause_checkpoint_version": paused_checkpoint.version,
        "paused_resume_status": resumed_paused.status.as_str(),
        "stopped_resume_without_checkpoint": stopped_resume_without_checkpoint,
        "stopped_resume_status": resumed_stopped.status.as_str(),
        "retry_status": retried.status.as_str(),
        "retry_attempt": retried.attempt,
        "retry_modes": failed_attempts.iter().map(|attempt| attempt.mode.as_str()).collect::<Vec<_>>(),
        "retry_settings": retried_settings(&failed_attempts),
        "retry_checkpoint_goal": failed_checkpoint.and_then(|item| item.state.get("goal").cloned()),
        "retry_journal_state": retained_journal.state.as_str(),
        "restart_non_object": restart_non_object,
        "restart_unchanged": restart_unchanged,
        "pause_terminal_error": pause_terminal_error,
        "pause_terminal_checkpoint_absent": pause_terminal_checkpoint_absent,
        "pause_terminal_version_unchanged": pause_terminal_version_unchanged,
        "pause_terminal_events_unchanged": pause_terminal_events_unchanged,
        "stop_blocked_error": stop_blocked_error,
        "stop_blocked_checkpoint_absent": stop_blocked_checkpoint_absent,
        "stop_blocked_version_unchanged": stop_blocked_version_unchanged,
        "stop_blocked_events_unchanged": stop_blocked_events_unchanged,
        "restart_status": restarted.status.as_str(),
        "restart_attempt": restarted.attempt,
        "restart_modes": restart_attempts.iter().map(|attempt| attempt.mode.as_str()).collect::<Vec<_>>(),
        "restart_settings": restarted_settings(&restart_attempts),
        "restart_checkpoint_goal": restart_checkpoint.and_then(|item| item.state.get("goal").cloned()),
        "next_claim": next_claim.task.task_id,
        "cancelled_status": orch.database().get_task(PROJECT, "cancelled-task")?.status.as_str(),
        "blocked_status": orch.database().get_task(PROJECT, "blocked-task")?.status.as_str(),
        "waiting_status": orch.database().get_task(PROJECT, "waiting-task")?.status.as_str()
    }))
}

fn fail_via_transition(
    orch: &mut Orchestrator,
    task_id: &str,
    reason: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let task = orch.database().get_task(PROJECT, task_id)?;
    orch.database_mut().transition_task(
        &Transition {
            project_id: PROJECT,
            task_id,
            expected_version: task.version,
            new_status: TaskStatus::Failed,
            wait_reason: None,
            step: None,
            events: vec![NewEvent::new(
                EventType::TaskStatusChanged,
                json!({"from": task.status.as_str(), "to": "failed", "reason": reason}),
            )],
        },
        &clock,
        &redactor,
    )?;
    Ok(())
}

fn retried_settings(attempts: &[synapbench_storage::TaskAttempt]) -> Value {
    attempts
        .last()
        .map(|attempt| attempt.settings.clone())
        .unwrap_or(Value::Null)
}

fn restarted_settings(attempts: &[synapbench_storage::TaskAttempt]) -> Value {
    retried_settings(attempts)
}

fn authority_blocks() -> Result<Value, Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let db_path = dir.path().join("orchestrator.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = new_orchestrator(&db_path, &clock)?;
    let cases = [
        "block-deadline",
        "block-budget",
        "block-grant",
        "block-approval",
        "block-credential",
        "block-provider",
        "block-dependency",
        "clear",
        "missing",
    ];
    for task in cases {
        orch.database_mut()
            .create_task(PROJECT, task, &clock, &redactor)?;
    }
    let mut checks = HashMap::new();
    for task in cases.iter().filter(|task| **task != "missing") {
        checks.insert(task.to_string(), TaskRevalidation::all_clear());
    }
    checks
        .get_mut("block-deadline")
        .ok_or("check missing")?
        .deadline_unix = Some(NOW);
    checks
        .get_mut("block-deadline")
        .ok_or("check missing")?
        .grants_valid = false;
    checks
        .get_mut("block-budget")
        .ok_or("check missing")?
        .budget_remaining = Some(0);
    checks
        .get_mut("block-budget")
        .ok_or("check missing")?
        .approvals_valid = false;
    checks
        .get_mut("block-grant")
        .ok_or("check missing")?
        .grants_valid = false;
    checks
        .get_mut("block-grant")
        .ok_or("check missing")?
        .credentials_available = false;
    checks
        .get_mut("block-approval")
        .ok_or("check missing")?
        .approvals_valid = false;
    checks
        .get_mut("block-credential")
        .ok_or("check missing")?
        .credentials_available = false;
    checks
        .get_mut("block-credential")
        .ok_or("check missing")?
        .provider_available = false;
    checks
        .get_mut("block-provider")
        .ok_or("check missing")?
        .provider_available = false;
    checks
        .get_mut("block-provider")
        .ok_or("check missing")?
        .dependencies_met = false;
    checks
        .get_mut("block-dependency")
        .ok_or("check missing")?
        .dependencies_met = false;

    let mut receiver = SqliteEffectReceiver::open(
        dir.path().join("receiver.sqlite"),
        ReadBackMode::Authoritative,
    )?;
    let report = orch.recover(PROJECT, &mut receiver, &checks, &clock, &redactor)?;
    let mut statuses = BTreeMap::new();
    let mut wait_reasons = BTreeMap::new();
    for task in cases {
        let loaded = orch.database().get_task(PROJECT, task)?;
        statuses.insert(task.to_string(), loaded.status.as_str().to_string());
        wait_reasons.insert(task.to_string(), loaded.wait_reason.clone());
    }
    let claim = orch
        .claim_next(PROJECT, "worker-1", 30, &clock, &redactor)?
        .ok_or("claim missing")?;
    let second_claim = orch.claim_next(PROJECT, "worker-1", 30, &clock, &redactor)?;

    Ok(json!({
        "recovery_resumed": report.resumed,
        "recovery_blocked": report.blocked,
        "recovery_terminal_skipped": report.terminal_skipped,
        "statuses": statuses,
        "wait_reasons": wait_reasons,
        "claim": claim.task.task_id,
        "second_claim_none": second_claim.is_none()
    }))
}

struct JournalCase {
    mode: ReadBackMode,
    apply_before: bool,
    force_status: Option<TaskStatus>,
    second_recovery: bool,
}

fn journal_recovery() -> Result<Value, Box<dyn std::error::Error>> {
    Ok(json!({
        "withheld": run_journal_case(&JournalCase {
            mode: ReadBackMode::Withheld,
            apply_before: true,
            force_status: None,
            second_recovery: true,
        })?,
        "ambiguous": run_journal_case(&JournalCase {
            mode: ReadBackMode::Ambiguous,
            apply_before: true,
            force_status: None,
            second_recovery: true,
        })?,
        "not-applied": run_journal_case(&JournalCase {
            mode: ReadBackMode::Authoritative,
            apply_before: false,
            force_status: None,
            second_recovery: false,
        })?,
        "queued-uncertain": run_journal_case(&JournalCase {
            mode: ReadBackMode::Authoritative,
            apply_before: false,
            force_status: Some(TaskStatus::Queued),
            second_recovery: false,
        })?,
        "paused-uncertain": run_journal_case(&JournalCase {
            mode: ReadBackMode::Authoritative,
            apply_before: false,
            force_status: Some(TaskStatus::Paused),
            second_recovery: false,
        })?
    }))
}

fn run_journal_case(case: &JournalCase) -> Result<Value, Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let db_path = dir.path().join("orchestrator.sqlite");
    let receiver_path = dir.path().join("receiver.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = new_orchestrator(&db_path, &clock)?;
    orch.database_mut()
        .create_task(PROJECT, "task-1", &clock, &redactor)?;
    let payload = json!({"action": "journal-effect"});
    orch.database_mut().prepare_effect(
        &NewEffect {
            project_id: PROJECT,
            task_id: "task-1",
            idem_key: "idem-1",
            effect_id: "effect-1",
            payload: &payload,
        },
        &clock,
        &redactor,
    )?;
    orch.database_mut()
        .mark_dispatched("idem-1", &clock, &redactor)?;
    let payload_json = serde_json::to_string(&payload)?;
    let mut receiver = SqliteEffectReceiver::open(&receiver_path, case.mode)?;
    if case.apply_before {
        let _receipt = receiver.dispatch("idem-1", "effect-1", &payload_json)?;
    }
    if let Some(target) = case.force_status {
        orch.database_mut().mark_effect_uncertain(
            "idem-1",
            "fixture_uncertain",
            &clock,
            &redactor,
        )?;
        let task = orch.database().get_task(PROJECT, "task-1")?;
        orch.database_mut().transition_task(
            &Transition {
                project_id: PROJECT,
                task_id: "task-1",
                expected_version: task.version,
                new_status: target,
                wait_reason: None,
                step: None,
                events: vec![NewEvent::new(
                    EventType::TaskStatusChanged,
                    json!({"from": task.status.as_str(), "to": target.as_str(), "reason": "fixture_force_status"}),
                )],
            },
            &clock,
            &redactor,
        )?;
    }
    let mut checks = HashMap::new();
    checks.insert("task-1".to_string(), TaskRevalidation::all_clear());
    let dispatch_before = receiver.dispatch_calls();
    let read_backs_before = receiver.read_back_calls();
    let report = orch.recover(PROJECT, &mut receiver, &checks, &clock, &redactor)?;
    let recovery_dispatch_calls = receiver.dispatch_calls() - dispatch_before;
    let recovery_read_back_calls = receiver.read_back_calls() - read_backs_before;
    let task = orch.database().get_task(PROJECT, "task-1")?;
    let journal = orch.database().get_journal("idem-1")?;
    let claim = orch.claim_next(PROJECT, "worker-1", 30, &clock, &redactor)?;
    let mut out = json!({
        "blocked": report.blocked,
        "resumed": report.resumed,
        "status": task.status.as_str(),
        "wait_reason": task.wait_reason,
        "next_eligible_at": task.next_eligible_at,
        "journal": journal.state.as_str(),
        "dispatch_calls": receiver.dispatch_calls(),
        "read_back_calls": receiver.read_back_calls(),
        "recovery_dispatch_calls": recovery_dispatch_calls,
        "recovery_read_back_calls": recovery_read_back_calls,
        "applied_count": receiver.applied_count("idem-1")?,
        "claim_after": claim.map(|claimed| claimed.task.task_id)
    });
    if case.second_recovery {
        let mut receiver = SqliteEffectReceiver::open(&receiver_path, ReadBackMode::Authoritative)?;
        let report = orch.recover(PROJECT, &mut receiver, &checks, &clock, &redactor)?;
        let task = orch.database().get_task(PROJECT, "task-1")?;
        let journal = orch.database().get_journal("idem-1")?;
        out["second_blocked"] = json!(report.blocked);
        out["second_status"] = json!(task.status.as_str());
        out["second_journal"] = json!(journal.state.as_str());
        out["second_dispatch_calls"] = json!(receiver.dispatch_calls());
        out["second_read_back_calls"] = json!(receiver.read_back_calls());
        out["second_applied_count"] = json!(receiver.applied_count("idem-1")?);
    }
    Ok(out)
}
