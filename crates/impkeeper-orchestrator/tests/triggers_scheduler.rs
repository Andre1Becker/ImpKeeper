use std::path::Path;
mod support;
use std::sync::{Arc, Barrier};

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::event::EventType;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::TaskStatus;
use impkeeper_orchestrator::{
    CheckpointDraft, MissedPolicy, Orchestrator, OrchestratorError, TriggerControl, TriggerDraft,
    TriggerKind, TriggerOutcome, TriggerPlan, TriggerPlanOutcome, TriggerState,
    TriggerUpdateRequest,
};
use impkeeper_storage::{Database, LeaseProof, MIGRATIONS, StorageError, trigger_task_id};
use rusqlite::{Connection, params};

const PROJECT: &str = "project";
const OTHER: &str = "other-project";
const NOW: i64 = 1_774_699_200; // 2026-03-28T12:00:00Z
const SLOT_0900_UTC: i64 = 1_774_861_200; // 2026-03-30T09:00:00Z
const SPRING_GAP: i64 = 1_774_747_800; // 2026-03-29T01:30:00Z (02:30 Europe/Berlin gap)
const SPRING_NEXT_DAY: i64 = 1_774_830_600; // 2026-03-30T00:30:00Z (02:30 CEST)
const FOLD_EARLIER: i64 = 1_792_888_200; // 2026-10-25T00:30:00Z (02:30 CEST)
const FOLD_LATER: i64 = 1_792_891_800; // 2026-10-25T01:30:00Z (02:30 CET)

fn open_orch(path: &Path, clock: &FixedClock) -> Orchestrator {
    let mut orch = Orchestrator::open(path, clock, &mut DeterministicRandom::new(7))
        .expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn label<T>(result: Result<T, OrchestratorError>) -> String {
    match result {
        Ok(_) => "ok".to_string(),
        Err(error) => error.label().to_string(),
    }
}

fn one_time_draft<'a>(
    trigger_id: &'a str,
    date: &'a str,
    time: &'a str,
    timezone: &'a str,
    missed_policy: MissedPolicy,
) -> TriggerDraft<'a> {
    TriggerDraft {
        trigger_id,
        kind: TriggerKind::OneTime,
        timezone,
        local_date: Some(date),
        local_time: Some(time),
        interval_seconds: None,
        window_start: None,
        window_end: None,
        missed_policy,
        template: "run scheduled goal",
        budget_tokens: None,
        tokens_per_firing: None,
        deadline_seconds: None,
    }
}

fn recurring_draft<'a>(
    trigger_id: &'a str,
    time: &'a str,
    timezone: &'a str,
    missed_policy: MissedPolicy,
) -> TriggerDraft<'a> {
    TriggerDraft {
        trigger_id,
        kind: TriggerKind::Recurring,
        timezone,
        local_date: None,
        local_time: Some(time),
        interval_seconds: None,
        window_start: None,
        window_end: None,
        missed_policy,
        template: "run recurring goal",
        budget_tokens: None,
        tokens_per_firing: None,
        deadline_seconds: None,
    }
}

fn interval_draft(
    trigger_id: &str,
    interval_seconds: i64,
    missed_policy: MissedPolicy,
) -> TriggerDraft<'_> {
    TriggerDraft {
        trigger_id,
        kind: TriggerKind::Interval,
        timezone: "UTC",
        local_date: None,
        local_time: None,
        interval_seconds: Some(interval_seconds),
        window_start: None,
        window_end: None,
        missed_policy,
        template: "run interval goal",
        budget_tokens: None,
        tokens_per_firing: None,
        deadline_seconds: None,
    }
}

fn activate(orch: &mut Orchestrator, clock: &FixedClock, trigger_id: &str, version: u32) {
    orch.activate_trigger(
        TriggerControl {
            project_id: PROJECT,
            trigger_id,
            expected_version: version,
            actor: "owner",
        },
        clock,
    )
    .expect("activate trigger");
}

fn update_request<'a>(
    trigger_id: &'a str,
    expected_version: u32,
    actor: &'a str,
) -> TriggerUpdateRequest<'a> {
    TriggerUpdateRequest {
        project_id: PROJECT,
        trigger_id,
        expected_version,
        actor,
    }
}

#[test]
fn triggers_start_disabled_and_fire_once_only_after_explicit_activation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("triggers.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);

    let draft = one_time_draft("goal", "2026-03-30", "09:00", "UTC", MissedPolicy::Skip);
    let created = orch
        .create_trigger(PROJECT, &draft, &clock, &redactor)
        .expect("create trigger");
    assert_eq!(created.state, TriggerState::Disabled);
    assert_eq!(created.version, 1);
    assert_eq!(created.last_slot, None);
    assert_eq!(created.actor, None);
    assert_eq!(created.timezone, "UTC");

    // Disabled triggers never fire before or after a restart.
    assert!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("tick")
            .is_empty()
    );
    assert!(
        orch.database()
            .list_tasks(PROJECT)
            .expect("tasks")
            .is_empty()
    );
    drop(orch);
    let mut orch = open_orch(&path, &clock);
    clock.set(SLOT_0900_UTC);
    assert!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("tick after restart")
            .is_empty()
    );
    let unchanged = orch.get_trigger(PROJECT, "goal").expect("trigger");
    assert_eq!(unchanged.state, TriggerState::Disabled);
    assert_eq!(unchanged.version, 1);
    assert_eq!(unchanged.last_slot, None);
    assert!(
        orch.database()
            .list_tasks(PROJECT)
            .expect("tasks")
            .is_empty()
    );
    assert!(
        orch.list_trigger_firings(PROJECT, "goal")
            .expect("history")
            .is_empty()
    );

    let plan = orch
        .dry_run_triggers(PROJECT, SLOT_0900_UTC)
        .expect("dry run");
    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].outcome, TriggerPlanOutcome::Disabled);
    assert_eq!(plan[0].scheduled_slot, None);
    assert_eq!(
        orch.get_trigger(PROJECT, "goal").expect("trigger").version,
        1
    );

    // Activation requires the current version and a valid actor token.
    assert_eq!(
        label(orch.activate_trigger(
            TriggerControl {
                project_id: PROJECT,
                trigger_id: "goal",
                expected_version: 2,
                actor: "owner",
            },
            &clock,
        )),
        "version_conflict"
    );
    assert_eq!(
        label(orch.activate_trigger(
            TriggerControl {
                project_id: PROJECT,
                trigger_id: "goal",
                expected_version: 1,
                actor: "",
            },
            &clock,
        )),
        "trigger_actor"
    );
    assert_eq!(
        orch.get_trigger(PROJECT, "goal").expect("trigger").state,
        TriggerState::Disabled
    );
    let activated = orch
        .activate_trigger(
            TriggerControl {
                project_id: PROJECT,
                trigger_id: "goal",
                expected_version: 1,
                actor: "owner",
            },
            &clock,
        )
        .expect("activate");
    assert_eq!(activated.state, TriggerState::Enabled);
    assert_eq!(activated.version, 2);
    assert_eq!(activated.actor.as_deref(), Some("owner"));
    assert_eq!(
        label(orch.activate_trigger(
            TriggerControl {
                project_id: PROJECT,
                trigger_id: "goal",
                expected_version: 2,
                actor: "owner",
            },
            &clock,
        )),
        "trigger_already_enabled"
    );

    // Dry run predicts the firing without writing anything.
    let plan = orch
        .dry_run_triggers(PROJECT, SLOT_0900_UTC)
        .expect("dry run");
    assert_eq!(plan[0].outcome, TriggerPlanOutcome::WouldFire);
    assert_eq!(plan[0].scheduled_slot, Some(SLOT_0900_UTC));
    assert_eq!(
        orch.get_trigger(PROJECT, "goal").expect("trigger").version,
        2
    );
    assert!(
        orch.database()
            .list_tasks(PROJECT)
            .expect("tasks")
            .is_empty()
    );
    assert!(
        orch.list_trigger_firings(PROJECT, "goal")
            .expect("history")
            .is_empty()
    );

    // The explicit tick fires exactly once and creates one ordinary queued task.
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("tick");
    assert_eq!(firings.len(), 1);
    let firing = &firings[0];
    let expected_task = trigger_task_id(PROJECT, "goal", SLOT_0900_UTC);
    assert_eq!(firing.outcome, TriggerOutcome::Fired);
    assert_eq!(firing.scheduled_slot, SLOT_0900_UTC);
    assert_eq!(firing.task_id.as_deref(), Some(expected_task.as_str()));
    assert_eq!(firing.debit_tokens, 0);
    assert_eq!(firing.recorded_at, SLOT_0900_UTC);
    let tasks = orch.database().list_tasks(PROJECT).expect("tasks");
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].task_id, expected_task);
    assert_eq!(tasks[0].status, TaskStatus::Queued);
    assert_eq!(tasks[0].attempt, 1);
    assert_eq!(tasks[0].wait_reason, None);

    // A repeated tick is deduplicated: no second firing or task.
    assert!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("second tick")
            .is_empty()
    );
    assert_eq!(orch.database().list_tasks(PROJECT).expect("tasks").len(), 1);
    let after = orch.get_trigger(PROJECT, "goal").expect("trigger");
    assert_eq!(after.last_slot, Some(SLOT_0900_UTC));
    assert_eq!(after.version, 3);
    let history = orch.list_trigger_firings(PROJECT, "goal").expect("history");
    assert_eq!(history, vec![firing.clone()]);
    let plan = orch
        .dry_run_triggers(PROJECT, SLOT_0900_UTC)
        .expect("dry run");
    assert_eq!(plan[0].outcome, TriggerPlanOutcome::NoDue);

    let impkeeper_storage::ReplayOutcome::Events(page) = orch
        .database()
        .replay(PROJECT, &expected_task, None)
        .expect("replay")
    else {
        panic!("unexpected resync");
    };
    let created_event = page
        .events
        .iter()
        .find(|event| event.event_type == EventType::TaskCreated)
        .expect("task created event");
    assert_eq!(created_event.payload["trigger_id"], "goal");
    assert_eq!(created_event.payload["trigger_slot"], SLOT_0900_UTC);
    assert_eq!(created_event.payload["template"], "run scheduled goal");

    // Durable readback survives reopening.
    drop(orch);
    let mut orch = open_orch(&path, &clock);
    assert_eq!(
        orch.list_trigger_firings(PROJECT, "goal").expect("history"),
        vec![firing.clone()]
    );
    assert_eq!(
        orch.get_trigger(PROJECT, "goal").expect("trigger").version,
        3
    );

    // Pause, cancel and terminal-state refusals.
    let paused = orch
        .pause_trigger(
            TriggerControl {
                project_id: PROJECT,
                trigger_id: "goal",
                expected_version: 3,
                actor: "owner",
            },
            &clock,
        )
        .expect("pause");
    assert_eq!(paused.state, TriggerState::Disabled);
    assert_eq!(paused.version, 4);
    assert_eq!(
        label(orch.pause_trigger(
            TriggerControl {
                project_id: PROJECT,
                trigger_id: "goal",
                expected_version: 4,
                actor: "owner",
            },
            &clock,
        )),
        "trigger_not_enabled"
    );
    let cancelled = orch
        .cancel_trigger(
            TriggerControl {
                project_id: PROJECT,
                trigger_id: "goal",
                expected_version: 4,
                actor: "owner",
            },
            &clock,
        )
        .expect("cancel");
    assert_eq!(cancelled.state, TriggerState::Cancelled);
    assert_eq!(cancelled.version, 5);
    for error in [
        label(orch.activate_trigger(
            TriggerControl {
                project_id: PROJECT,
                trigger_id: "goal",
                expected_version: 5,
                actor: "owner",
            },
            &clock,
        )),
        label(orch.pause_trigger(
            TriggerControl {
                project_id: PROJECT,
                trigger_id: "goal",
                expected_version: 5,
                actor: "owner",
            },
            &clock,
        )),
        label(orch.cancel_trigger(
            TriggerControl {
                project_id: PROJECT,
                trigger_id: "goal",
                expected_version: 5,
                actor: "owner",
            },
            &clock,
        )),
    ] {
        assert_eq!(error, "trigger_cancelled");
    }
    clock.set(SLOT_0900_UTC + 100);
    assert!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("tick after cancel")
            .is_empty()
    );
    let plan = orch
        .dry_run_triggers(PROJECT, SLOT_0900_UTC + 100)
        .expect("dry run");
    assert_eq!(plan[0].outcome, TriggerPlanOutcome::Cancelled);
    assert_eq!(orch.database().list_tasks(PROJECT).expect("tasks").len(), 1);
}

