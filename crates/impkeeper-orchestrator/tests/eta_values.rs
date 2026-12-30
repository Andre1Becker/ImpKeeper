use std::path::Path;

mod support;
use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::event::{EventEnvelope, EventType};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_orchestrator::{
    AgentEstimate, CheckpointDraft, ContextEntryDraft, ContextSnapshotDraft, EtaBoundDraft,
    EtaSource, EtaStage, EtaValue, HandoverDraft, Orchestrator, QuotaWaitDraft, SteerUpdate,
};
use impkeeper_storage::{
    Database, DelegationFence, DelegationState, FinishOutcome, LeaseProof, MIGRATIONS, NewEffect,
    ReplayOutcome, StorageError, WaitRequest, round_eta_to_5_min,
};
use rusqlite::Connection;
use serde_json::json;

const PROJECT: &str = "project";
const OTHER: &str = "other-project";
/// Divisible by 300 so the 5-minute rounding grid is exact.
const NOW: i64 = 1_767_225_600;
const CANARY: &str = "fixture-eta-canary-wp05";

fn open(path: &Path, clock: &FixedClock) -> Orchestrator {
    let mut orch = Orchestrator::open(path, clock, &mut DeterministicRandom::new(5))
        .expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn create(orch: &mut Orchestrator, clock: &FixedClock, task: &str) {
    orch.database_mut()
        .create_task(PROJECT, task, clock, &Redactor::empty())
        .expect("create task");
}

fn task_version(orch: &Orchestrator, task: &str) -> u32 {
    orch.database()
        .get_task(PROJECT, task)
        .expect("get task")
        .version
}

fn deadline_draft(task: &str, at: i64) -> EtaBoundDraft<'_> {
    EtaBoundDraft {
        project_id: PROJECT,
        task_id: task,
        scope: "task",
        slot: "",
        deadline_at: Some(at),
        time_budget_seconds: None,
    }
}

fn budget_draft(task: &str, seconds: i64) -> EtaBoundDraft<'_> {
    EtaBoundDraft {
        project_id: PROJECT,
        task_id: task,
        scope: "task",
        slot: "",
        deadline_at: None,
        time_budget_seconds: Some(seconds),
    }
}

fn all_events(orch: &Orchestrator, task: &str) -> Vec<EventEnvelope> {
    match orch.database().replay(PROJECT, task, None).expect("replay") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

fn eta_events(orch: &Orchestrator, task: &str) -> Vec<EventEnvelope> {
    all_events(orch, task)
        .into_iter()
        .filter(|event| event.event_type == EventType::EtaUpdated)
        .collect()
}

fn scope_events(orch: &Orchestrator, task: &str, scope: &str) -> Vec<EventEnvelope> {
    eta_events(orch, task)
        .into_iter()
        .filter(|event| event.payload["scope"] == scope)
        .collect()
}

fn assert_unknown(value: &EtaValue) {
    assert_eq!(value.source, EtaSource::Unknown);
    assert_eq!(value.estimated_at, None);
    assert_eq!(value.rounded_estimated_at, None);
    assert_eq!(value.remaining_seconds, None);
    assert_eq!(value.earliest_at, None);
    assert_eq!(value.latest_at, None);
    assert_eq!(value.coarse_stage, EtaStage::Unknown);
}

fn hint_draft(step: i64, seconds: u64, model: &str) -> CheckpointDraft {
    let mut draft = CheckpointDraft::minimal(step, "eta goal", "continue");
    draft.agent_estimate = Some(AgentEstimate {
        remaining_seconds: seconds,
        model: model.to_string(),
    });
    draft
}

struct FailingRedactor;
impl PayloadRedactor for FailingRedactor {
    fn redact(&self, _value: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        Err(RedactionError::Failed)
    }
}

#[test]
fn deadline_source_labelling_rounding_and_unknown_without_basis() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    create(&mut orch, &clock, "task-deadline");

    // Without a basis the ETA is unknown and never zero or a placeholder.
    let value = orch.task_eta(PROJECT, "task-deadline").unwrap();
    assert_unknown(&value);
    assert_eq!(value.scope_ref, "");
    assert_eq!(value.agent_hint, None);
    assert_eq!(value.sample_size, None);
    assert!(eta_events(&orch, "task-deadline").is_empty());

    // Exact source label strings from Round 18 Q245.
    assert_eq!(EtaSource::Deadline.as_str(), "deadline");
    assert_eq!(EtaSource::Historical.as_str(), "historical");
    assert_eq!(EtaSource::AgentEstimate.as_str(), "agent estimate");
    assert_eq!(EtaSource::Unknown.as_str(), "unknown");
    assert_eq!(
        serde_json::to_value(EtaSource::AgentEstimate).unwrap(),
        json!("agent estimate")
    );

    // A configured deadline is an upper bound with remaining window.
    let deadline = NOW + 7200;
    let value = orch
        .set_eta_bound(deadline_draft("task-deadline", deadline), &clock, &redactor)
        .unwrap();
    assert_eq!(value.source, EtaSource::Deadline);
    assert_eq!(value.estimated_at, Some(deadline));
    assert_eq!(value.rounded_estimated_at, Some(deadline));
    assert_eq!(value.remaining_seconds, Some(7200));
    assert_eq!(value.earliest_at, None);
    assert_eq!(value.latest_at, Some(deadline));
    assert_eq!(value.coarse_stage, EtaStage::Under4Hours);
    assert_eq!(value.sample_size, None);
    assert_eq!(value.computed_at, NOW);

    let events = eta_events(&orch, "task-deadline");
    assert_eq!(events.len(), 1);
    let payload = &events[0].payload;
    assert_eq!(payload["scope"], "task");
    assert_eq!(payload["scope_ref"], "");
    assert_eq!(payload["source"], "deadline");
    assert_eq!(payload["estimated_at"], json!(deadline));
    assert_eq!(payload["rounded_estimated_at"], json!(deadline));
    assert_eq!(payload["latest_at"], json!(deadline));
    assert_eq!(payload["remaining_seconds"], json!(7200));
    assert_eq!(payload["earliest_at"], serde_json::Value::Null);
    assert_eq!(payload["coarse_stage"], "under_4_hours");
    assert_eq!(payload["agent_estimate_seconds"], serde_json::Value::Null);
    assert_eq!(payload["agent_model"], serde_json::Value::Null);
    assert_eq!(payload["agent_attempt"], serde_json::Value::Null);
    assert_eq!(payload["sample_size"], serde_json::Value::Null);

    // 5-minute rounding grid.
    assert_eq!(round_eta_to_5_min(NOW + 149), NOW);
    assert_eq!(round_eta_to_5_min(NOW + 150), NOW + 300);
    assert_eq!(round_eta_to_5_min(NOW + 449), NOW + 300);

    // Invalid bound shapes fail closed without a write.
    let bad = [
        EtaBoundDraft {
            deadline_at: None,
            time_budget_seconds: None,
            ..deadline_draft("task-deadline", deadline + 300)
        },
        EtaBoundDraft {
            deadline_at: Some(deadline + 300),
            time_budget_seconds: Some(60),
            ..deadline_draft("task-deadline", deadline + 300)
        },
        deadline_draft("task-deadline", NOW),
        budget_draft("task-deadline", 0),
        budget_draft(
            "task-deadline",
            impkeeper_storage::MAX_ETA_BOUND_SECONDS + 1,
        ),
    ];
    for draft in bad {
        let error = orch.set_eta_bound(draft, &clock, &redactor).unwrap_err();
        assert_eq!(error.label(), "eta_bound", "unexpected: {error:?}");
    }
    for draft in [
        EtaBoundDraft {
            scope: "bogus",
            ..deadline_draft("task-deadline", deadline + 300)
        },
        EtaBoundDraft {
            scope: "slot",
            slot: "bad slot",
            ..deadline_draft("task-deadline", deadline + 300)
        },
        EtaBoundDraft {
            scope: "task",
            slot: "unexpected",
            ..deadline_draft("task-deadline", deadline + 300)
        },
    ] {
        let error = orch.set_eta_bound(draft, &clock, &redactor).unwrap_err();
        assert_eq!(error.label(), "eta_scope", "unexpected: {error:?}");
    }
    let cross = orch
        .set_eta_bound(
            EtaBoundDraft {
                project_id: OTHER,
                ..deadline_draft("task-deadline", deadline + 300)
            },
            &clock,
            &redactor,
        )
        .unwrap_err();
    assert_eq!(cross.label(), "project_mismatch");
    // The valid bound stayed untouched.
    assert_eq!(
        orch.task_eta(PROJECT, "task-deadline")
            .unwrap()
            .estimated_at,
        Some(deadline)
    );
}

#[test]
fn time_budget_counts_active_work_only_and_waits_show_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    create(&mut orch, &clock, "task-budget");

    let value = orch
        .set_eta_bound(budget_draft("task-budget", 3600), &clock, &redactor)
        .unwrap();
    assert_eq!(value.source, EtaSource::Deadline);
    assert_eq!(value.estimated_at, Some(NOW + 3600));
    assert_eq!(value.remaining_seconds, Some(3600));
    assert_eq!(eta_events(&orch, "task-budget").len(), 1);

    // Claim starts active-work accounting; the absolute estimate stays stable.
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .expect("claim");
    assert_eq!(claim.task.task_id, "task-budget");
    assert_eq!(
        orch.task_eta(PROJECT, "task-budget").unwrap().estimated_at,
        Some(NOW + 3600)
    );
    // Task value unchanged; the attempt value starts with the attempt.
    assert_eq!(scope_events(&orch, "task-budget", "task").len(), 1);
    assert_eq!(scope_events(&orch, "task-budget", "attempt").len(), 1);
    let history_after_claim = orch.list_eta_history(PROJECT, "task-budget").unwrap().len();

    // Advance active work by 600 s and record an approved trigger (checkpoint).
    clock.advance(600);
    orch.checkpoint(
        PROJECT,
        "task-budget",
        &CheckpointDraft::minimal(1, "eta goal", "next"),
        &clock,
        &redactor,
    )
    .unwrap();
    let task_eta = orch.task_eta(PROJECT, "task-budget").unwrap();
    assert_eq!(task_eta.estimated_at, Some(NOW + 3600));
    // Stored snapshot keeps the computed_at/remaining pair; the absolute upper
    // bound did not move while active time advanced inside the budget.
    assert_eq!(task_eta.computed_at, NOW);
    assert_eq!(task_eta.remaining_seconds, Some(3600));
    // No rounded value or source change, so no eta_updated event was emitted.
    assert_eq!(scope_events(&orch, "task-budget", "task").len(), 1);
    assert_eq!(scope_events(&orch, "task-budget", "attempt").len(), 1);
    assert_eq!(
        orch.list_eta_history(PROJECT, "task-budget").unwrap().len(),
        history_after_claim
    );

    // Pause: ETA is unknown and the active interval is accounted once.
    orch.pause(
        PROJECT,
        "task-budget",
        task_version(&orch, "task-budget"),
        &CheckpointDraft::minimal(2, "eta goal", "after resume"),
        &clock,
        &redactor,
    )
    .unwrap();
    assert_unknown(&orch.task_eta(PROJECT, "task-budget").unwrap());
    assert_unknown(&orch.attempt_eta(PROJECT, "task-budget", 1).unwrap());
    assert_eq!(scope_events(&orch, "task-budget", "task").len(), 2);
    assert_eq!(scope_events(&orch, "task-budget", "attempt").len(), 2);
    assert_eq!(
        scope_events(&orch, "task-budget", "task")[1].payload["source"],
        "unknown"
    );

    // 1000 s of pause time must not consume the active-work budget.
    clock.advance(1000);
    orch.resume(
        PROJECT,
        "task-budget",
        task_version(&orch, "task-budget"),
        &clock,
        &redactor,
    )
    .unwrap();
    let resumed = orch.task_eta(PROJECT, "task-budget").unwrap();
    assert_eq!(resumed.source, EtaSource::Deadline);
    assert_eq!(resumed.estimated_at, Some(NOW + 1600 + 3000));
    assert_eq!(resumed.remaining_seconds, Some(3000));
    assert_eq!(resumed.computed_at, NOW + 1600);
    assert_eq!(scope_events(&orch, "task-budget", "task").len(), 3);
    assert_eq!(scope_events(&orch, "task-budget", "attempt").len(), 2);

    // Waiting reasons show unknown; a known quota reset lives on the task row,
    // not in the ETA value.
    let _claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .expect("claim again");
    let reset_at = NOW + 2200;
    let waiting_version = task_version(&orch, "task-budget");
    let waited = orch
        .database_mut()
        .mark_waiting(
            &WaitRequest {
                project_id: PROJECT,
                task_id: "task-budget",
                expected_version: waiting_version,
                reason: WaitReason::Quota,
                resume_policy: ResumePolicy::Manual,
                next_eligible_at: Some(reset_at),
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(waited.status, TaskStatus::Waiting);
    assert_eq!(waited.next_eligible_at, Some(reset_at));
    assert_eq!(scope_events(&orch, "task-budget", "task").len(), 4);
    assert_eq!(scope_events(&orch, "task-budget", "attempt").len(), 4);
    let unknown = orch.task_eta(PROJECT, "task-budget").unwrap();
    assert_unknown(&unknown);
    let serialized = serde_json::to_string(&unknown).unwrap();
    assert!(!serialized.contains("quota"));
    assert!(!serialized.contains("reset"));
}

#[test]
fn waits_pause_stop_block_and_terminal_show_unknown_for_every_reason() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    let deadline = NOW + 10_000;

    for (task, reason, policy) in [
        ("wait-input", WaitReason::Input, ResumePolicy::Manual),
        ("wait-approval", WaitReason::Approval, ResumePolicy::Manual),
        (
            "wait-credential",
            WaitReason::Credential,
            ResumePolicy::Manual,
        ),
        ("wait-quota", WaitReason::Quota, ResumePolicy::Auto),
    ] {
        create(&mut orch, &clock, task);
        let configured = orch
            .set_eta_bound(deadline_draft(task, deadline), &clock, &redactor)
            .unwrap();
        assert_eq!(configured.source, EtaSource::Deadline);
        let claim = orch
            .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
            .unwrap()
            .expect("claim fixture task");
        assert_eq!(claim.task.task_id, task);
        let waited = orch
            .database_mut()
            .mark_waiting(
                &WaitRequest {
                    project_id: PROJECT,
                    task_id: task,
                    expected_version: claim.task.version,
                    reason,
                    resume_policy: policy,
                    next_eligible_at: None,
                },
                &clock,
                &redactor,
            )
            .unwrap();
        assert_eq!(waited.status, TaskStatus::Waiting);
        assert_unknown(&orch.task_eta(PROJECT, task).unwrap());
        assert_unknown(&orch.attempt_eta(PROJECT, task, 1).unwrap());
    }

    // Paused and stopped tasks show unknown for task and attempt.
    for (task, action) in [("paused-task", "pause"), ("stopped-task", "stop")] {
        create(&mut orch, &clock, task);
        orch.set_eta_bound(deadline_draft(task, deadline), &clock, &redactor)
            .unwrap();
        let claim = orch
            .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
            .unwrap()
            .expect("claim fixture task");
        assert_eq!(claim.task.task_id, task);
        match action {
            "pause" => {
                orch.pause(
                    PROJECT,
                    task,
                    claim.task.version,
                    &CheckpointDraft::minimal(1, "eta goal", "next"),
                    &clock,
                    &redactor,
                )
                .unwrap();
            }
            _ => {
                orch.stop(PROJECT, task, claim.task.version, None, &clock, &redactor)
                    .unwrap();
            }
        }
        assert_unknown(&orch.task_eta(PROJECT, task).unwrap());
        assert_unknown(&orch.attempt_eta(PROJECT, task, 1).unwrap());
    }

    // Blocked task shows unknown.
    create(&mut orch, &clock, "blocked-task");
    orch.set_eta_bound(deadline_draft("blocked-task", deadline), &clock, &redactor)
        .unwrap();
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, "blocked-task");
    orch.database_mut()
        .block_task(
            PROJECT,
            "blocked-task",
            claim.task.version,
            "waiting_for_x",
            &clock,
            &redactor,
        )
        .unwrap();
    assert_unknown(&orch.task_eta(PROJECT, "blocked-task").unwrap());
    assert_unknown(&orch.attempt_eta(PROJECT, "blocked-task", 1).unwrap());

    // Completed task shows unknown for task and attempt.
    create(&mut orch, &clock, "completed-task");
    orch.set_eta_bound(
        deadline_draft("completed-task", deadline),
        &clock,
        &redactor,
    )
    .unwrap();
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, "completed-task");
    let lease = claim.lease.clone();
    orch.database_mut()
        .finish_task(
            PROJECT,
            "completed-task",
            claim.task.version,
            LeaseProof {
                owner: &lease.owner,
                lease_epoch: lease.lease_epoch,
            },
            FinishOutcome::Completed,
            &clock,
            &redactor,
        )
        .unwrap();
    assert_unknown(&orch.task_eta(PROJECT, "completed-task").unwrap());
    assert_unknown(&orch.attempt_eta(PROJECT, "completed-task", 1).unwrap());
}