#[test]
fn daylight_saving_skips_gaps_and_fires_folds_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("dst.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);

    let spring = recurring_draft("spring", "02:30", "Europe/Berlin", MissedPolicy::Skip);
    let created = orch
        .create_trigger(PROJECT, &spring, &clock, &redactor)
        .expect("create spring");
    assert_eq!(created.timezone, "Europe/Berlin");
    activate(&mut orch, &clock, "spring", 1);

    // Before the spring-forward gap slot nothing is due.
    clock.set(1_774_747_200); // 2026-03-29T01:20:00Z
    assert!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("tick before gap")
            .is_empty()
    );
    // The non-existent 02:30 local time is skipped with a fixed label and no task.
    clock.set(SPRING_GAP);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("tick at gap");
    assert_eq!(firings.len(), 1);
    assert_eq!(firings[0].outcome, TriggerOutcome::SkippedNonexistentTime);
    assert_eq!(firings[0].scheduled_slot, SPRING_GAP);
    assert_eq!(firings[0].task_id, None);
    assert!(
        orch.database()
            .list_tasks(PROJECT)
            .expect("tasks")
            .is_empty()
    );
    assert!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("repeat tick")
            .is_empty()
    );

    // Next day 02:30 CEST (00:30 UTC) fires normally.
    clock.set(SPRING_NEXT_DAY);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("tick next day");
    assert_eq!(firings.len(), 1);
    assert_eq!(firings[0].outcome, TriggerOutcome::Fired);
    assert_eq!(firings[0].scheduled_slot, SPRING_NEXT_DAY);
    assert_eq!(
        firings[0].task_id.as_deref(),
        Some(trigger_task_id(PROJECT, "spring", SPRING_NEXT_DAY).as_str())
    );
    let spring_def = orch.get_trigger(PROJECT, "spring").expect("spring trigger");
    orch.cancel_trigger(
        TriggerControl {
            project_id: PROJECT,
            trigger_id: "spring",
            expected_version: spring_def.version,
            actor: "owner",
        },
        &clock,
    )
    .expect("cancel spring trigger");

    // Fall-back ambiguity: create the recurring trigger before the transition.
    let autumn_created = FOLD_EARLIER - 45_000; // 2026-10-24T12:00:00Z
    clock.set(autumn_created);
    let autumn = recurring_draft("autumn", "02:30", "Europe/Berlin", MissedPolicy::Skip);
    orch.create_trigger(PROJECT, &autumn, &clock, &redactor)
        .expect("create autumn");
    activate(&mut orch, &clock, "autumn", 1);

    clock.set(FOLD_EARLIER - 60); // 00:29 UTC
    assert!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("tick before fold")
            .is_empty()
    );
    clock.set(FOLD_EARLIER);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("tick at earlier fold");
    assert_eq!(firings.len(), 1);
    assert_eq!(firings[0].outcome, TriggerOutcome::Fired);
    assert_eq!(firings[0].scheduled_slot, FOLD_EARLIER);
    assert!(firings[0].task_id.is_some());
    // The second occurrence at 01:30 UTC must not fire again.
    clock.set(FOLD_LATER);
    assert!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("tick at later fold")
            .is_empty()
    );
    assert_eq!(
        orch.list_trigger_firings(PROJECT, "autumn")
            .expect("history")
            .len(),
        1
    );
    assert_eq!(
        orch.get_trigger(PROJECT, "autumn")
            .expect("trigger")
            .last_slot,
        Some(FOLD_EARLIER)
    );

    // A one-time trigger inside the fold also uses the earlier occurrence once.
    clock.set(FOLD_EARLIER - 60);
    let fold_once = one_time_draft(
        "fold-once",
        "2026-10-25",
        "02:30",
        "Europe/Berlin",
        MissedPolicy::Skip,
    );
    orch.create_trigger(PROJECT, &fold_once, &clock, &redactor)
        .expect("create fold one-time");
    activate(&mut orch, &clock, "fold-once", 1);
    clock.set(FOLD_EARLIER);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("tick fold one-time");
    let fired = firings
        .iter()
        .find(|firing| firing.trigger_id == "fold-once")
        .expect("fold one-time firing");
    assert_eq!(fired.outcome, TriggerOutcome::Fired);
    assert_eq!(fired.scheduled_slot, FOLD_EARLIER);
    clock.set(FOLD_LATER);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("tick after fold one-time");
    assert!(
        firings
            .iter()
            .all(|firing| firing.trigger_id != "fold-once")
    );
    assert_eq!(
        orch.list_trigger_firings(PROJECT, "fold-once")
            .expect("history")
            .len(),
        1
    );
}

#[test]
fn interval_missed_runs_follow_skip_and_coalesce_policies_without_storms() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("interval.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);

    let skip_draft = interval_draft("skip-trigger", 60, MissedPolicy::Skip);
    orch.create_trigger(PROJECT, &skip_draft, &clock, &redactor)
        .expect("create skip trigger");
    activate(&mut orch, &clock, "skip-trigger", 1);
    let coalesce_draft = interval_draft("coalesce-trigger", 60, MissedPolicy::CoalesceOne);
    orch.create_trigger(PROJECT, &coalesce_draft, &clock, &redactor)
        .expect("create coalesce trigger");
    activate(&mut orch, &clock, "coalesce-trigger", 1);

    clock.advance(150); // due slots at NOW+60 and NOW+120
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("tick missed gap");
    assert_eq!(firings.len(), 2);
    let coalesce = firings
        .iter()
        .find(|firing| firing.trigger_id == "coalesce-trigger")
        .expect("coalesce firing");
    assert_eq!(coalesce.outcome, TriggerOutcome::FiredCoalesced);
    assert_eq!(coalesce.scheduled_slot, NOW + 120);
    assert_eq!(
        coalesce.task_id.as_deref(),
        Some(trigger_task_id(PROJECT, "coalesce-trigger", NOW + 120).as_str())
    );
    let skipped = firings
        .iter()
        .find(|firing| firing.trigger_id == "skip-trigger")
        .expect("skip firing");
    assert_eq!(skipped.outcome, TriggerOutcome::SkippedMissed);
    assert_eq!(skipped.scheduled_slot, NOW + 120);
    assert_eq!(skipped.task_id, None);
    assert_eq!(orch.database().list_tasks(PROJECT).expect("tasks").len(), 1);

    // Same clock tick is deduplicated.
    assert!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("repeat tick")
            .is_empty()
    );

    // Exactly one interval later both fire normally once.
    clock.set(NOW + 180);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("tick next slot");
    assert_eq!(firings.len(), 2);
    for trigger_id in ["skip-trigger", "coalesce-trigger"] {
        let firing = firings
            .iter()
            .find(|firing| firing.trigger_id == trigger_id)
            .expect("next slot firing");
        assert_eq!(firing.outcome, TriggerOutcome::Fired);
        assert_eq!(firing.scheduled_slot, NOW + 180);
        assert!(firing.task_id.is_some());
    }

    // History readback is bounded to the 64 most recent rows, oldest first.
    let mut final_slot = NOW + 180;
    for _ in 0..70 {
        clock.advance(60);
        final_slot += 60;
        let firings = orch
            .evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("driving tick");
        assert!(
            firings
                .iter()
                .any(|firing| firing.trigger_id == "skip-trigger")
        );
    }
    let history = orch
        .list_trigger_firings(PROJECT, "skip-trigger")
        .expect("history");
    assert_eq!(history.len(), 64);
    assert_eq!(history[0].scheduled_slot, final_slot - 63 * 60);
    assert_eq!(history[63].scheduled_slot, final_slot);
    for pair in history.windows(2) {
        assert_eq!(pair[1].scheduled_slot - pair[0].scheduled_slot, 60);
    }
}

#[test]
fn window_deadline_budget_and_cancellation_refuse_without_creating_tasks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("guards.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);

    // Window: 09:00 UTC is outside [10:00, 12:00); 10:30 is inside.
    let window_out = TriggerDraft {
        window_start: Some(600),
        window_end: Some(720),
        ..recurring_draft("window-out", "09:00", "UTC", MissedPolicy::Skip)
    };
    let window_in = TriggerDraft {
        window_start: Some(600),
        window_end: Some(720),
        ..recurring_draft("window-in", "10:30", "UTC", MissedPolicy::Skip)
    };
    orch.create_trigger(PROJECT, &window_out, &clock, &redactor)
        .expect("create window-out");
    orch.create_trigger(PROJECT, &window_in, &clock, &redactor)
        .expect("create window-in");
    activate(&mut orch, &clock, "window-out", 1);
    activate(&mut orch, &clock, "window-in", 1);
    let ten_thirty_utc = 1_774_780_200; // 2026-03-29T10:30:00Z
    clock.set(ten_thirty_utc);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("window tick");
    assert_eq!(firings.len(), 2);
    let outside = firings
        .iter()
        .find(|firing| firing.trigger_id == "window-out")
        .expect("window-out firing");
    assert_eq!(outside.outcome, TriggerOutcome::SkippedOutsideWindow);
    assert_eq!(outside.scheduled_slot, 1_774_774_800); // 09:00 UTC
    assert_eq!(outside.task_id, None);
    let inside = firings
        .iter()
        .find(|firing| firing.trigger_id == "window-in")
        .expect("window-in firing");
    assert_eq!(inside.outcome, TriggerOutcome::Fired);
    assert_eq!(inside.scheduled_slot, ten_thirty_utc);
    assert!(inside.task_id.is_some());

    // Deadline: a slot older than slot + deadline is skipped without a task.
    let deadline = TriggerDraft {
        deadline_seconds: Some(60),
        ..one_time_draft("deadline", "2026-03-30", "09:00", "UTC", MissedPolicy::Skip)
    };
    orch.create_trigger(PROJECT, &deadline, &clock, &redactor)
        .expect("create deadline");
    activate(&mut orch, &clock, "deadline", 1);
    clock.set(SLOT_0900_UTC + 61);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("deadline tick");
    let expired = firings
        .iter()
        .find(|firing| firing.trigger_id == "deadline")
        .expect("deadline firing");
    assert_eq!(expired.outcome, TriggerOutcome::SkippedDeadlinePassed);
    assert_eq!(expired.scheduled_slot, SLOT_0900_UTC);
    assert_eq!(expired.task_id, None);

    // Per-definition budget: two firings debit one token each, the third is refused.
    let budget_base = clock.now_unix_seconds();
    let budget = TriggerDraft {
        budget_tokens: Some(2),
        tokens_per_firing: Some(1),
        ..interval_draft("budget", 60, MissedPolicy::Skip)
    };
    orch.create_trigger(PROJECT, &budget, &clock, &redactor)
        .expect("create budget");
    activate(&mut orch, &clock, "budget", 1);
    clock.set(budget_base + 60);
    let first = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("budget tick 1");
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].outcome, TriggerOutcome::Fired);
    assert_eq!(first[0].debit_tokens, 1);
    clock.set(budget_base + 120);
    let second = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("budget tick 2");
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].outcome, TriggerOutcome::Fired);
    assert_eq!(second[0].debit_tokens, 1);
    let before_refusal = orch.get_trigger(PROJECT, "budget").expect("trigger");
    let plan = orch
        .dry_run_triggers(PROJECT, budget_base + 180)
        .expect("budget dry run");
    let budget_plan = plan
        .iter()
        .find(|entry| entry.trigger_id == "budget")
        .expect("budget plan");
    assert_eq!(budget_plan.outcome, TriggerPlanOutcome::WouldRefuseBudget);
    assert_eq!(budget_plan.scheduled_slot, Some(budget_base + 180));
    assert_eq!(
        orch.get_trigger(PROJECT, "budget")
            .expect("trigger")
            .version,
        before_refusal.version
    );
    clock.set(budget_base + 180);
    let third = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("budget tick 3");
    let refused = third
        .iter()
        .find(|firing| firing.trigger_id == "budget")
        .expect("budget refusal");
    assert_eq!(refused.outcome, TriggerOutcome::RefusedBudget);
    assert_eq!(refused.task_id, None);
    assert_eq!(refused.debit_tokens, 0);
    let history = orch
        .list_trigger_firings(PROJECT, "budget")
        .expect("history");
    assert_eq!(
        history
            .iter()
            .map(|firing| firing.outcome)
            .collect::<Vec<_>>(),
        vec![
            TriggerOutcome::Fired,
            TriggerOutcome::Fired,
            TriggerOutcome::RefusedBudget
        ]
    );

    // Cancellation: a cancelled trigger never fires again.
    let cancel_slot = 1_774_962_000; // 2026-03-31T13:00:00Z
    let cancelled = one_time_draft(
        "cancelled",
        "2026-03-31",
        "13:00",
        "UTC",
        MissedPolicy::Skip,
    );
    orch.create_trigger(PROJECT, &cancelled, &clock, &redactor)
        .expect("create cancelled");
    activate(&mut orch, &clock, "cancelled", 1);
    let cancel_def = orch.get_trigger(PROJECT, "cancelled").expect("trigger");
    orch.cancel_trigger(
        TriggerControl {
            project_id: PROJECT,
            trigger_id: "cancelled",
            expected_version: cancel_def.version,
            actor: "owner",
        },
        &clock,
    )
    .expect("cancel");
    clock.set(cancel_slot);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("cancel tick");
    assert!(
        firings
            .iter()
            .all(|firing| firing.trigger_id != "cancelled")
    );
    let plan = orch
        .dry_run_triggers(PROJECT, cancel_slot)
        .expect("cancel dry run");
    let cancelled_plan = plan
        .iter()
        .find(|entry| entry.trigger_id == "cancelled")
        .expect("cancelled plan");
    assert_eq!(cancelled_plan.outcome, TriggerPlanOutcome::Cancelled);

    // Only window-in plus two budget firings produced tasks.
    let tasks = orch.database().list_tasks(PROJECT).expect("tasks");
    assert_eq!(tasks.len(), 3);
    for task in &tasks {
        assert_eq!(task.status, TaskStatus::Queued);
        assert_eq!(task.wait_reason, None);
    }
    assert!(
        tasks
            .iter()
            .any(|task| task.task_id == trigger_task_id(PROJECT, "window-in", ten_thirty_utc))
    );
    assert!(tasks.iter().all(|task| {
        !task.task_id.contains("window-out")
            && !task.task_id.contains("deadline")
            && !task.task_id.contains("cancelled")
    }));
}