#[test]
fn agent_estimate_is_validated_redacted_and_never_the_primary_value() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    create(&mut orch, &clock, "task-hint");
    let _ = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();

    // A valid structured hint appears as inspector-only hint on an unknown
    // primary value.
    orch.checkpoint(
        PROJECT,
        "task-hint",
        &hint_draft(1, 1800, "fixture-model"),
        &clock,
        &redactor,
    )
    .unwrap();
    let value = orch.task_eta(PROJECT, "task-hint").unwrap();
    assert_unknown(&value);
    assert_eq!(
        value.agent_hint.as_ref().expect("hint").remaining_seconds,
        1800
    );
    assert_eq!(value.agent_hint.as_ref().unwrap().model, "fixture-model");
    assert_eq!(value.agent_hint.as_ref().unwrap().attempt, 1);
    assert!(eta_events(&orch, "task-hint").is_empty());

    // Free text is never parsed into an estimate.
    let mut free_text = CheckpointDraft::minimal(2, "goal", "next");
    free_text.progress = vec!["ETA 300 seconds remaining".to_string()];
    orch.checkpoint(PROJECT, "task-hint", &free_text, &clock, &redactor)
        .unwrap();
    let value = orch.task_eta(PROJECT, "task-hint").unwrap();
    assert_eq!(value.agent_hint, None);
    assert_unknown(&value);

    // Out-of-bounds or malformed structured fields are rejected.
    let mut zero = hint_draft(3, 0, "fixture-model");
    assert_eq!(
        orch.checkpoint(PROJECT, "task-hint", &zero, &clock, &redactor)
            .unwrap_err()
            .label(),
        "invalid_checkpoint"
    );
    zero.agent_estimate = Some(AgentEstimate {
        remaining_seconds: impkeeper_storage::MAX_AGENT_ESTIMATE_SECONDS + 1,
        model: "fixture-model".to_string(),
    });
    assert_eq!(
        orch.checkpoint(PROJECT, "task-hint", &zero, &clock, &redactor)
            .unwrap_err()
            .label(),
        "invalid_checkpoint"
    );
    let mut bad_model = hint_draft(3, 60, "bad model");
    assert_eq!(
        orch.checkpoint(PROJECT, "task-hint", &bad_model, &clock, &redactor)
            .unwrap_err()
            .label(),
        "invalid_checkpoint"
    );
    bad_model.agent_estimate = Some(AgentEstimate {
        remaining_seconds: 60,
        model: "ok-model".to_string(),
    });

    // Storage-level guard rejects a malformed structured field even when it
    // bypasses the orchestrator validator.
    let raw_state = json!({
        "schema_version": 1,
        "step": 3,
        "goal": "goal",
        "next_step": "next",
        "agent_estimate": {"remaining_seconds": 0, "model": "fixture-model"}
    });
    let raw_error = orch
        .database_mut()
        .save_checkpoint(PROJECT, "task-hint", 3, &raw_state, &clock, &redactor)
        .unwrap_err();
    assert!(matches!(
        raw_error,
        StorageError::Eta("eta_estimate_bounds")
    ));

    // A redactor that changes the estimate fails closed before any write.
    let secret_redactor = Redactor::new(["fixturemodelcanary"]).unwrap();
    let before = orch
        .database()
        .latest_checkpoint_version(PROJECT, "task-hint")
        .unwrap();
    let error = orch
        .checkpoint(
            PROJECT,
            "task-hint",
            &hint_draft(3, 60, "fixturemodelcanary"),
            &clock,
            &secret_redactor,
        )
        .unwrap_err();
    assert_eq!(error.label(), "eta_estimate_redaction");
    assert_eq!(
        orch.database()
            .latest_checkpoint_version(PROJECT, "task-hint")
            .unwrap(),
        before
    );
    let failing = orch
        .checkpoint(PROJECT, "task-hint", &bad_model, &clock, &FailingRedactor)
        .unwrap_err();
    assert_eq!(failing.label(), "redaction_failed");

    // With a deadline bound the primary value stays the deadline; the hint is
    // attached and a hint-only change emits no eta_updated event.
    let deadline = NOW + 5000;
    orch.set_eta_bound(deadline_draft("task-hint", deadline), &clock, &redactor)
        .unwrap();
    let events_before = eta_events(&orch, "task-hint").len();
    // One task-scoped and one active-attempt-scoped deadline event.
    assert_eq!(events_before, 2);
    let value = orch
        .checkpoint(
            PROJECT,
            "task-hint",
            &hint_draft(4, 900, "other-model"),
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(value.version >= 1);
    let value = orch.task_eta(PROJECT, "task-hint").unwrap();
    assert_eq!(value.source, EtaSource::Deadline);
    assert_eq!(value.estimated_at, Some(deadline));
    assert_eq!(value.agent_hint.as_ref().unwrap().remaining_seconds, 900);
    assert_eq!(value.agent_hint.as_ref().unwrap().model, "other-model");
    assert_eq!(eta_events(&orch, "task-hint").len(), events_before);

    // Unknown attempt references fail closed.
    let missing = orch.attempt_eta(PROJECT, "task-hint", 9).unwrap_err();
    assert_eq!(missing.label(), "eta_attempt_missing");
}

#[test]
fn one_event_per_source_or_rounded_change_and_unrelated_events_do_not_recompute() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    create(&mut orch, &clock, "task-events");
    let deadline = NOW + 3600;
    orch.set_eta_bound(deadline_draft("task-events", deadline), &clock, &redactor)
        .unwrap();
    assert_eq!(eta_events(&orch, "task-events").len(), 1);
    let history_before = orch.list_eta_history(PROJECT, "task-events").unwrap().len();

    // Unrelated event: an effect prepare is not an approved ETA trigger.
    let payload = json!({"read": "report"});
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-events",
                idem_key: "idem-eta-1",
                effect_id: "effect-eta-1",
                payload: &payload,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(eta_events(&orch, "task-events").len(), 1);
    assert_eq!(
        orch.list_eta_history(PROJECT, "task-events").unwrap().len(),
        history_before
    );

    // Claim (task/attempt start) recomputes: the task value keeps the same
    // rounded value (no event) while the attempt value starts and emits one
    // attempt-scoped event.
    orch.claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(scope_events(&orch, "task-events", "task").len(), 1);
    let attempt_events = scope_events(&orch, "task-events", "attempt");
    assert_eq!(attempt_events.len(), 1);
    assert_eq!(attempt_events[0].payload["source"], "deadline");
    assert_eq!(
        attempt_events[0].payload["rounded_estimated_at"],
        json!(deadline)
    );
    assert_eq!(eta_events(&orch, "task-events").len(), 2);
    let history_after_claim = orch.list_eta_history(PROJECT, "task-events").unwrap().len();
    assert_eq!(history_after_claim, history_before + 1);

    // Heartbeat and clock advance without a recorded trigger do not recompute.
    clock.advance(120);
    let lease = orch
        .database()
        .get_lease(PROJECT, "task-events")
        .unwrap()
        .unwrap();
    orch.heartbeat(
        PROJECT,
        "task-events",
        LeaseProof {
            owner: &lease.owner,
            lease_epoch: lease.lease_epoch,
        },
        3600,
        &clock,
    )
    .unwrap();
    assert_eq!(eta_events(&orch, "task-events").len(), 2);
    assert_eq!(
        orch.task_eta(PROJECT, "task-events").unwrap().computed_at,
        NOW
    );

    // Steering is an approved recomputation trigger but keeps the rounded value.
    let version = task_version(&orch, "task-events");
    orch.steer(
        PROJECT,
        "task-events",
        version,
        &SteerUpdate {
            from_step: 1,
            invalidated_steps: vec![1],
            invalidated_approvals: vec![],
            note: Some("narrow scope".to_string()),
        },
        None,
        &clock,
        &redactor,
    )
    .unwrap();
    assert_eq!(eta_events(&orch, "task-events").len(), 2);
    assert_eq!(
        orch.list_eta_history(PROJECT, "task-events").unwrap().len(),
        history_after_claim
    );

    // A deadline change that shifts the rounded value emits exactly one event
    // per changed scope (task and active attempt).
    let deadline2 = deadline + 600;
    orch.set_eta_bound(deadline_draft("task-events", deadline2), &clock, &redactor)
        .unwrap();
    assert_eq!(scope_events(&orch, "task-events", "task").len(), 2);
    assert_eq!(scope_events(&orch, "task-events", "attempt").len(), 2);
    assert_eq!(
        scope_events(&orch, "task-events", "task")[1].payload["rounded_estimated_at"],
        json!(deadline2)
    );
    assert_eq!(
        scope_events(&orch, "task-events", "attempt")[1].payload["rounded_estimated_at"],
        json!(deadline2)
    );

    // A deadline change inside the same 5-minute grid updates the persisted
    // value but emits no additional event.
    let deadline3 = deadline2 + 60;
    let history_mid = orch.list_eta_history(PROJECT, "task-events").unwrap().len();
    let value = orch
        .set_eta_bound(deadline_draft("task-events", deadline3), &clock, &redactor)
        .unwrap();
    assert_eq!(value.estimated_at, Some(deadline3));
    assert_eq!(
        value.rounded_estimated_at,
        Some(round_eta_to_5_min(deadline3))
    );
    assert_eq!(scope_events(&orch, "task-events", "task").len(), 2);
    assert_eq!(scope_events(&orch, "task-events", "attempt").len(), 2);
    assert_eq!(
        orch.list_eta_history(PROJECT, "task-events").unwrap().len(),
        history_mid + 2
    );

    // Event type label round trip through replay.
    assert_eq!(
        "eta_updated".parse::<EventType>().unwrap(),
        EventType::EtaUpdated
    );
    assert_eq!(EventType::EtaUpdated.as_str(), "eta_updated");
    let replayed = all_events(&orch, "task-events");
    assert!(
        replayed
            .iter()
            .any(|event| event.event_type == EventType::EtaUpdated)
    );
}