#[test]
fn validation_schema_upgrade_dry_run_and_canary_redaction_fail_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("validation.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);

    let valid = interval_draft("valid", 60, MissedPolicy::Skip);
    let cases: Vec<(TriggerDraft<'_>, &str)> = vec![
        (
            TriggerDraft {
                trigger_id: "",
                ..interval_draft("unused", 60, MissedPolicy::Skip)
            },
            "trigger_id",
        ),
        (
            TriggerDraft {
                trigger_id: "bad id",
                ..interval_draft("unused", 60, MissedPolicy::Skip)
            },
            "trigger_id",
        ),
        (
            TriggerDraft {
                timezone: "Not/AZone",
                ..interval_draft("tz", 60, MissedPolicy::Skip)
            },
            "trigger_timezone",
        ),
        (
            one_time_draft("bad-date", "2026-13-40", "09:00", "UTC", MissedPolicy::Skip),
            "trigger_local_date",
        ),
        (
            recurring_draft("bad-time", "24:00", "UTC", MissedPolicy::Skip),
            "trigger_local_time",
        ),
        (
            recurring_draft("plus-time", "+1:30", "UTC", MissedPolicy::Skip),
            "trigger_local_time",
        ),
        (
            one_time_draft(
                "plus-date",
                "+026-03-30",
                "09:00",
                "UTC",
                MissedPolicy::Skip,
            ),
            "trigger_local_date",
        ),
        (
            TriggerDraft {
                local_time: None,
                ..one_time_draft("no-time", "2026-03-30", "09:00", "UTC", MissedPolicy::Skip)
            },
            "trigger_local_time",
        ),
        (
            TriggerDraft {
                local_date: Some("2026-03-30"),
                ..recurring_draft("rec-date", "09:00", "UTC", MissedPolicy::Skip)
            },
            "trigger_local_time",
        ),
        (
            interval_draft("too-fast", 30, MissedPolicy::Skip),
            "trigger_interval",
        ),
        (
            TriggerDraft {
                window_start: Some(600),
                window_end: Some(600),
                ..recurring_draft("win", "09:00", "UTC", MissedPolicy::Skip)
            },
            "trigger_window",
        ),
        (
            TriggerDraft {
                window_start: Some(600),
                window_end: None,
                ..recurring_draft("half-win", "09:00", "UTC", MissedPolicy::Skip)
            },
            "trigger_window",
        ),
        (
            TriggerDraft {
                template: "",
                ..interval_draft("empty-template", 60, MissedPolicy::Skip)
            },
            "trigger_template",
        ),
        (
            TriggerDraft {
                template: "control\u{0007}chars",
                ..interval_draft("control-template", 60, MissedPolicy::Skip)
            },
            "trigger_template",
        ),
        (
            TriggerDraft {
                budget_tokens: Some(2),
                tokens_per_firing: Some(3),
                ..interval_draft("budget-high", 60, MissedPolicy::Skip)
            },
            "trigger_budget",
        ),
        (
            TriggerDraft {
                budget_tokens: Some(2),
                tokens_per_firing: None,
                ..interval_draft("budget-half", 60, MissedPolicy::Skip)
            },
            "trigger_budget",
        ),
        (
            TriggerDraft {
                deadline_seconds: Some(-1),
                ..interval_draft("deadline-neg", 60, MissedPolicy::Skip)
            },
            "trigger_deadline",
        ),
        (
            one_time_draft(
                "past-create",
                "2020-01-01",
                "09:00",
                "UTC",
                MissedPolicy::Skip,
            ),
            "trigger_past_slot",
        ),
        (
            one_time_draft(
                "now-create",
                "2026-03-28",
                "12:00",
                "UTC",
                MissedPolicy::Skip,
            ),
            "trigger_past_slot",
        ),
    ];
    for (draft, expected) in cases {
        assert_eq!(
            label(orch.create_trigger(PROJECT, &draft, &clock, &redactor)),
            expected,
            "draft {}",
            draft.trigger_id
        );
    }
    assert!(orch.list_triggers(PROJECT).expect("triggers").is_empty());
    orch.create_trigger(PROJECT, &valid, &clock, &redactor)
        .expect("valid trigger");
    assert_eq!(
        label(orch.create_trigger(PROJECT, &valid, &clock, &redactor)),
        "trigger_already_exists"
    );
    assert_eq!(
        label(orch.activate_trigger(
            TriggerControl {
                project_id: PROJECT,
                trigger_id: "valid",
                expected_version: 1,
                actor: "bad actor",
            },
            &clock,
        )),
        "trigger_actor"
    );
    assert_eq!(
        label(orch.get_trigger(PROJECT, "missing")),
        "trigger_not_found"
    );
    assert_eq!(
        label(orch.get_trigger("other-project", "valid")),
        "trigger_not_found"
    );
    assert_eq!(
        label(orch.list_trigger_firings(PROJECT, "missing")),
        "trigger_not_found"
    );

    // Template canaries are redacted at rest, in events and in the database file.
    let canary = "CANARY_TRIGGER_TEMPLATE_WP05";
    let redactor = Redactor::new([canary]).expect("redactor");
    let template = format!("run scheduled goal with secret {canary} hidden");
    let redacted_draft = TriggerDraft {
        template: &template,
        ..one_time_draft("canary", "2026-03-30", "09:00", "UTC", MissedPolicy::Skip)
    };
    let stored = orch
        .create_trigger(PROJECT, &redacted_draft, &clock, &redactor)
        .expect("create canary trigger");
    assert!(stored.template.contains("[REDACTED]"));
    assert!(!stored.template.contains(canary));
    activate(&mut orch, &clock, "canary", 1);
    clock.set(SLOT_0900_UTC);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("canary tick");
    let canary_task = firings
        .iter()
        .find(|firing| firing.trigger_id == "canary")
        .and_then(|firing| firing.task_id.clone())
        .expect("canary task");
    let impkeeper_storage::ReplayOutcome::Events(page) = orch
        .database()
        .replay(PROJECT, &canary_task, None)
        .expect("replay")
    else {
        panic!("unexpected resync");
    };
    let event = page
        .events
        .iter()
        .find(|event| event.event_type == EventType::TaskCreated)
        .expect("event");
    assert!(!event.payload.to_string().contains(canary));
    drop(orch);
    let mut bytes = std::fs::read(&path).expect("db bytes");
    for suffix in ["-wal", "-shm"] {
        if let Ok(mut extra) = std::fs::read(format!("{}{}", path.display(), suffix)) {
            bytes.append(&mut extra);
        }
    }
    assert!(
        !bytes
            .windows(canary.len())
            .any(|window| window == canary.as_bytes()),
        "canary leaked into database bytes"
    );

    // Schema-10 databases fail closed on every new API and upgrade cleanly.
    let legacy_dir = tempfile::tempdir().expect("legacy tempdir");
    let legacy_path = legacy_dir.path().join("legacy.sqlite");
    let raw = Connection::open(&legacy_path).expect("raw sqlite");
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .expect("schema table");
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 10) {
        raw.execute_batch(migration.sql).expect("migration");
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            params![migration.version, migration.name],
        )
        .expect("migration row");
    }
    raw.execute(
        "INSERT INTO tasks (task_id, project_id, status, step, version, wait_reason, updated_at, resume_policy, attempt, lease_epoch) VALUES ('legacy-task', 'project', 'queued', 0, 1, NULL, 100, 'auto', 1, 0)",
        [],
    )
    .expect("legacy task");
    raw.execute(
        "INSERT INTO task_attempts (attempt_id, project_id, task_id, attempt_number, mode, settings_json, created_at, ended_at) VALUES ('legacy-task-a1', 'project', 'legacy-task', 1, 'initial', '{}', 100, NULL)",
        [],
    )
    .expect("legacy attempt");
    drop(raw);
    let legacy_clock = FixedClock::new(100);
    let mut legacy = Database::open(&legacy_path).expect("open legacy");
    assert_eq!(legacy.schema_version().expect("schema"), 10);
    let trigger_schema_errors = [
        legacy
            .create_trigger(PROJECT, &valid, &legacy_clock, &redactor)
            .unwrap_err(),
        legacy
            .update_trigger(
                update_request("valid", 1, "owner"),
                &valid,
                &legacy_clock,
                &redactor,
            )
            .unwrap_err(),
        legacy
            .activate_trigger(
                TriggerControl {
                    project_id: PROJECT,
                    trigger_id: "valid",
                    expected_version: 1,
                    actor: "owner",
                },
                &legacy_clock,
            )
            .unwrap_err(),
        legacy
            .pause_trigger(
                TriggerControl {
                    project_id: PROJECT,
                    trigger_id: "valid",
                    expected_version: 1,
                    actor: "owner",
                },
                &legacy_clock,
            )
            .unwrap_err(),
        legacy
            .cancel_trigger(
                TriggerControl {
                    project_id: PROJECT,
                    trigger_id: "valid",
                    expected_version: 1,
                    actor: "owner",
                },
                &legacy_clock,
            )
            .unwrap_err(),
        legacy.get_trigger(PROJECT, "valid").unwrap_err(),
        legacy.list_triggers(PROJECT).unwrap_err(),
        legacy
            .evaluate_due_triggers(PROJECT, &legacy_clock, &redactor)
            .unwrap_err(),
        legacy.dry_run_triggers(PROJECT, 100).unwrap_err(),
        legacy.list_trigger_firings(PROJECT, "valid").unwrap_err(),
    ];
    for error in trigger_schema_errors {
        assert!(
            matches!(&error, StorageError::InvalidInput(reason) if reason == "triggers_scheduler_schema"),
            "unexpected schema refusal: {error:?}"
        );
    }
    let claim = support::legacy_claim(
        &mut legacy,
        &legacy_path,
        (PROJECT, "legacy-task"),
        "worker",
        30,
        &legacy_clock,
        &redactor,
    );
    assert_eq!(claim.task.task_id, "legacy-task");

    let applied = legacy.migrate(&legacy_clock).expect("migrate");
    assert_eq!(applied.len(), 41);
    assert_eq!(
        applied
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        vec![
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
    assert_eq!(legacy.schema_version().expect("schema"), 51);
    assert!(legacy.list_triggers(PROJECT).expect("triggers").is_empty());
    assert!(matches!(
        legacy.list_trigger_firings(PROJECT, "legacy").unwrap_err(),
        StorageError::Trigger("trigger_not_found")
    ));
    let preserved = legacy.get_task(PROJECT, "legacy-task").expect("task");
    assert_eq!(preserved.status, TaskStatus::Running);
    assert_eq!(preserved.attempt, 1);
}

#[test]
fn concurrent_ticks_updates_and_healthy_jobs_stay_bounded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("updates.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);

    // Update keeps disabled state, validates version/actor/id and resets slots.
    let draft = interval_draft("upd", 60, MissedPolicy::Skip);
    orch.create_trigger(PROJECT, &draft, &clock, &redactor)
        .expect("create upd");
    let mut changed = interval_draft("upd", 300, MissedPolicy::Skip);
    changed.template = "new template";
    let updated = orch
        .update_trigger(
            update_request("upd", 1, "owner"),
            &changed,
            &clock,
            &redactor,
        )
        .expect("update");
    assert_eq!(updated.version, 2);
    assert_eq!(updated.interval_seconds, Some(300));
    assert_eq!(updated.template, "new template");
    assert_eq!(updated.state, TriggerState::Disabled);
    assert_eq!(
        label(orch.update_trigger(
            update_request("upd", 1, "owner"),
            &changed,
            &clock,
            &redactor
        )),
        "version_conflict"
    );
    let wrong_id = interval_draft("other", 300, MissedPolicy::Skip);
    assert_eq!(
        label(orch.update_trigger(
            update_request("upd", 2, "owner"),
            &wrong_id,
            &clock,
            &redactor
        )),
        "trigger_id"
    );
    assert_eq!(
        label(orch.update_trigger(
            update_request("upd", 2, "bad actor"),
            &changed,
            &clock,
            &redactor
        )),
        "trigger_actor"
    );
    activate(&mut orch, &clock, "upd", 2);
    clock.advance(300);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("update tick");
    assert_eq!(firings.len(), 1);
    assert_eq!(firings[0].scheduled_slot, NOW + 300);
    let after_fire = orch.get_trigger(PROJECT, "upd").expect("trigger");
    assert_eq!(after_fire.last_slot, Some(NOW + 300));
    let mut changed_again = interval_draft("upd", 600, MissedPolicy::Skip);
    changed_again.template = "updated again";
    let rescheduled = orch
        .update_trigger(
            update_request("upd", after_fire.version, "owner"),
            &changed_again,
            &clock,
            &redactor,
        )
        .expect("reschedule");
    assert_eq!(rescheduled.last_slot, None);
    assert_eq!(rescheduled.effective_from, NOW + 300);
    assert_eq!(rescheduled.state, TriggerState::Enabled);
    assert_eq!(rescheduled.interval_seconds, Some(600));
    assert_eq!(rescheduled.version, after_fire.version + 1);
    clock.advance(600);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("reschedule tick");
    assert_eq!(firings.len(), 1);
    assert_eq!(firings[0].scheduled_slot, NOW + 300 + 600);
    assert_eq!(firings[0].outcome, TriggerOutcome::Fired);
    orch.cancel_trigger(
        TriggerControl {
            project_id: PROJECT,
            trigger_id: "upd",
            expected_version: orch.get_trigger(PROJECT, "upd").expect("trigger").version,
            actor: "owner",
        },
        &clock,
    )
    .expect("cancel upd");
    assert_eq!(
        label(orch.update_trigger(
            update_request("upd", 999, "owner"),
            &changed_again,
            &clock,
            &redactor,
        )),
        "version_conflict"
    );
    let cancelled_version = orch.get_trigger(PROJECT, "upd").expect("trigger").version;
    assert_eq!(
        label(orch.update_trigger(
            update_request("upd", cancelled_version, "owner"),
            &changed_again,
            &clock,
            &redactor,
        )),
        "trigger_cancelled"
    );

    // No idle calls: an enabled future trigger produces no task or firing.
    let count_events = || -> i64 {
        Connection::open(&path)
            .expect("raw connection")
            .query_row("SELECT count(*) FROM events", [], |row| row.get(0))
            .expect("event count")
    };
    let events_before = count_events();
    let tasks_before = orch.database().list_tasks(PROJECT).expect("tasks").len();
    let far_start = 1_800_000_000;
    clock.set(far_start);
    let far_due = recurring_draft("future", "23:59", "UTC", MissedPolicy::Skip);
    orch.create_trigger(PROJECT, &far_due, &clock, &redactor)
        .expect("create far trigger");
    activate(&mut orch, &clock, "future", 1);
    // Tick at the creation instant, before 23:59 local: nothing is due.
    assert!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("idle tick")
            .is_empty()
    );
    assert_eq!(count_events(), events_before);
    assert_eq!(
        orch.database().list_tasks(PROJECT).expect("tasks").len(),
        tasks_before
    );
    assert!(
        orch.list_trigger_firings(PROJECT, "future")
            .expect("history")
            .is_empty()
    );
    assert_eq!(
        orch.get_trigger(PROJECT, "future")
            .expect("trigger")
            .version,
        2
    );

    // A healthy long build keeps heartbeating across triggered ticks and is
    // never stopped as a loop (isolated database so queued trigger tasks from
    // the update checks above cannot be claimed instead).
    let healthy_dir = tempfile::tempdir().expect("healthy tempdir");
    let healthy_path = healthy_dir.path().join("healthy.sqlite");
    let healthy_clock = FixedClock::new(NOW);
    let mut healthy_orch = open_orch(&healthy_path, &healthy_clock);
    healthy_orch
        .database_mut()
        .create_task(PROJECT, "healthy-build", &healthy_clock, &redactor)
        .expect("healthy task");
    healthy_orch
        .checkpoint(
            PROJECT,
            "healthy-build",
            &CheckpointDraft::minimal(1, "long healthy build", "next"),
            &healthy_clock,
            &redactor,
        )
        .expect("healthy checkpoint");
    let claim = healthy_orch
        .claim_next(PROJECT, "worker", 600, &healthy_clock, &redactor)
        .expect("claim")
        .expect("healthy claimed");
    assert_eq!(claim.task.task_id, "healthy-build");
    let heartbeat_trigger = interval_draft("heartbeat-trigger", 60, MissedPolicy::CoalesceOne);
    healthy_orch
        .create_trigger(PROJECT, &heartbeat_trigger, &healthy_clock, &redactor)
        .expect("create heartbeat trigger");
    activate(&mut healthy_orch, &healthy_clock, "heartbeat-trigger", 1);
    for _ in 0..10 {
        healthy_clock.advance(20);
        let proof = LeaseProof {
            owner: &claim.lease.owner,
            lease_epoch: claim.lease.lease_epoch,
        };
        healthy_orch
            .heartbeat(PROJECT, "healthy-build", proof, 600, &healthy_clock)
            .expect("heartbeat");
        let firings = healthy_orch
            .evaluate_due_triggers(PROJECT, &healthy_clock, &redactor)
            .expect("tick healthy");
        for firing in firings {
            assert!(matches!(
                firing.outcome,
                TriggerOutcome::Fired | TriggerOutcome::FiredCoalesced
            ));
        }
    }
    let healthy = healthy_orch
        .database()
        .get_task(PROJECT, "healthy-build")
        .expect("healthy task");
    assert_eq!(healthy.status, TaskStatus::Running);
    assert!(
        healthy_orch
            .list_loop_stops(PROJECT, "healthy-build")
            .expect("loop stops")
            .is_empty()
    );
    assert!(
        healthy_orch
            .database()
            .get_lease(PROJECT, "healthy-build")
            .expect("lease")
            .is_some()
    );

    // Two connections ticking concurrently fire one task for one due slot.
    let concurrent_dir = tempfile::tempdir().expect("concurrent tempdir");
    let concurrent_path = concurrent_dir.path().join("concurrent.sqlite");
    let concurrent_clock = FixedClock::new(NOW);
    {
        let mut setup = open_orch(&concurrent_path, &concurrent_clock);
        let draft = interval_draft("race", 60, MissedPolicy::Skip);
        setup
            .create_trigger(PROJECT, &draft, &concurrent_clock, &redactor)
            .expect("create race trigger");
        activate(&mut setup, &concurrent_clock, "race", 1);
        concurrent_clock.set(NOW + 60);
    }
    let barrier = Arc::new(Barrier::new(2));
    let results: Vec<usize> = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..2 {
            let path_ref = &concurrent_path;
            let clock_ref = &concurrent_clock;
            let barrier_ref = Arc::clone(&barrier);
            handles.push(scope.spawn(move || {
                let mut orch = open_orch(path_ref, clock_ref);
                barrier_ref.wait();
                orch.evaluate_due_triggers(PROJECT, clock_ref, &Redactor::empty())
                    .expect("concurrent tick")
                    .len()
            }));
        }
        handles
            .into_iter()
            .map(|handle| handle.join().expect("thread"))
            .collect()
    });
    assert_eq!(results.iter().sum::<usize>(), 1);
    let verify = open_orch(&concurrent_path, &concurrent_clock);
    assert_eq!(
        verify.database().list_tasks(PROJECT).expect("tasks").len(),
        1
    );
    assert_eq!(
        verify
            .list_trigger_firings(PROJECT, "race")
            .expect("history")
            .len(),
        1
    );
    assert_eq!(
        verify
            .list_trigger_firings(PROJECT, "race")
            .expect("history")[0]
            .task_id
            .as_deref(),
        Some(trigger_task_id(PROJECT, "race", NOW + 60).as_str())
    );
}