#[test]
fn slots_derive_deadline_bounds_and_task_combines_open_children() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    create(&mut orch, &clock, "task-slot");
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    let fence = DelegationFence::from_claim(&claim).unwrap();
    orch.database_mut()
        .start_delegation(fence, "slot-a", true, &clock)
        .unwrap();
    // No basis yet: slot and task are unknown.
    assert_unknown(&orch.slot_eta(PROJECT, "task-slot", "slot-a").unwrap());
    assert_unknown(&orch.task_eta(PROJECT, "task-slot").unwrap());

    let slot_deadline = NOW + 1800;
    let value = orch
        .set_eta_bound(
            EtaBoundDraft {
                project_id: PROJECT,
                task_id: "task-slot",
                scope: "slot",
                slot: "slot-a",
                deadline_at: Some(slot_deadline),
                time_budget_seconds: None,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(value.scope.as_str(), "slot");
    assert_eq!(value.source, EtaSource::Deadline);
    assert_eq!(value.estimated_at, Some(slot_deadline));
    assert_eq!(
        orch.slot_eta(PROJECT, "task-slot", "slot-a")
            .unwrap()
            .estimated_at,
        Some(slot_deadline)
    );
    // Task combines the open child upper bound.
    let task_value = orch.task_eta(PROJECT, "task-slot").unwrap();
    assert_eq!(task_value.source, EtaSource::Deadline);
    assert_eq!(task_value.estimated_at, Some(slot_deadline));

    // A second open slot without a bound makes the task value unknown rather
    // than inventing one; after it gets a later bound the task uses the max.
    orch.database_mut()
        .start_nested_delegation(fence, "slot-a", "slot-b", false, &clock)
        .unwrap();
    // Delegation slot changes become visible on the next approved recompute
    // trigger (a bound change here), not as a timer or side effect.
    orch.set_eta_bound(
        EtaBoundDraft {
            project_id: PROJECT,
            task_id: "task-slot",
            scope: "slot",
            slot: "slot-a",
            deadline_at: Some(slot_deadline),
            time_budget_seconds: None,
        },
        &clock,
        &redactor,
    )
    .unwrap();
    assert_unknown(&orch.slot_eta(PROJECT, "task-slot", "slot-b").unwrap());
    assert_unknown(&orch.task_eta(PROJECT, "task-slot").unwrap());
    let slot_b_deadline = NOW + 5400;
    orch.set_eta_bound(
        EtaBoundDraft {
            project_id: PROJECT,
            task_id: "task-slot",
            scope: "slot",
            slot: "slot-b",
            deadline_at: Some(slot_b_deadline),
            time_budget_seconds: None,
        },
        &clock,
        &redactor,
    )
    .unwrap();
    let task_value = orch.task_eta(PROJECT, "task-slot").unwrap();
    assert_eq!(task_value.estimated_at, Some(slot_b_deadline));
    assert_eq!(task_value.source, EtaSource::Deadline);

    // Settling slot-b removes it from aggregation and its own ETA is unknown.
    orch.database_mut()
        .settle_delegation(fence, "slot-b", DelegationState::Verified, &clock)
        .unwrap();
    orch.set_eta_bound(
        EtaBoundDraft {
            project_id: PROJECT,
            task_id: "task-slot",
            scope: "slot",
            slot: "slot-a",
            deadline_at: Some(slot_deadline),
            time_budget_seconds: None,
        },
        &clock,
        &redactor,
    )
    .unwrap();
    assert_unknown(&orch.slot_eta(PROJECT, "task-slot", "slot-b").unwrap());
    let task_value = orch.task_eta(PROJECT, "task-slot").unwrap();
    assert_eq!(task_value.estimated_at, Some(slot_deadline));
    // Slot bounds only apply to open slots and existing slots.
    let settled = orch
        .set_eta_bound(
            EtaBoundDraft {
                project_id: PROJECT,
                task_id: "task-slot",
                scope: "slot",
                slot: "slot-b",
                deadline_at: Some(NOW + 9000),
                time_budget_seconds: None,
            },
            &clock,
            &redactor,
        )
        .unwrap_err();
    assert_eq!(settled.label(), "eta_slot_settled");
    let missing = orch
        .set_eta_bound(
            EtaBoundDraft {
                project_id: PROJECT,
                task_id: "task-slot",
                scope: "slot",
                slot: "slot-missing",
                deadline_at: Some(NOW + 9000),
                time_budget_seconds: None,
            },
            &clock,
            &redactor,
        )
        .unwrap_err();
    assert_eq!(missing.label(), "eta_slot_missing");
    assert_eq!(
        orch.slot_eta(PROJECT, "task-slot", "slot-missing")
            .unwrap_err()
            .label(),
        "eta_slot_missing"
    );

    // Settling the last open slot leaves the task unknown at the next trigger
    // (a checkpoint after all delegation fences are settled).
    orch.database_mut()
        .settle_delegation(fence, "slot-a", DelegationState::Verified, &clock)
        .unwrap();
    orch.checkpoint(
        PROJECT,
        "task-slot",
        &CheckpointDraft::minimal(3, "eta goal", "next"),
        &clock,
        &redactor,
    )
    .unwrap();
    assert_unknown(&orch.task_eta(PROJECT, "task-slot").unwrap());
    assert_unknown(&orch.slot_eta(PROJECT, "task-slot", "slot-a").unwrap());
    let slot_event = eta_events(&orch, "task-slot")
        .into_iter()
        .any(|event| event.payload["scope"] == "slot");
    assert!(slot_event);
}

#[test]
fn handover_rotation_recomputes_attempts_and_keeps_task_value() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    create(&mut orch, &clock, "task-handover");
    let deadline = NOW + 8000;
    orch.set_eta_bound(deadline_draft("task-handover", deadline), &clock, &redactor)
        .unwrap();
    let _ = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(
        orch.attempt_eta(PROJECT, "task-handover", 1)
            .unwrap()
            .estimated_at,
        Some(deadline)
    );
    let version = task_version(&orch, "task-handover");
    orch.pause(
        PROJECT,
        "task-handover",
        version,
        &CheckpointDraft::minimal(1, "eta goal", "handover"),
        &clock,
        &redactor,
    )
    .unwrap();
    let checkpoint_version = orch
        .database()
        .latest_checkpoint_version(PROJECT, "task-handover")
        .unwrap()
        .unwrap()
        .version;
    let entries = [ContextEntryDraft {
        kind: "goal",
        content: "continue",
    }];
    let snapshot = orch
        .record_context_snapshot(
            ContextSnapshotDraft {
                project_id: PROJECT,
                task_id: "task-handover",
                entries: &entries,
                loss_notes: &[],
            },
            &clock,
            &redactor,
        )
        .unwrap();
    let outcome = orch
        .handover_task(
            HandoverDraft {
                project_id: PROJECT,
                task_id: "task-handover",
                expected_task_version: task_version(&orch, "task-handover"),
                kind: "provider_change",
                source_provider: "openai",
                source_model: "src-model",
                target_provider: "anthropic",
                target_model: "dst-model",
                source_session: "session-a",
                target_session: "session-b",
                checkpoint_version,
                context_version: snapshot.version,
                target_context_tokens: Some(100_000),
                actor: "owner",
                note: "rotate provider",
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(outcome.task.status, TaskStatus::Queued);
    // The rotation trigger nulls the previous attempt's ETA and starts the
    // replacement attempt without a value until it is actively executing.
    assert_unknown(&orch.attempt_eta(PROJECT, "task-handover", 1).unwrap());
    assert_unknown(&orch.attempt_eta(PROJECT, "task-handover", 2).unwrap());
    assert_eq!(
        orch.task_eta(PROJECT, "task-handover")
            .unwrap()
            .estimated_at,
        Some(deadline)
    );
}

#[test]
fn persistence_reopen_replay_and_schema_thirteen_upgrade_without_backfill() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reopen.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let deadline = NOW + 7200;
    let expected;
    {
        let mut orch = open(&path, &clock);
        create(&mut orch, &clock, "task-persist");
        orch.set_eta_bound(deadline_draft("task-persist", deadline), &clock, &redactor)
            .unwrap();
        let _ = orch
            .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
            .unwrap()
            .unwrap();
        orch.checkpoint(
            PROJECT,
            "task-persist",
            &hint_draft(1, 600, "fixture-model"),
            &clock,
            &redactor,
        )
        .unwrap();
        expected = orch.task_eta(PROJECT, "task-persist").unwrap();
        assert_eq!(expected.source, EtaSource::Deadline);
    }
    let orch = open(&path, &clock);
    let replayed_eta = orch.task_eta(PROJECT, "task-persist").unwrap();
    assert_eq!(replayed_eta, expected);
    assert_eq!(
        orch.attempt_eta(PROJECT, "task-persist", 1).unwrap().source,
        EtaSource::Deadline
    );
    let events = all_events(&orch, "task-persist");
    let eta_event = events
        .iter()
        .find(|event| event.event_type == EventType::EtaUpdated)
        .expect("eta event replayed");
    assert_eq!(eta_event.payload["source"], "deadline");
    assert_eq!(eta_event.payload["rounded_estimated_at"], json!(deadline));
    assert_eq!(
        eta_event.payload["rounded_estimated_at"],
        json!(replayed_eta.rounded_estimated_at.unwrap())
    );

    // Schema-13 database: new APIs fail closed, guarded paths still work, and
    // the upgrade backfills no ETA row or event.
    let legacy_dir = tempfile::tempdir().unwrap();
    let legacy_path = legacy_dir.path().join("legacy.sqlite");
    let raw = Connection::open(&legacy_path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 13) {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    raw.execute_batch(
        "INSERT INTO tasks (task_id, project_id, status, step, version, wait_reason, updated_at, resume_policy, attempt, lease_epoch)
         VALUES ('legacy-finish', 'project', 'queued', 0, 1, NULL, 100, 'auto', 1, 0);
         INSERT INTO task_attempts (attempt_id, project_id, task_id, attempt_number, mode, settings_json, created_at, ended_at)
         VALUES ('legacy-finish-a1', 'project', 'legacy-finish', 1, 'initial', '{}', 100, NULL);
         INSERT INTO tasks (task_id, project_id, status, step, version, wait_reason, updated_at, resume_policy, attempt, lease_epoch)
         VALUES ('legacy-task', 'project', 'queued', 0, 1, NULL, 100, 'auto', 1, 0);
         INSERT INTO task_attempts (attempt_id, project_id, task_id, attempt_number, mode, settings_json, created_at, ended_at)
         VALUES ('legacy-task-a1', 'project', 'legacy-task', 1, 'initial', '{}', 100, NULL);",
    )
    .unwrap();
    drop(raw);
    let legacy_clock = FixedClock::new(100);
    let mut legacy = Database::open(&legacy_path).unwrap();
    assert_eq!(legacy.schema_version().unwrap(), 13);
    let schema_errors = [
        legacy.task_eta(PROJECT, "legacy-task").unwrap_err(),
        legacy.attempt_eta(PROJECT, "legacy-task", 1).unwrap_err(),
        legacy.slot_eta(PROJECT, "legacy-task", "slot").unwrap_err(),
        legacy.list_eta_history(PROJECT, "legacy-task").unwrap_err(),
        legacy
            .set_eta_bound(
                EtaBoundDraft {
                    project_id: PROJECT,
                    task_id: "legacy-task",
                    scope: "task",
                    slot: "",
                    deadline_at: Some(100 + 3600),
                    time_budget_seconds: None,
                },
                &legacy_clock,
                &redactor,
            )
            .unwrap_err(),
    ];
    for error in schema_errors {
        assert!(
            matches!(&error, StorageError::InvalidInput(reason) if reason == "eta_schema"),
            "unexpected schema refusal: {error:?}"
        );
    }
    // Previous-schema claim/checkpoint/finish paths keep working (ETA recompute
    // is skipped cleanly).
    let claim = support::legacy_claim(
        &mut legacy,
        &legacy_path,
        (PROJECT, "legacy-finish"),
        "worker",
        3600,
        &legacy_clock,
        &redactor,
    );
    assert_eq!(claim.task.task_id, "legacy-finish");
    legacy
        .save_checkpoint(
            PROJECT,
            "legacy-finish",
            1,
            &json!({"schema_version": 1, "goal": "legacy", "next_step": "next"}),
            &legacy_clock,
            &redactor,
        )
        .unwrap();
    let finished = legacy
        .finish_task(
            PROJECT,
            "legacy-finish",
            legacy.get_task(PROJECT, "legacy-finish").unwrap().version,
            LeaseProof {
                owner: "worker",
                lease_epoch: claim.lease.lease_epoch,
            },
            FinishOutcome::Completed,
            &legacy_clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(finished.status, TaskStatus::Completed);

    let applied = legacy.migrate(&legacy_clock).unwrap();
    assert_eq!(applied.len(), 38);
    assert_eq!(applied[0].name, "0014_eta");
    assert_eq!(applied[1].name, "0015_quota_failover");
    assert_eq!(applied[2].name, "0016_route_scope_policy");
    assert_eq!(applied[3].name, "0017_route_health_clock");
    assert_eq!(applied[4].name, "0018_context_engine");
    assert_eq!(applied[5].name, "0019_context_profiles");
    assert_eq!(applied[6].name, "0020_context_inspector_cache");
    assert_eq!(applied[7].name, "0021_project_knowledge");
    assert_eq!(applied[8].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[9].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[10].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[11].name, "0025_knowledge_telemetry");
    assert_eq!(applied[12].name, "0026_extensions");
    assert_eq!(applied[14].name, "0028_extension_workers");
    assert_eq!(applied[15].version, 29);
    assert_eq!(applied[15].name, "0029_extension_hooks_workflows");
    assert_eq!(legacy.schema_version().unwrap(), 51);
    // Upgrade preserves rows and backfills no ETA rows or events.
    assert!(
        legacy
            .list_eta_history(PROJECT, "legacy-task")
            .unwrap()
            .is_empty()
    );
    let unknown = legacy.task_eta(PROJECT, "legacy-task").unwrap();
    assert_unknown(&unknown);
    assert_eq!(unknown.computed_at, 0);
    // The next approved trigger records unknown rows without fabricating a
    // value; only a configured basis produces a deadline value.
    legacy
        .save_checkpoint(
            PROJECT,
            "legacy-task",
            2,
            &json!({"schema_version": 1, "goal": "post-upgrade", "next_step": "next"}),
            &legacy_clock,
            &redactor,
        )
        .unwrap();
    assert_unknown(&legacy.task_eta(PROJECT, "legacy-task").unwrap());
    let post_trigger_history = legacy.list_eta_history(PROJECT, "legacy-task").unwrap();
    assert!(!post_trigger_history.is_empty());
    let value = legacy
        .set_eta_bound(
            EtaBoundDraft {
                project_id: PROJECT,
                task_id: "legacy-task",
                scope: "task",
                slot: "",
                deadline_at: Some(100 + 3600),
                time_budget_seconds: None,
            },
            &legacy_clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(value.source, EtaSource::Deadline);
    assert_eq!(value.estimated_at, Some(100 + 3600));
    drop(legacy);
    let reopened = Database::open_migrated(
        &legacy_path,
        &legacy_clock,
        &mut DeterministicRandom::new(9),
    )
    .unwrap();
    match reopened.replay(PROJECT, "legacy-task", None).unwrap() {
        ReplayOutcome::Events(page) => {
            let eta: Vec<_> = page
                .events
                .iter()
                .filter(|event| event.event_type == EventType::EtaUpdated)
                .collect();
            // Only the explicit deadline change on schema 14 emitted an event;
            // the upgrade itself backfilled no ETA row or event.
            assert_eq!(eta.len(), 1);
            assert_eq!(
                page.events
                    .iter()
                    .filter(|event| event.task_id == "legacy-finish")
                    .filter(|event| event.event_type == EventType::EtaUpdated)
                    .count(),
                0
            );
            assert_eq!(eta[0].payload["source"], "deadline");
            assert_eq!(
                eta[0].payload["rounded_estimated_at"],
                json!(round_eta_to_5_min(100 + 3600))
            );
        }
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

#[test]
fn canary_absent_and_eta_writes_change_no_authority_or_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("canary.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::new([CANARY]).unwrap();
    let mut orch = open(&path, &clock);
    create(&mut orch, &clock, "task-first");
    create(&mut orch, &clock, "task-second");
    let deadline = NOW + 3600;
    orch.set_eta_bound(deadline_draft("task-second", deadline), &clock, &redactor)
        .unwrap();
    // Configuring an ETA changes no task status/version/lease and no other
    // event type is emitted.
    let second = orch.database().get_task(PROJECT, "task-second").unwrap();
    assert_eq!(second.status, TaskStatus::Queued);
    assert_eq!(second.version, 1);
    assert_eq!(second.wait_reason, None);
    assert!(
        orch.database()
            .get_lease(PROJECT, "task-second")
            .unwrap()
            .is_none()
    );
    let event_types: Vec<_> = all_events(&orch, "task-second")
        .into_iter()
        .map(|event| event.event_type)
        .collect();
    assert_eq!(
        event_types,
        vec![EventType::TaskCreated, EventType::EtaUpdated]
    );
    // FIFO order is unchanged by the ETA configuration.
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, "task-first");

    // A checkpoint carrying the canary in free text and a valid structured
    // hint stores no canary in ETA rows, events or listings.
    let mut draft = hint_draft(1, 300, "fixture-model");
    draft.goal = format!("secret {CANARY} goal");
    draft.progress = vec![format!("saw {CANARY}")];
    orch.checkpoint(PROJECT, "task-first", &draft, &clock, &redactor)
        .unwrap();
    let history = orch.list_eta_history(PROJECT, "task-first").unwrap();
    for value in &history {
        let text = serde_json::to_string(value).unwrap();
        assert!(!text.contains(CANARY));
    }
    for task in ["task-first", "task-second"] {
        for value in [
            orch.task_eta(PROJECT, task).unwrap(),
            orch.attempt_eta(PROJECT, task, 1).unwrap(),
        ] {
            assert!(!serde_json::to_string(&value).unwrap().contains(CANARY));
        }
        for event in all_events(&orch, task) {
            assert!(!event.payload.to_string().contains(CANARY));
        }
    }
    drop(orch);
    let bytes = std::fs::read(&path).unwrap();
    assert!(
        !bytes
            .windows(CANARY.len())
            .any(|window| window == CANARY.as_bytes())
    );
    let wal = Path::new(&format!("{}-wal", path.display())).to_path_buf();
    if let Ok(wal_bytes) = std::fs::read(&wal) {
        assert!(
            !wal_bytes
                .windows(CANARY.len())
                .any(|window| window == CANARY.as_bytes())
        );
    }
}

#[test]
fn reconciling_and_expired_bounds_store_unknown_never_zero() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    create(&mut orch, &clock, "task-reconcile");
    orch.set_eta_bound(budget_draft("task-reconcile", 3600), &clock, &redactor)
        .unwrap();
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, "task-reconcile");
    let payload = json!({"read": "report"});
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-reconcile",
                idem_key: "idem-reconcile",
                effect_id: "effect-reconcile",
                payload: &payload,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(
        orch.database_mut()
            .try_mark_dispatched("idem-reconcile", &clock, &redactor)
            .unwrap()
            .is_some()
    );
    clock.advance(300);
    orch.database_mut()
        .mark_effect_uncertain("idem-reconcile", "lost_confirmation", &clock, &redactor)
        .unwrap();
    assert_eq!(
        orch.database()
            .get_task(PROJECT, "task-reconcile")
            .unwrap()
            .status,
        TaskStatus::Reconciling
    );
    // The blocker regression: entering reconciling recomputes to unknown.
    assert_unknown(&orch.task_eta(PROJECT, "task-reconcile").unwrap());
    assert_unknown(&orch.attempt_eta(PROJECT, "task-reconcile", 1).unwrap());
    let task_events = scope_events(&orch, "task-reconcile", "task");
    let last = task_events.last().expect("task eta event");
    assert_eq!(last.payload["source"], "unknown");
    assert_eq!(last.payload["estimated_at"], serde_json::Value::Null);

    // A deadline that passed before the next trigger recomputes to unknown.
    create(&mut orch, &clock, "task-expired-deadline");
    orch.set_eta_bound(
        deadline_draft("task-expired-deadline", NOW + 600),
        &clock,
        &redactor,
    )
    .unwrap();
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, "task-expired-deadline");
    clock.advance(700);
    orch.checkpoint(
        PROJECT,
        "task-expired-deadline",
        &CheckpointDraft::minimal(1, "eta goal", "next"),
        &clock,
        &redactor,
    )
    .unwrap();
    let expired = orch.task_eta(PROJECT, "task-expired-deadline").unwrap();
    assert_unknown(&expired);
    assert_eq!(
        scope_events(&orch, "task-expired-deadline", "task")
            .last()
            .unwrap()
            .payload["source"],
        "unknown"
    );

    // An exhausted active-work budget recomputes to unknown, never zero.
    let created_at = NOW + 1000;
    create(&mut orch, &clock, "task-exhausted-budget");
    orch.set_eta_bound(
        budget_draft("task-exhausted-budget", 600),
        &clock,
        &redactor,
    )
    .unwrap();
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, "task-exhausted-budget");
    clock.advance(700);
    orch.checkpoint(
        PROJECT,
        "task-exhausted-budget",
        &CheckpointDraft::minimal(1, "eta goal", "next"),
        &clock,
        &redactor,
    )
    .unwrap();
    let exhausted = orch.task_eta(PROJECT, "task-exhausted-budget").unwrap();
    assert_unknown(&exhausted);
    assert!(exhausted.computed_at >= created_at);
    assert_eq!(
        scope_events(&orch, "task-exhausted-budget", "task")
            .last()
            .unwrap()
            .payload["source"],
        "unknown"
    );
}

#[test]
fn agent_hint_keeps_its_attempt_reference_across_retry() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    create(&mut orch, &clock, "task-retry-hint");
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    orch.checkpoint(
        PROJECT,
        "task-retry-hint",
        &hint_draft(1, 900, "model-one"),
        &clock,
        &redactor,
    )
    .unwrap();
    let task_value = orch.task_eta(PROJECT, "task-retry-hint").unwrap();
    assert_eq!(task_value.agent_hint.as_ref().unwrap().attempt, 1);
    assert_eq!(task_value.agent_hint.as_ref().unwrap().model, "model-one");
    let attempt_one = orch.attempt_eta(PROJECT, "task-retry-hint", 1).unwrap();
    assert_eq!(attempt_one.agent_hint.as_ref().unwrap().attempt, 1);

    // Fail the attempt and retry: the old hint must not be re-attached to
    // attempt 2.
    let lease = claim.lease.clone();
    let finish_version = task_version(&orch, "task-retry-hint");
    orch.finish(
        &impkeeper_orchestrator::FinishRequest {
            project_id: PROJECT,
            task_id: "task-retry-hint",
            expected_version: finish_version,
            proof: LeaseProof {
                owner: &lease.owner,
                lease_epoch: lease.lease_epoch,
            },
            outcome: FinishOutcome::Failed {
                reason: "fixture_failure",
            },
        },
        &clock,
        &redactor,
    )
    .unwrap();
    let version = task_version(&orch, "task-retry-hint");
    orch.retry(PROJECT, "task-retry-hint", version, None, &clock, &redactor)
        .unwrap();
    let queued = orch.task_eta(PROJECT, "task-retry-hint").unwrap();
    assert_eq!(queued.agent_hint, None);
    assert_unknown(&orch.attempt_eta(PROJECT, "task-retry-hint", 1).unwrap());
    let attempt_two = orch.attempt_eta(PROJECT, "task-retry-hint", 2).unwrap();
    assert_unknown(&attempt_two);
    assert_eq!(attempt_two.agent_hint, None);

    // A new checkpoint in attempt 2 records a fresh hint with its own
    // reference; attempt 1 stays unknown without a hint.
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.attempt, 2);
    assert_eq!(
        orch.attempt_eta(PROJECT, "task-retry-hint", 2)
            .unwrap()
            .agent_hint,
        None
    );
    orch.checkpoint(
        PROJECT,
        "task-retry-hint",
        &hint_draft(2, 1200, "model-two"),
        &clock,
        &redactor,
    )
    .unwrap();
    let attempt_two = orch.attempt_eta(PROJECT, "task-retry-hint", 2).unwrap();
    assert_eq!(attempt_two.agent_hint.as_ref().unwrap().attempt, 2);
    assert_eq!(attempt_two.agent_hint.as_ref().unwrap().model, "model-two");
    assert_eq!(
        attempt_two.agent_hint.as_ref().unwrap().remaining_seconds,
        1200
    );
    let attempt_one = orch.attempt_eta(PROJECT, "task-retry-hint", 1).unwrap();
    assert_unknown(&attempt_one);
    assert_eq!(attempt_one.agent_hint, None);
    let task_value = orch.task_eta(PROJECT, "task-retry-hint").unwrap();
    assert_eq!(task_value.agent_hint.as_ref().unwrap().attempt, 2);
}