#[test]
fn update_baseline_prevents_retroactive_slots_and_validation_order_applies() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("baseline.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);
    let next_day_0900 = 1_774_774_800; // 2026-03-29T09:00:00Z
    let next_day_1200 = 1_774_785_600; // 2026-03-29T12:00:00Z

    // Recurring at an earlier local time on the creation day must not fire
    // retroactively because the effective baseline is the creation time.
    let daily = recurring_draft("daily", "09:00", "UTC", MissedPolicy::Skip);
    let created = orch
        .create_trigger(PROJECT, &daily, &clock, &redactor)
        .expect("create daily");
    assert_eq!(created.effective_from, NOW);
    activate(&mut orch, &clock, "daily", 1);
    assert_eq!(
        orch.dry_run_triggers(PROJECT, NOW).expect("dry")[0].outcome,
        TriggerPlanOutcome::NoDue
    );
    assert!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("tick")
            .is_empty()
    );
    assert!(
        orch.database()
            .list_tasks(PROJECT)
            .expect("tasks")
            .is_empty()
    );

    // Next day 09:00 fires once.
    clock.set(next_day_0900);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("tick next day");
    assert_eq!(firings.len(), 1);
    assert_eq!(firings[0].scheduled_slot, next_day_0900);
    assert_eq!(firings[0].outcome, TriggerOutcome::Fired);
    let after_fire = orch.get_trigger(PROJECT, "daily").expect("trigger");
    assert_eq!(after_fire.version, 3);

    // Updating to an earlier local time at 12:00 advances the baseline and
    // resets last_slot; no pre-update slot is re-evaluated or blocked by the
    // previous task id, and no task is duplicated or refused.
    clock.set(next_day_1200);
    let mut earlier = recurring_draft("daily", "08:00", "UTC", MissedPolicy::Skip);
    earlier.template = "earlier schedule";
    let updated = orch
        .update_trigger(
            update_request("daily", after_fire.version, "owner"),
            &earlier,
            &clock,
            &redactor,
        )
        .expect("update daily");
    assert_eq!(updated.version, 4);
    assert_eq!(updated.last_slot, None);
    assert_eq!(updated.effective_from, next_day_1200);
    assert_eq!(updated.state, TriggerState::Enabled);
    assert_eq!(updated.actor.as_deref(), Some("owner"));
    assert_eq!(updated.updated_at, next_day_1200);
    assert_eq!(
        orch.dry_run_triggers(PROJECT, next_day_1200).expect("dry")[0].outcome,
        TriggerPlanOutcome::NoDue
    );
    assert!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("tick")
            .is_empty()
    );
    assert_eq!(orch.database().list_tasks(PROJECT).expect("tasks").len(), 1);

    // Day after next at 08:00 fires under the new schedule.
    let day_after_0800 = next_day_0900 + 86_400 - 3_600;
    clock.set(day_after_0800);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("tick new schedule");
    assert_eq!(firings.len(), 1);
    assert_eq!(firings[0].scheduled_slot, day_after_0800);
    assert_eq!(firings[0].outcome, TriggerOutcome::Fired);
    assert_eq!(orch.database().list_tasks(PROJECT).expect("tasks").len(), 2);

    // Updating at the exact second of the processed slot must not re-arm it.
    let after_new_fire = orch.get_trigger(PROJECT, "daily").expect("trigger");
    let same_slot = orch
        .update_trigger(
            update_request("daily", after_new_fire.version, "owner"),
            &earlier,
            &clock,
            &redactor,
        )
        .expect("same-second update");
    assert_eq!(same_slot.effective_from, day_after_0800);
    assert_eq!(same_slot.last_slot, None);
    assert!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("same-second tick")
            .is_empty()
    );
    assert_eq!(orch.database().list_tasks(PROJECT).expect("tasks").len(), 2);

    // A one-time trigger updated to a past date never fires retroactively.
    let past_update = day_after_0800 + 10_000;
    clock.set(past_update);
    let future_once = one_time_draft("past", "2026-03-31", "09:00", "UTC", MissedPolicy::Skip);
    let once = orch
        .create_trigger(PROJECT, &future_once, &clock, &redactor)
        .expect("create once");
    assert_eq!(once.effective_from, past_update);
    activate(&mut orch, &clock, "past", 1);
    let past_draft = one_time_draft("past", "2026-03-01", "09:00", "UTC", MissedPolicy::Skip);
    let once = orch.get_trigger(PROJECT, "past").expect("trigger");
    assert_eq!(
        label(orch.update_trigger(
            update_request("past", once.version, "owner"),
            &past_draft,
            &clock,
            &redactor,
        )),
        "trigger_past_slot"
    );
    assert_eq!(
        orch.get_trigger(PROJECT, "past").expect("trigger").version,
        once.version
    );
    let plan = orch.dry_run_triggers(PROJECT, past_update).expect("dry");
    let past_plan = plan
        .iter()
        .find(|entry| entry.trigger_id == "past")
        .expect("past plan");
    assert_eq!(past_plan.outcome, TriggerPlanOutcome::NoDue);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("tick past");
    assert!(firings.iter().all(|firing| firing.trigger_id != "past"));
    assert_eq!(orch.database().list_tasks(PROJECT).expect("tasks").len(), 2);

    // Version, actor, state and draft-id checks precede draft-field validation.
    let daily = orch.get_trigger(PROJECT, "daily").expect("trigger");
    let wrong_id = recurring_draft("other", "08:00", "UTC", MissedPolicy::Skip);
    let wrong_id_invalid = TriggerDraft {
        timezone: "Bad/Zone",
        ..recurring_draft("other", "99:99", "UTC", MissedPolicy::Skip)
    };
    let before_failed = (
        daily.version,
        daily.last_slot,
        daily.effective_from,
        daily.local_time.clone(),
        daily.template.clone(),
        daily.updated_at,
    );
    assert_eq!(
        label(orch.update_trigger(
            update_request("daily", 1, "owner"),
            &wrong_id_invalid,
            &clock,
            &redactor,
        )),
        "version_conflict"
    );
    assert_eq!(
        label(orch.update_trigger(
            update_request("daily", daily.version, "owner"),
            &wrong_id_invalid,
            &clock,
            &redactor,
        )),
        "trigger_id"
    );
    let after_failed = (
        orch.get_trigger(PROJECT, "daily").expect("trigger").version,
        orch.get_trigger(PROJECT, "daily")
            .expect("trigger")
            .last_slot,
        orch.get_trigger(PROJECT, "daily")
            .expect("trigger")
            .effective_from,
        orch.get_trigger(PROJECT, "daily")
            .expect("trigger")
            .local_time,
        orch.get_trigger(PROJECT, "daily")
            .expect("trigger")
            .template,
        orch.get_trigger(PROJECT, "daily")
            .expect("trigger")
            .updated_at,
    );
    assert_eq!(after_failed, before_failed);
    assert_eq!(
        label(orch.update_trigger(
            TriggerUpdateRequest {
                project_id: OTHER,
                trigger_id: "daily",
                expected_version: daily.version,
                actor: "owner",
            },
            &wrong_id,
            &clock,
            &redactor,
        )),
        "trigger_not_found"
    );

    // Actor and cancelled-state checks also precede draft validation, and a
    // failed update leaves every stored field unchanged.
    let order_draft = one_time_draft("order", "2026-03-31", "09:00", "UTC", MissedPolicy::Skip);
    orch.create_trigger(PROJECT, &order_draft, &clock, &redactor)
        .expect("create order");
    activate(&mut orch, &clock, "order", 1);
    orch.cancel_trigger(
        TriggerControl {
            project_id: PROJECT,
            trigger_id: "order",
            expected_version: 2,
            actor: "owner",
        },
        &clock,
    )
    .expect("cancel order");
    let cancelled_order = orch.get_trigger(PROJECT, "order").expect("trigger");
    let invalid_order = TriggerDraft {
        timezone: "Bad/Zone",
        ..one_time_draft("order", "2020-01-01", "99:99", "UTC", MissedPolicy::Skip)
    };
    assert_eq!(
        label(orch.update_trigger(
            update_request("order", cancelled_order.version, "bad actor"),
            &invalid_order,
            &clock,
            &redactor,
        )),
        "trigger_actor"
    );
    assert_eq!(
        label(orch.update_trigger(
            update_request("order", cancelled_order.version, "owner"),
            &invalid_order,
            &clock,
            &redactor,
        )),
        "trigger_cancelled"
    );
    let unchanged_order = orch.get_trigger(PROJECT, "order").expect("trigger");
    assert_eq!(unchanged_order.version, cancelled_order.version);
    assert_eq!(
        unchanged_order.effective_from,
        cancelled_order.effective_from
    );
    assert_eq!(unchanged_order.local_date, cancelled_order.local_date);
    assert_eq!(unchanged_order.template, cancelled_order.template);
    assert_eq!(unchanged_order.updated_at, cancelled_order.updated_at);

    // A one-time trigger updated at the exact second it already fired is
    // refused as a past slot instead of re-arming the processed slot.
    let once_ss = one_time_draft("once-ss", "2026-03-31", "09:00", "UTC", MissedPolicy::Skip);
    orch.create_trigger(PROJECT, &once_ss, &clock, &redactor)
        .expect("create once-ss");
    activate(&mut orch, &clock, "once-ss", 1);
    let mar31_0900 = 1_774_947_600;
    clock.set(mar31_0900);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("once-ss tick");
    assert!(firings.iter().any(|firing| firing.trigger_id == "once-ss"));
    let tasks_after_once = orch.database().list_tasks(PROJECT).expect("tasks").len();
    let fired_once = orch.get_trigger(PROJECT, "once-ss").expect("trigger");
    assert_eq!(
        label(orch.update_trigger(
            update_request("once-ss", fired_once.version, "owner"),
            &once_ss,
            &clock,
            &redactor,
        )),
        "trigger_past_slot"
    );
    assert!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .expect("same-second once tick")
            .is_empty()
    );
    assert_eq!(
        orch.database().list_tasks(PROJECT).expect("tasks").len(),
        tasks_after_once
    );
}