#[test]
fn eta_redaction_fails_closed_without_partial_writes() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    create(&mut orch, &clock, "task-redact");
    let history_before = orch.list_eta_history(PROJECT, "task-redact").unwrap().len();
    let error = orch
        .set_eta_bound(
            deadline_draft("task-redact", NOW + 3600),
            &clock,
            &FailingRedactor,
        )
        .unwrap_err();
    assert_eq!(error.label(), "eta_redaction");
    assert_unknown(&orch.task_eta(PROJECT, "task-redact").unwrap());
    assert_eq!(
        orch.list_eta_history(PROJECT, "task-redact").unwrap().len(),
        history_before
    );
    assert!(eta_events(&orch, "task-redact").is_empty());

    // A redactor that would change a slot token fails closed and rolls back
    // the bound and event.
    let first = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(first.task.task_id, "task-redact");
    create(&mut orch, &clock, "task-redact-slot");
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, "task-redact-slot");
    let fence = DelegationFence::from_claim(&claim).unwrap();
    orch.database_mut()
        .start_delegation(fence, "slotsecret1", true, &clock)
        .unwrap();
    let slot_redactor = Redactor::new(["slotsecret1"]).unwrap();
    let error = orch
        .set_eta_bound(
            EtaBoundDraft {
                project_id: PROJECT,
                task_id: "task-redact-slot",
                scope: "slot",
                slot: "slotsecret1",
                deadline_at: Some(NOW + 3600),
                time_budget_seconds: None,
            },
            &clock,
            &slot_redactor,
        )
        .unwrap_err();
    assert_eq!(error.label(), "eta_redaction");
    assert_unknown(
        &orch
            .slot_eta(PROJECT, "task-redact-slot", "slotsecret1")
            .unwrap(),
    );
    assert!(eta_events(&orch, "task-redact-slot").is_empty());
    for value in orch.list_eta_history(PROJECT, "task-redact-slot").unwrap() {
        assert!(
            !serde_json::to_string(&value)
                .unwrap()
                .contains("slotsecret1")
        );
    }
}

#[test]
fn slot_time_budget_excludes_queued_gap_and_settles_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    create(&mut orch, &clock, "task-slot-budget");
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    let fence = DelegationFence::from_claim(&claim).unwrap();
    orch.database_mut()
        .start_delegation(fence, "slot-a", false, &clock)
        .unwrap();
    let value = orch
        .set_eta_bound(
            EtaBoundDraft {
                project_id: PROJECT,
                task_id: "task-slot-budget",
                scope: "slot",
                slot: "slot-a",
                deadline_at: None,
                time_budget_seconds: Some(1000),
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(value.source, EtaSource::Deadline);
    assert_eq!(value.estimated_at, Some(NOW + 1000));
    assert_eq!(
        orch.task_eta(PROJECT, "task-slot-budget")
            .unwrap()
            .estimated_at,
        Some(NOW + 1000)
    );

    // 400 s of active work keep the absolute upper bound stable.
    clock.advance(400);
    orch.checkpoint(
        PROJECT,
        "task-slot-budget",
        &CheckpointDraft::minimal(1, "eta goal", "next"),
        &clock,
        &redactor,
    )
    .unwrap();
    assert_eq!(
        orch.slot_eta(PROJECT, "task-slot-budget", "slot-a")
            .unwrap()
            .estimated_at,
        Some(NOW + 1000)
    );

    // Pause, resume and a 300 s queued gap before the next claim consume no
    // active-work budget.
    orch.pause(
        PROJECT,
        "task-slot-budget",
        task_version(&orch, "task-slot-budget"),
        &CheckpointDraft::minimal(2, "eta goal", "after resume"),
        &clock,
        &redactor,
    )
    .unwrap();
    assert_unknown(
        &orch
            .slot_eta(PROJECT, "task-slot-budget", "slot-a")
            .unwrap(),
    );
    clock.advance(500);
    orch.resume(
        PROJECT,
        "task-slot-budget",
        task_version(&orch, "task-slot-budget"),
        &clock,
        &redactor,
    )
    .unwrap();
    clock.advance(300);
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, "task-slot-budget");
    let slot_value = orch
        .slot_eta(PROJECT, "task-slot-budget", "slot-a")
        .unwrap();
    assert_eq!(slot_value.source, EtaSource::Deadline);
    // now = NOW + 1200 and 600 of the 1000 s budget remain; charging the
    // queued gap would have produced NOW + 1500.
    assert_eq!(slot_value.estimated_at, Some(NOW + 1200 + 600));
    assert_eq!(
        orch.task_eta(PROJECT, "task-slot-budget")
            .unwrap()
            .estimated_at,
        Some(NOW + 1200 + 600)
    );

    // After the pause/resume the original slot fence is no longer current, so
    // the trusted-host reconciliation settles the interrupted slot; settlement
    // becomes visible at the next task-level trigger (checkpoint).
    orch.database_mut()
        .reconcile_delegation(
            PROJECT,
            "task-slot-budget",
            "slot-a",
            DelegationState::Verified,
            &clock,
        )
        .unwrap();
    orch.checkpoint(
        PROJECT,
        "task-slot-budget",
        &CheckpointDraft::minimal(3, "eta goal", "done"),
        &clock,
        &redactor,
    )
    .unwrap();
    assert_unknown(
        &orch
            .slot_eta(PROJECT, "task-slot-budget", "slot-a")
            .unwrap(),
    );
    assert_unknown(&orch.task_eta(PROJECT, "task-slot-budget").unwrap());
}

#[test]
fn task_bound_precedes_children_and_history_is_bounded_ordered() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    create(&mut orch, &clock, "task-precedence");
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    let fence = DelegationFence::from_claim(&claim).unwrap();
    orch.database_mut()
        .start_delegation(fence, "slot-a", true, &clock)
        .unwrap();
    let task_deadline = NOW + 2000;
    let slot_deadline = NOW + 5000;
    orch.set_eta_bound(
        deadline_draft("task-precedence", task_deadline),
        &clock,
        &redactor,
    )
    .unwrap();
    orch.set_eta_bound(
        EtaBoundDraft {
            project_id: PROJECT,
            task_id: "task-precedence",
            scope: "slot",
            slot: "slot-a",
            deadline_at: Some(slot_deadline),
            time_budget_seconds: None,
        },
        &clock,
        &redactor,
    )
    .unwrap();
    // The configured task bound wins even though the child bound is later.
    assert_eq!(
        orch.task_eta(PROJECT, "task-precedence")
            .unwrap()
            .estimated_at,
        Some(task_deadline)
    );
    assert_eq!(
        orch.slot_eta(PROJECT, "task-precedence", "slot-a")
            .unwrap()
            .estimated_at,
        Some(slot_deadline)
    );

    // History is bounded to the 64 most recent rows, oldest first.
    create(&mut orch, &clock, "task-history");
    for step in 1..=70_i64 {
        orch.set_eta_bound(
            deadline_draft("task-history", NOW + 600 * step),
            &clock,
            &redactor,
        )
        .unwrap();
    }
    let history = orch.list_eta_history(PROJECT, "task-history").unwrap();
    assert_eq!(history.len(), 64);
    assert_eq!(history.first().unwrap().estimated_at, Some(NOW + 600 * 7));
    assert_eq!(history.last().unwrap().estimated_at, Some(NOW + 600 * 70));
    for pair in history.windows(2) {
        assert!(
            pair[0].estimated_at.unwrap() < pair[1].estimated_at.unwrap(),
            "history must be oldest first"
        );
    }
}