#[test]
fn dry_run_plan_matrix_update_redaction_and_boundaries() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("plans.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);

    let skip_draft = interval_draft("skip-t", 60, MissedPolicy::Skip);
    let coal_draft = interval_draft("coal-t", 60, MissedPolicy::CoalesceOne);
    let win_draft = TriggerDraft {
        window_start: Some(600),
        window_end: Some(660),
        ..recurring_draft("win-t", "10:00", "UTC", MissedPolicy::Skip)
    };
    let win_end_draft = TriggerDraft {
        window_start: Some(600),
        window_end: Some(660),
        ..recurring_draft("win-end", "11:00", "UTC", MissedPolicy::Skip)
    };
    let deadline_draft = TriggerDraft {
        deadline_seconds: Some(60),
        ..one_time_draft("dl-t", "2026-03-29", "09:00", "UTC", MissedPolicy::Skip)
    };
    let gap_draft = recurring_draft("gap-t", "02:30", "Europe/Berlin", MissedPolicy::Skip);
    for draft in [
        &skip_draft,
        &coal_draft,
        &win_draft,
        &win_end_draft,
        &deadline_draft,
        &gap_draft,
    ] {
        orch.create_trigger(PROJECT, draft, &clock, &redactor)
            .expect("create plan trigger");
        let version = orch
            .get_trigger(PROJECT, draft.trigger_id)
            .expect("trigger")
            .version;
        activate(&mut orch, &clock, draft.trigger_id, version);
    }
    type TriggerSnapshot = (String, u32, Option<i64>, i64, i64, i64, TriggerState);
    let snapshot = |orch: &Orchestrator| -> Vec<TriggerSnapshot> {
        orch.list_triggers(PROJECT)
            .expect("triggers")
            .into_iter()
            .map(|def| {
                (
                    def.trigger_id,
                    def.version,
                    def.last_slot,
                    def.created_at,
                    def.updated_at,
                    def.effective_from,
                    def.state,
                )
            })
            .collect()
    };
    let before = snapshot(&orch);
    let events_before: i64 = Connection::open(&path)
        .expect("raw connection")
        .query_row("SELECT count(*) FROM events", [], |row| row.get(0))
        .expect("event count");

    // Missed-run plans for skip and coalesce_one without writes.
    let missed_plan = orch
        .dry_run_triggers(PROJECT, NOW + 150)
        .expect("dry missed");
    let by_id = |plan: &[TriggerPlan], id: &str| {
        plan.iter()
            .find(|entry| entry.trigger_id == id)
            .unwrap_or_else(|| panic!("missing plan {id}"))
            .clone()
    };
    let skip_plan = by_id(&missed_plan, "skip-t");
    assert_eq!(skip_plan.outcome, TriggerPlanOutcome::WouldSkipMissed);
    assert_eq!(skip_plan.scheduled_slot, Some(NOW + 120));
    assert_eq!(skip_plan.due_slots, 2);
    let coal_plan = by_id(&missed_plan, "coal-t");
    assert_eq!(coal_plan.outcome, TriggerPlanOutcome::WouldFireCoalesced);
    assert_eq!(coal_plan.scheduled_slot, Some(NOW + 120));
    assert_eq!(coal_plan.due_slots, 2);

    // Window, deadline, DST-gap and equality-boundary plans.
    let day_plan = orch
        .dry_run_triggers(PROJECT, 1_774_778_400)
        .expect("dry window");
    assert_eq!(
        by_id(&day_plan, "win-t").outcome,
        TriggerPlanOutcome::WouldFire
    );
    let win_end_plan = orch
        .dry_run_triggers(PROJECT, 1_774_782_000)
        .expect("dry window end");
    assert_eq!(
        by_id(&win_end_plan, "win-end").outcome,
        TriggerPlanOutcome::WouldSkipOutsideWindow
    );
    let gap_plan = orch.dry_run_triggers(PROJECT, SPRING_GAP).expect("dry gap");
    assert_eq!(
        by_id(&gap_plan, "gap-t").outcome,
        TriggerPlanOutcome::WouldSkipNonexistentTime
    );
    let equality_plan = orch
        .dry_run_triggers(PROJECT, 1_774_774_800 + 60)
        .expect("dry equality");
    assert_eq!(
        by_id(&equality_plan, "dl-t").outcome,
        TriggerPlanOutcome::WouldFire
    );
    let passed_plan = orch
        .dry_run_triggers(PROJECT, 1_774_774_800 + 61)
        .expect("dry passed");
    assert_eq!(
        by_id(&passed_plan, "dl-t").outcome,
        TriggerPlanOutcome::WouldSkipDeadlinePassed
    );

    // Dry runs did not write definitions, firings, tasks, events or versions.
    assert_eq!(snapshot(&orch), before);
    let events_after: i64 = Connection::open(&path)
        .expect("raw connection")
        .query_row("SELECT count(*) FROM events", [], |row| row.get(0))
        .expect("event count");
    assert_eq!(events_after, events_before);
    assert!(
        orch.database()
            .list_tasks(PROJECT)
            .expect("tasks")
            .is_empty()
    );
    for def in orch.list_triggers(PROJECT).expect("triggers") {
        assert!(
            orch.list_trigger_firings(PROJECT, &def.trigger_id)
                .expect("history")
                .is_empty()
        );
    }

    // Update path redaction: a canary in updated template text is stored redacted.
    let canary = "CANARY_TRIGGER_UPDATE_WP05";
    let canary_redactor = Redactor::new([canary]).expect("redactor");
    let skip_def = orch.get_trigger(PROJECT, "skip-t").expect("trigger");
    let template = format!("updated goal with secret {canary} hidden");
    let updated_draft = TriggerDraft {
        template: &template,
        ..interval_draft("skip-t", 60, MissedPolicy::Skip)
    };
    let updated = orch
        .update_trigger(
            update_request("skip-t", skip_def.version, "owner"),
            &updated_draft,
            &clock,
            &canary_redactor,
        )
        .expect("update canary");
    assert!(updated.template.contains("[REDACTED]"));
    assert!(!updated.template.contains(canary));
    assert_eq!(updated.actor.as_deref(), Some("owner"));

    // Execute the missed-run tick at the same instant: skip records one row,
    // coalesce creates one task; coalesced budget debit and boundaries are
    // covered in the following test.
    clock.set(NOW + 150);
    let firings = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("tick missed");
    let coalesced = firings
        .iter()
        .find(|firing| firing.trigger_id == "coal-t")
        .expect("coal firing");
    assert_eq!(coalesced.outcome, TriggerOutcome::FiredCoalesced);
    assert_eq!(coalesced.debit_tokens, 0);
    let skipped = firings
        .iter()
        .find(|firing| firing.trigger_id == "skip-t")
        .expect("skip firing");
    assert_eq!(skipped.outcome, TriggerOutcome::SkippedMissed);
    assert_eq!(orch.database().list_tasks(PROJECT).expect("tasks").len(), 1);
    let after_tick = orch.get_trigger(PROJECT, "coal-t").expect("trigger");
    assert_eq!(after_tick.updated_at, NOW + 150);
    assert_eq!(after_tick.actor.as_deref(), Some("owner"));
}