#[test]
fn storage_boundary_rejects_missing_task_and_bad_model() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    let missing = orch
        .set_eta_bound(
            deadline_draft("does-not-exist", NOW + 3600),
            &clock,
            &redactor,
        )
        .unwrap_err();
    assert_eq!(missing.label(), "task_not_found");
    create(&mut orch, &clock, "task-bad-model");
    let raw_state = json!({
        "schema_version": 1,
        "step": 1,
        "goal": "goal",
        "next_step": "next",
        "agent_estimate": {"remaining_seconds": 60, "model": "bad model"}
    });
    let error = orch
        .database_mut()
        .save_checkpoint(PROJECT, "task-bad-model", 1, &raw_state, &clock, &redactor)
        .unwrap_err();
    assert!(matches!(error, StorageError::Eta("eta_model")));
}

#[test]
fn redaction_checked_even_without_event_and_updated_at_is_config_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&path, &clock);
    create(&mut orch, &clock, "task-noemit");
    let deadline = NOW + 3600;
    orch.set_eta_bound(deadline_draft("task-noemit", deadline), &clock, &redactor)
        .unwrap();
    let history_before = orch.list_eta_history(PROJECT, "task-noemit").unwrap().len();
    let events_before = eta_events(&orch, "task-noemit").len();
    // Same rounded value and source: no event and no new row, but a failing
    // redactor still fails closed.
    let error = orch
        .set_eta_bound(
            deadline_draft("task-noemit", deadline + 20),
            &clock,
            &FailingRedactor,
        )
        .unwrap_err();
    assert_eq!(error.label(), "eta_redaction");
    assert_eq!(
        orch.list_eta_history(PROJECT, "task-noemit").unwrap().len(),
        history_before
    );
    assert_eq!(eta_events(&orch, "task-noemit").len(), events_before);
    // A same-grid bound change that only updates the exact estimate is also
    // redaction-checked before its snapshot row is written.
    let error = orch
        .set_eta_bound(
            deadline_draft("task-noemit", deadline + 20),
            &clock,
            &FailingRedactor,
        )
        .unwrap_err();
    assert_eq!(error.label(), "eta_redaction");
    assert_eq!(
        orch.task_eta(PROJECT, "task-noemit").unwrap().estimated_at,
        Some(deadline)
    );

    // updated_at stays at the configuration time while active accounting runs.
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, "task-noemit");
    clock.advance(400);
    orch.checkpoint(
        PROJECT,
        "task-noemit",
        &CheckpointDraft::minimal(1, "eta goal", "next"),
        &clock,
        &redactor,
    )
    .unwrap();
    let raw = Connection::open(&path).unwrap();
    let (updated_at, active_seconds): (i64, i64) = raw
        .query_row(
            "SELECT updated_at, active_seconds FROM eta_bounds
             WHERE project_id = ?1 AND task_id = ?2 AND scope = 'task' AND slot = ''",
            rusqlite::params![PROJECT, "task-noemit"],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(updated_at, NOW);
    assert_eq!(active_seconds, 400);
}

#[test]
fn overlong_slot_token_is_never_persisted_and_counts_as_unbounded() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    create(&mut orch, &clock, "task-long-slot");
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    let fence = DelegationFence::from_claim(&claim).unwrap();
    let long_slot = "s".repeat(65);
    orch.database_mut()
        .start_delegation(fence, &long_slot, true, &clock)
        .unwrap();
    // Configuring an ETA bound for the overlong slot is refused by the scope
    // token bound.
    let refused = orch
        .set_eta_bound(
            EtaBoundDraft {
                project_id: PROJECT,
                task_id: "task-long-slot",
                scope: "slot",
                slot: &long_slot,
                deadline_at: Some(NOW + 3600),
                time_budget_seconds: None,
            },
            &clock,
            &redactor,
        )
        .unwrap_err();
    assert_eq!(refused.label(), "eta_scope");
    // A task checkpoint recomputes: the overlong slot is skipped (no ETA row
    // or event carries its id) and counts as an unbounded child.
    orch.checkpoint(
        PROJECT,
        "task-long-slot",
        &CheckpointDraft::minimal(1, "eta goal", "next"),
        &clock,
        &redactor,
    )
    .unwrap();
    assert_unknown(&orch.task_eta(PROJECT, "task-long-slot").unwrap());
    for value in orch.list_eta_history(PROJECT, "task-long-slot").unwrap() {
        assert!(!serde_json::to_string(&value).unwrap().contains(&long_slot));
    }
    for event in all_events(&orch, "task-long-slot") {
        assert!(!event.payload.to_string().contains(&long_slot));
    }
    // A configured task bound still governs the task scope.
    orch.set_eta_bound(
        deadline_draft("task-long-slot", NOW + 4000),
        &clock,
        &redactor,
    )
    .unwrap();
    assert_eq!(
        orch.task_eta(PROJECT, "task-long-slot")
            .unwrap()
            .estimated_at,
        Some(NOW + 4000)
    );
    assert_unknown(
        &orch
            .slot_eta(PROJECT, "task-long-slot", &long_slot)
            .unwrap(),
    );
}

#[test]
fn restart_does_not_inherit_hint_and_schema13_skips_malformed_hint() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&dir.path().join("db.sqlite"), &clock);
    create(&mut orch, &clock, "task-restart-hint");
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    orch.checkpoint(
        PROJECT,
        "task-restart-hint",
        &hint_draft(1, 600, "model-one"),
        &clock,
        &redactor,
    )
    .unwrap();
    let lease = claim.lease.clone();
    let version = task_version(&orch, "task-restart-hint");
    orch.finish(
        &impkeeper_orchestrator::FinishRequest {
            project_id: PROJECT,
            task_id: "task-restart-hint",
            expected_version: version,
            proof: LeaseProof {
                owner: &lease.owner,
                lease_epoch: lease.lease_epoch,
            },
            outcome: FinishOutcome::Failed {
                reason: "fixture_failure",
            },
        },
        &clock,
        &redactor,
    )
    .unwrap();
    let version = task_version(&orch, "task-restart-hint");
    orch.restart(
        PROJECT,
        "task-restart-hint",
        version,
        &json!({"model": "restarted-model"}),
        &clock,
        &redactor,
    )
    .unwrap();
    let queued = orch.task_eta(PROJECT, "task-restart-hint").unwrap();
    assert_eq!(queued.agent_hint, None);
    assert_unknown(&orch.attempt_eta(PROJECT, "task-restart-hint", 2).unwrap());
    assert_eq!(
        orch.attempt_eta(PROJECT, "task-restart-hint", 2)
            .unwrap()
            .agent_hint,
        None
    );

    // Schema-13 pre-migration checkpoints skip ETA hint validation silently
    // even when the state carries a malformed agent_estimate key.
    let legacy_dir = tempfile::tempdir().unwrap();
    let legacy_path = legacy_dir.path().join("legacy.sqlite");
    let raw = Connection::open(&legacy_path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 13) {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    raw.execute_batch(
        "INSERT INTO tasks (task_id, project_id, status, step, version, wait_reason, updated_at, resume_policy, attempt, lease_epoch)
         VALUES ('legacy-hint', 'project', 'queued', 0, 1, NULL, 100, 'auto', 1, 0);
         INSERT INTO task_attempts (attempt_id, project_id, task_id, attempt_number, mode, settings_json, created_at, ended_at)
         VALUES ('legacy-hint-a1', 'project', 'legacy-hint', 1, 'initial', '{}', 100, NULL);",
    )
    .unwrap();
    drop(raw);
    let legacy_clock = FixedClock::new(100);
    let mut legacy = Database::open(&legacy_path).unwrap();
    let malformed = json!({
        "schema_version": 1,
        "step": 1,
        "goal": "legacy",
        "next_step": "next",
        "agent_estimate": {"remaining_seconds": 0, "model": "bad model"}
    });
    legacy
        .save_checkpoint(
            PROJECT,
            "legacy-hint",
            1,
            &malformed,
            &legacy_clock,
            &redactor,
        )
        .expect("schema-13 checkpoint skips ETA hint validation");
    legacy.migrate(&legacy_clock).unwrap();
    // After the upgrade the same malformed hint fails closed.
    let error = legacy
        .save_checkpoint(
            PROJECT,
            "legacy-hint",
            2,
            &malformed,
            &legacy_clock,
            &redactor,
        )
        .unwrap_err();
    assert!(matches!(error, StorageError::Eta("eta_estimate_bounds")));
}