#[test]
fn collision_rollback_cross_project_scope_boundaries_and_claim_path() {
    // Deterministic task id collision rolls back the whole tick.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("collision.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);
    let zeta = interval_draft("zeta", 60, MissedPolicy::Skip);
    let alpha = interval_draft("alpha", 60, MissedPolicy::Skip);
    orch.create_trigger(PROJECT, &zeta, &clock, &redactor)
        .expect("create zeta");
    orch.create_trigger(PROJECT, &alpha, &clock, &redactor)
        .expect("create alpha");
    assert_eq!(
        orch.list_triggers(PROJECT)
            .expect("triggers")
            .iter()
            .map(|def| def.trigger_id.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha", "zeta"]
    );
    assert_eq!(
        orch.dry_run_triggers(PROJECT, NOW)
            .expect("dry")
            .iter()
            .map(|plan| plan.trigger_id.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha", "zeta"]
    );
    activate(&mut orch, &clock, "alpha", 1);
    activate(&mut orch, &clock, "zeta", 1);
    // Seed the conflict for the second trigger in evaluation order so the
    // first trigger writes a task, firing and version first; the second then
    // fails and the whole tick must roll those writes back.
    let conflict_task = trigger_task_id(PROJECT, "zeta", NOW + 60);
    orch.database_mut()
        .create_task(PROJECT, &conflict_task, &clock, &redactor)
        .expect("pre-existing task");
    clock.set(NOW + 60);
    assert_eq!(
        label(orch.evaluate_due_triggers(PROJECT, &clock, &redactor)),
        "trigger_task_exists"
    );
    for id in ["alpha", "zeta"] {
        let def = orch.get_trigger(PROJECT, id).expect("trigger");
        assert_eq!(def.last_slot, None);
        assert_eq!(def.version, 2);
        assert!(
            orch.list_trigger_firings(PROJECT, id)
                .expect("history")
                .is_empty()
        );
    }
    assert_eq!(orch.database().list_tasks(PROJECT).expect("tasks").len(), 1);

    // Cross-project scope, list ordering, triggered-task claim path.
    let scope_dir = tempfile::tempdir().expect("scope tempdir");
    let scope_path = scope_dir.path().join("scope.sqlite");
    let scope_clock = FixedClock::new(NOW);
    let mut scope = open_orch(&scope_path, &scope_clock);
    let one = one_time_draft("scope-t", "2026-03-30", "09:00", "UTC", MissedPolicy::Skip);
    scope
        .create_trigger(PROJECT, &one, &scope_clock, &redactor)
        .expect("create scope");
    activate(&mut scope, &scope_clock, "scope-t", 1);
    scope_clock.set(SLOT_0900_UTC);
    let firings = scope
        .evaluate_due_triggers(PROJECT, &scope_clock, &redactor)
        .expect("tick");
    let expected = trigger_task_id(PROJECT, "scope-t", SLOT_0900_UTC);
    assert_eq!(firings[0].task_id.as_deref(), Some(expected.as_str()));
    assert_eq!(
        label(scope.list_trigger_firings(OTHER, "scope-t")),
        "trigger_not_found"
    );
    assert!(scope.list_triggers(OTHER).expect("triggers").is_empty());
    assert!(
        scope
            .dry_run_triggers(OTHER, SLOT_0900_UTC)
            .expect("dry")
            .is_empty()
    );
    let history = scope
        .list_trigger_firings(PROJECT, "scope-t")
        .expect("history");
    assert_eq!(history.len(), 1);
    let claimed = scope
        .claim_next(PROJECT, "worker", 30, &scope_clock, &redactor)
        .expect("claim")
        .expect("triggered task claimable through the ordinary queue");
    assert_eq!(claimed.task.task_id, expected);
    assert_eq!(claimed.task.status, TaskStatus::Running);
    assert_ne!(
        trigger_task_id("a:b", "t", 1),
        trigger_task_id("a", "b:t", 1)
    );

    // Window boundaries, deadline equality and coalesced budget debit.
    let guard_dir = tempfile::tempdir().expect("guard tempdir");
    let guard_path = guard_dir.path().join("guards.sqlite");
    let guard_clock = FixedClock::new(NOW);
    let mut guard = open_orch(&guard_path, &guard_clock);
    let win_start = TriggerDraft {
        window_start: Some(540),
        window_end: Some(600),
        ..recurring_draft("win-start", "09:00", "UTC", MissedPolicy::Skip)
    };
    let win_end = TriggerDraft {
        window_start: Some(540),
        window_end: Some(600),
        ..recurring_draft("win-end", "10:00", "UTC", MissedPolicy::Skip)
    };
    let deadline_eq = TriggerDraft {
        deadline_seconds: Some(60),
        ..one_time_draft(
            "deadline-eq",
            "2026-03-29",
            "10:00",
            "UTC",
            MissedPolicy::Skip,
        )
    };
    let budget_coalesce = TriggerDraft {
        budget_tokens: Some(1),
        tokens_per_firing: Some(1),
        ..interval_draft("budget-coalesce", 60, MissedPolicy::CoalesceOne)
    };
    for draft in [&win_start, &win_end, &deadline_eq, &budget_coalesce] {
        guard
            .create_trigger(PROJECT, draft, &guard_clock, &redactor)
            .expect("create guard");
        let version = guard
            .get_trigger(PROJECT, draft.trigger_id)
            .expect("trigger")
            .version;
        activate(&mut guard, &guard_clock, draft.trigger_id, version);
    }
    let ten_oh_one = 1_774_778_400 + 60; // 2026-03-29T10:01:00Z
    guard_clock.set(ten_oh_one);
    let firings = guard
        .evaluate_due_triggers(PROJECT, &guard_clock, &redactor)
        .expect("guard tick");
    let win_start_firing = firings
        .iter()
        .find(|firing| firing.trigger_id == "win-start")
        .expect("win-start firing");
    assert_eq!(win_start_firing.outcome, TriggerOutcome::Fired);
    let win_end_firing = firings
        .iter()
        .find(|firing| firing.trigger_id == "win-end")
        .expect("win-end firing");
    assert_eq!(win_end_firing.outcome, TriggerOutcome::SkippedOutsideWindow);
    let deadline_firing = firings
        .iter()
        .find(|firing| firing.trigger_id == "deadline-eq")
        .expect("deadline firing");
    assert_eq!(deadline_firing.outcome, TriggerOutcome::Fired);
    let coalesced = firings
        .iter()
        .find(|firing| firing.trigger_id == "budget-coalesce")
        .expect("coalesced firing");
    assert_eq!(coalesced.outcome, TriggerOutcome::FiredCoalesced);
    assert_eq!(coalesced.debit_tokens, 1);
    assert_eq!(coalesced.scheduled_slot, ten_oh_one);
    let tasks = guard.database().list_tasks(PROJECT).expect("tasks");
    assert_eq!(tasks.len(), 3);
    assert!(tasks.iter().all(|task| !task.task_id.contains("win-end")));
}