#[test]
fn attempt_and_slot_eta_history_rows_are_ordered_labelled_and_persist() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history-scopes.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let deadline = NOW + 7200;
    let slot_deadline = NOW + 5000;
    let expected_attempts;
    let expected_slots;
    {
        let mut orch = open(&path, &clock);
        create(&mut orch, &clock, "task-scope-history");
        orch.set_eta_bound(
            deadline_draft("task-scope-history", deadline),
            &clock,
            &redactor,
        )
        .unwrap();
        let claim = orch
            .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
            .unwrap()
            .unwrap();
        assert_eq!(claim.task.task_id, "task-scope-history");
        // Pause suppresses the running attempt to unknown; resume to queued
        // keeps the attempt unknown until the task is actively executing again.
        let version = task_version(&orch, "task-scope-history");
        orch.pause(
            PROJECT,
            "task-scope-history",
            version,
            &CheckpointDraft::minimal(1, "eta goal", "pause"),
            &clock,
            &redactor,
        )
        .unwrap();
        let version = task_version(&orch, "task-scope-history");
        orch.resume(PROJECT, "task-scope-history", version, &clock, &redactor)
            .unwrap();
        let claim = orch
            .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
            .unwrap()
            .unwrap();
        assert_eq!(claim.task.task_id, "task-scope-history");
        let fence = DelegationFence::from_claim(&claim).unwrap();
        // An open slot gets its own deadline row; settling it and triggering
        // recomputation records the slot unknown.
        orch.database_mut()
            .start_delegation(fence, "slot-a", false, &clock)
            .unwrap();
        orch.set_eta_bound(
            EtaBoundDraft {
                project_id: PROJECT,
                task_id: "task-scope-history",
                scope: "slot",
                slot: "slot-a",
                deadline_at: Some(slot_deadline),
                time_budget_seconds: None,
            },
            &clock,
            &redactor,
        )
        .unwrap();
        orch.database_mut()
            .settle_delegation(fence, "slot-a", DelegationState::Verified, &clock)
            .unwrap();
        orch.checkpoint(
            PROJECT,
            "task-scope-history",
            &CheckpointDraft::minimal(2, "eta goal", "after settle"),
            &clock,
            &redactor,
        )
        .unwrap();
        let history = orch
            .list_eta_history(PROJECT, "task-scope-history")
            .unwrap();
        let attempts: Vec<EtaValue> = history
            .iter()
            .filter(|value| value.scope.as_str() == "attempt" && value.scope_ref == "1")
            .cloned()
            .collect();
        let slots: Vec<EtaValue> = history
            .iter()
            .filter(|value| value.scope.as_str() == "slot" && value.scope_ref == "slot-a")
            .cloned()
            .collect();
        assert_eq!(
            attempts
                .iter()
                .map(|value| value.source)
                .collect::<Vec<_>>(),
            vec![
                EtaSource::Unknown,
                EtaSource::Deadline,
                EtaSource::Unknown,
                EtaSource::Deadline
            ]
        );
        assert_eq!(
            slots.iter().map(|value| value.source).collect::<Vec<_>>(),
            vec![EtaSource::Deadline, EtaSource::Unknown]
        );
        for value in &attempts {
            let expected = if value.source == EtaSource::Deadline {
                Some(deadline)
            } else {
                None
            };
            assert_eq!(value.estimated_at, expected);
            assert_eq!(value.rounded_estimated_at, expected);
            assert_eq!(value.scope_ref, "1");
        }
        for value in &slots {
            let expected = if value.source == EtaSource::Deadline {
                Some(slot_deadline)
            } else {
                None
            };
            assert_eq!(value.estimated_at, expected);
            assert_eq!(value.rounded_estimated_at, expected.map(round_eta_to_5_min));
            assert_eq!(value.scope_ref, "slot-a");
        }
        assert_eq!(
            orch.attempt_eta(PROJECT, "task-scope-history", 1).unwrap(),
            attempts[attempts.len() - 1]
        );
        assert_eq!(
            orch.slot_eta(PROJECT, "task-scope-history", "slot-a")
                .unwrap(),
            slots[slots.len() - 1]
        );
        expected_attempts = attempts;
        expected_slots = slots;
    }
    let reopened = open(&path, &clock);
    let history = reopened
        .list_eta_history(PROJECT, "task-scope-history")
        .unwrap();
    let attempts: Vec<EtaValue> = history
        .iter()
        .filter(|value| value.scope.as_str() == "attempt" && value.scope_ref == "1")
        .cloned()
        .collect();
    let slots: Vec<EtaValue> = history
        .iter()
        .filter(|value| value.scope.as_str() == "slot" && value.scope_ref == "slot-a")
        .cloned()
        .collect();
    assert_eq!(attempts, expected_attempts);
    assert_eq!(slots, expected_slots);
    assert_eq!(
        reopened
            .attempt_eta(PROJECT, "task-scope-history", 1)
            .unwrap(),
        expected_attempts[expected_attempts.len() - 1]
    );
    assert_eq!(
        reopened
            .slot_eta(PROJECT, "task-scope-history", "slot-a")
            .unwrap(),
        expected_slots[expected_slots.len() - 1]
    );
}

#[test]
fn attempt_history_reads_back_in_order_across_a_retry_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("attempt-retry-history.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let deadline = NOW + 7200;
    let expected;
    {
        let mut orch = open(&path, &clock);
        create(&mut orch, &clock, "task-attempt-retry");
        orch.set_eta_bound(
            deadline_draft("task-attempt-retry", deadline),
            &clock,
            &redactor,
        )
        .unwrap();
        let claim = orch
            .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
            .unwrap()
            .unwrap();
        assert_eq!(claim.task.task_id, "task-attempt-retry");
        assert_eq!(claim.task.attempt, 1);
        assert_eq!(
            orch.attempt_eta(PROJECT, "task-attempt-retry", 1)
                .unwrap()
                .estimated_at,
            Some(deadline)
        );
        // Fail attempt 1 and retry: attempt 2 opens queued, the previous
        // attempt is recorded unknown, and claiming attempt 2 records its own
        // deadline row.
        let version = task_version(&orch, "task-attempt-retry");
        let lease = claim.lease.clone();
        orch.finish(
            &impkeeper_orchestrator::FinishRequest {
                project_id: PROJECT,
                task_id: "task-attempt-retry",
                expected_version: version,
                proof: LeaseProof {
                    owner: &lease.owner,
                    lease_epoch: lease.lease_epoch,
                },
                outcome: FinishOutcome::Failed {
                    reason: "fixture_failure",
                },
            },
            &clock,
            &redactor,
        )
        .unwrap();
        let version = task_version(&orch, "task-attempt-retry");
        orch.retry(
            PROJECT,
            "task-attempt-retry",
            version,
            None,
            &clock,
            &redactor,
        )
        .unwrap();
        assert_unknown(&orch.attempt_eta(PROJECT, "task-attempt-retry", 1).unwrap());
        let claim = orch
            .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
            .unwrap()
            .unwrap();
        assert_eq!(claim.task.attempt, 2);
        let rows: Vec<(String, EtaSource)> = orch
            .list_eta_history(PROJECT, "task-attempt-retry")
            .unwrap()
            .into_iter()
            .filter(|value| value.scope.as_str() == "attempt")
            .map(|value| (value.scope_ref, value.source))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("1".to_string(), EtaSource::Unknown),
                ("1".to_string(), EtaSource::Deadline),
                ("1".to_string(), EtaSource::Unknown),
                ("2".to_string(), EtaSource::Unknown),
                ("2".to_string(), EtaSource::Deadline),
            ]
        );
        let attempt_two = orch.attempt_eta(PROJECT, "task-attempt-retry", 2).unwrap();
        assert_eq!(attempt_two.source, EtaSource::Deadline);
        assert_eq!(attempt_two.estimated_at, Some(deadline));
        expected = rows;
    }
    let reopened = open(&path, &clock);
    let rows: Vec<(String, EtaSource)> = reopened
        .list_eta_history(PROJECT, "task-attempt-retry")
        .unwrap()
        .into_iter()
        .filter(|value| value.scope.as_str() == "attempt")
        .map(|value| (value.scope_ref, value.source))
        .collect();
    assert_eq!(rows, expected);
}

#[test]
fn quota_wait_excludes_wait_time_from_active_work_budget() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("quota-budget.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&path, &clock);
    create(&mut orch, &clock, "task-quota-budget");
    let budget = 1000;
    let configured = orch
        .set_eta_bound(budget_draft("task-quota-budget", budget), &clock, &redactor)
        .unwrap();
    assert_eq!(configured.estimated_at, Some(NOW + budget));
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, "task-quota-budget");
    clock.advance(200);
    orch.checkpoint(
        PROJECT,
        "task-quota-budget",
        &CheckpointDraft::minimal(1, "eta goal", "before quota wait"),
        &clock,
        &redactor,
    )
    .unwrap();
    let reset_at = clock.now_unix_seconds() + 5000;
    let version = task_version(&orch, "task-quota-budget");
    let waited = orch
        .wait_for_quota(
            QuotaWaitDraft {
                project_id: PROJECT,
                task_id: "task-quota-budget",
                expected_version: version,
                reason: WaitReason::Quota,
                resume_policy: ResumePolicy::Auto,
                next_eligible_at: Some(reset_at),
                wait_source: "reported_reset",
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(waited.status, TaskStatus::WaitingForQuota);
    assert_unknown(&orch.task_eta(PROJECT, "task-quota-budget").unwrap());
    clock.advance(5000); // the whole quota wait elapsed
    let version = task_version(&orch, "task-quota-budget");
    orch.resume(PROJECT, "task-quota-budget", version, &clock, &redactor)
        .unwrap();
    // 10_000 seconds passed in opening plus the 5_000-second wait; only the
    // 200 active seconds reduce the budget.
    let resumed = orch.task_eta(PROJECT, "task-quota-budget").unwrap();
    assert_eq!(resumed.source, EtaSource::Deadline);
    assert_eq!(resumed.estimated_at, Some(reset_at + (budget - 200)));
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, "task-quota-budget");
    clock.advance(300);
    orch.checkpoint(
        PROJECT,
        "task-quota-budget",
        &CheckpointDraft::minimal(2, "eta goal", "after quota wait"),
        &clock,
        &redactor,
    )
    .unwrap();
    let value = orch.task_eta(PROJECT, "task-quota-budget").unwrap();
    assert_eq!(value.source, EtaSource::Deadline);
    assert_eq!(value.estimated_at, Some(reset_at + (budget - 200)));
    let raw = Connection::open(&path).unwrap();
    let active_seconds: i64 = raw
        .query_row(
            "SELECT active_seconds FROM eta_bounds
             WHERE project_id = ?1 AND task_id = ?2 AND scope = 'task' AND slot = ''",
            rusqlite::params![PROJECT, "task-quota-budget"],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(active_seconds, 500);
}
