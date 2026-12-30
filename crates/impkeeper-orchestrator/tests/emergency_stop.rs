use std::cell::Cell;
mod support;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_orchestrator::conflicts::{ConflictPromotionAuthority, ConflictPromotionRequest};
use impkeeper_orchestrator::delegation::{
    Assignment, Budget as DelegationBudget, Claim, DelegationAuthority, DelegationPool,
    DurableAssignment, DurableError,
};
use impkeeper_orchestrator::{
    AuthorityStores, CheckpointDraft, EmergencyTaskRef, FinishRequest, MAX_EMERGENCY_REPORT_ROWS,
    MissedPolicy, Orchestrator, RecoveryAuthority, TaskAuthorityRefs, TaskRevalidation,
    TriggerControl, TriggerDraft, TriggerKind, TriggerState, TriggerUpdateRequest,
};
use impkeeper_security::approvals::{ApprovalScope, ApprovalStore};
use impkeeper_security::audit::AuditLog;
use impkeeper_security::broker::{Broker, Grant, GrantStore, TargetRule};
use impkeeper_security::policy::RiskTier;
use impkeeper_security::vault::{KdfParams, UnlockMode, Vault};
use impkeeper_storage::{
    Database, DelegationFence, DelegationState, EffectReceiver, FinishOutcome, LeaseProof,
    MIGRATIONS, NewEffect, ReadBack, ReceiverError, ReplayOutcome, StorageError, WaitRequest,
};
use rusqlite::Connection;
use serde_json::{Value, json};

const PROJECT: &str = "project";
const OTHER: &str = "other-project";
const NOW: i64 = 1_767_225_600;

struct SharedClock(Arc<FixedClock>);
impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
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
        Ok(Value::Null)
    }

    fn read_back(&self, _idem_key: &str) -> ReadBack {
        ReadBack::NotApplied
    }
}

fn open_orch(path: &Path, clock: &FixedClock) -> Orchestrator {
    let mut orch = Orchestrator::open(path, clock, &mut DeterministicRandom::new(7))
        .expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn task_ref(project: &str, task: &str) -> EmergencyTaskRef {
    EmergencyTaskRef {
        project_id: project.to_string(),
        task_id: task.to_string(),
    }
}

fn interval_draft<'a>(trigger_id: &'a str, interval_seconds: i64) -> TriggerDraft<'a> {
    TriggerDraft {
        trigger_id,
        kind: TriggerKind::Interval,
        timezone: "UTC",
        local_date: None,
        local_time: None,
        interval_seconds: Some(interval_seconds),
        window_start: None,
        window_end: None,
        missed_policy: MissedPolicy::Skip,
        template: "run interval goal",
        budget_tokens: None,
        tokens_per_firing: None,
        deadline_seconds: None,
    }
}

fn activate_trigger(orch: &mut Orchestrator, clock: &FixedClock, trigger_id: &str, version: u32) {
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

fn create_task(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    redactor: &dyn impkeeper_core::redaction::PayloadRedactor,
    project: &str,
    task: &str,
) {
    orch.database_mut()
        .create_task(project, task, clock, redactor)
        .expect("create task");
}

fn snapshot(orch: &Orchestrator, _clock: &FixedClock) -> String {
    let tasks = orch.database().list_tasks(PROJECT).expect("tasks");
    let triggers = orch.database().list_triggers(PROJECT).expect("triggers");
    let journal_1 = orch.database().get_journal("idem-1").expect("journal 1");
    let journal_2 = orch.database().get_journal("idem-2").expect("journal 2");
    let leases: Vec<_> = tasks
        .iter()
        .map(|task| {
            orch.database()
                .get_lease(PROJECT, &task.task_id)
                .expect("lease")
                .map(|lease| (lease.owner, lease.lease_epoch, lease.expires_at))
        })
        .collect();
    let stable_clock = FixedClock::new(NOW);
    let delegations = orch
        .database()
        .list_delegations(PROJECT, "task-live", &stable_clock)
        .expect("delegations");
    let mut events = 0usize;
    for task in &tasks {
        if let ReplayOutcome::Events(page) = orch
            .database()
            .replay(PROJECT, &task.task_id, None)
            .expect("replay")
        {
            events += page.events.len();
        }
    }
    format!(
        "{tasks:?}|{triggers:?}|{journal_1:?}|{journal_2:?}|{leases:?}|{delegations:?}|{events}"
    )
}

fn build_stores(dir: &Path, clock: &Arc<FixedClock>) -> (Arc<ApprovalStore>, Broker) {
    let clock_dyn: Arc<dyn Clock> = Arc::new(SharedClock(clock.clone()));
    let audit = Arc::new(AuditLog::open(&dir.join("audit.sqlite"), clock_dyn.clone()).unwrap());
    let approvals = Arc::new(ApprovalStore::new(Box::new(SharedClock(clock.clone()))));
    let mut random = DeterministicRandom::new(11);
    let kdf = KdfParams::fixture(&mut random).unwrap();
    let mut vault = Vault::create(
        &dir.join("vault.syn"),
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
            b"fixture-secret",
        )
        .unwrap();
    let store = Arc::new(GrantStore::open(&dir.join("grants.sqlite")).unwrap());
    let broker = Broker::with_grant_store(
        vault,
        approvals.clone(),
        audit,
        clock_dyn,
        Redactor::empty(),
        store,
    );
    (approvals, broker)
}

fn grant(id: &str, created_at: i64, expires_at: Option<i64>, one_time: bool) -> Grant {
    Grant {
        id: id.to_string(),
        credential_ref: "cred-active".to_string(),
        project_id: PROJECT.to_string(),
        agent: "fixture-agent".to_string(),
        tool: "fixture".to_string(),
        operation: "fixture_op".to_string(),
        target: TargetRule {
            allowed_hosts: vec!["api.fixture.test".to_string()],
            allowed_ports: vec![443],
            allowed_path_prefix: Some("/v1".to_string()),
            allowed_resolved_ips: vec!["203.0.113.10".to_string()],
        },
        task_id: None,
        workflow: None,
        expires_at,
        one_time,
        approval_id: None,
        created_at,
        revoked: false,
        consumed: false,
    }
}

#[test]
fn activation_blocks_every_start_path_and_persists_across_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("stop.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);

    // Live claimed task with an active lease, a started delegation slot and a
    // dispatched journal entry prepared before the stop.
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-live");
    let claimed = orch
        .database_mut()
        .claim_next_task(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed task");
    let fence = DelegationFence::from_claim(&claimed).expect("fence");
    orch.database_mut()
        .start_delegation(fence, "root-slot", true, &clock)
        .expect("start delegation");
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-live",
                idem_key: "idem-2",
                effect_id: "effect-2",
                payload: &json!({"step": "effect-2"}),
            },
            &clock,
            &redactor,
        )
        .expect("prepare effect 2");
    orch.database_mut()
        .try_mark_dispatched("idem-2", &clock, &redactor)
        .expect("dispatch effect 2");

    create_task(&mut orch, &clock, &redactor, PROJECT, "task-a");
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-b");
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-paused");
    orch.database_mut()
        .pause_task(PROJECT, "task-paused", 1, &clock, &redactor)
        .expect("pause");
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-cancelled");
    orch.database_mut()
        .cancel_task(PROJECT, "task-cancelled", 1, &clock, &redactor)
        .expect("cancel");

    // Reconciling task with an uncertain journal effect.
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-reconciling");
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-reconciling",
                idem_key: "idem-1",
                effect_id: "effect-1",
                payload: &json!({"step": "effect-1"}),
            },
            &clock,
            &redactor,
        )
        .expect("prepare effect 1");
    orch.database_mut()
        .try_mark_dispatched("idem-1", &clock, &redactor)
        .expect("dispatch effect 1");
    orch.database_mut()
        .mark_effect_uncertain("idem-1", "fixture_uncertain", &clock, &redactor)
        .expect("uncertain effect 1");

    // One enabled trigger and one disabled trigger.
    let draft = interval_draft("tick-1", 60);
    orch.create_trigger(PROJECT, &draft, &clock, &redactor)
        .expect("create tick-1");
    activate_trigger(&mut orch, &clock, "tick-1", 1);
    let disabled = interval_draft("tick-2", 60);
    orch.create_trigger(PROJECT, &disabled, &clock, &redactor)
        .expect("create tick-2");

    let report = orch
        .activate_emergency_stop("owner", None, &clock)
        .expect("activate stop");
    assert!(report.state.active);
    assert_eq!((report.state.version, report.state.stop_epoch), (1, 1));
    assert_eq!(report.state.last_actor, "owner");
    assert_eq!(report.state.activated_at, Some(NOW));
    assert_eq!(report.state.released_at, None);

    let interrupted: Vec<&str> = report
        .interrupted
        .iter()
        .map(|task| task.task_id.as_str())
        .collect();
    for expected in [
        "task-live",
        "task-a",
        "task-b",
        "task-paused",
        "task-reconciling",
    ] {
        assert!(interrupted.contains(&expected), "missing {expected}");
    }
    assert!(!interrupted.contains(&"task-cancelled"));
    let reconciling = report
        .interrupted
        .iter()
        .find(|task| task.task_id == "task-reconciling")
        .unwrap();
    assert_eq!(reconciling.status, TaskStatus::Reconciling);
    assert!(reconciling.uncertain_effect);
    assert!(!reconciling.released);
    assert_eq!(report.uncertain_effects.len(), 1);
    assert_eq!(report.uncertain_effects[0].idem_key, "idem-1");
    assert_eq!(report.halted_triggers.len(), 1);
    assert_eq!(report.halted_triggers[0].project_id, PROJECT);
    assert_eq!(report.halted_triggers[0].trigger_id, "tick-1");
    let halted_trigger = orch.get_trigger(PROJECT, "tick-1").expect("trigger");
    assert_eq!(halted_trigger.state, TriggerState::Disabled);
    assert_eq!(halted_trigger.version, 3);
    assert_eq!(halted_trigger.actor.as_deref(), Some("owner"));
    let untouched_trigger = orch.get_trigger(PROJECT, "tick-2").expect("trigger 2");
    assert_eq!(untouched_trigger.state, TriggerState::Disabled);
    assert_eq!(untouched_trigger.version, 1);

    let history = orch.emergency_stop_history().expect("history");
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].action, "activated");
    assert_eq!(history[0].actor, "owner");
    assert_eq!(history[0].stop_epoch, 1);
    assert!(history[0].selected_tasks.is_empty());
    assert_eq!(orch.emergency_stop_report().unwrap(), report);

    let before_attempts = snapshot(&orch, &clock);

    // Every start path refuses with the fixed label while active.
    assert_eq!(
        orch.claim_next(PROJECT, "worker", 30, &clock, &redactor)
            .unwrap_err()
            .label(),
        "emergency_stop_active"
    );
    let recovery = orch
        .recover(
            PROJECT,
            &mut NoopReceiver,
            &HashMap::new(),
            None,
            &clock,
            &redactor,
        )
        .expect("recovery report");
    assert!(recovery.resumed.is_empty());
    assert_eq!(recovery.terminal_skipped, 1);
    assert_eq!(recovery.blocked.len(), 5);
    assert!(
        recovery
            .blocked
            .iter()
            .all(|blocked| blocked.reason == "emergency_stop_active")
    );
    assert_eq!(
        orch.resume(PROJECT, "task-paused", 1, &clock, &redactor)
            .unwrap_err()
            .label(),
        "emergency_stop_active"
    );
    assert_eq!(
        orch.retry(PROJECT, "task-cancelled", 1, None, &clock, &redactor)
            .unwrap_err()
            .label(),
        "emergency_stop_active"
    );
    assert_eq!(
        orch.restart(
            PROJECT,
            "task-paused",
            1,
            &json!({"mode": "fresh"}),
            &clock,
            &redactor
        )
        .unwrap_err()
        .label(),
        "emergency_stop_active"
    );
    assert_eq!(
        orch.retry_later(PROJECT, "task-a", 1, None, &clock, &redactor)
            .unwrap_err()
            .label(),
        "emergency_stop_active"
    );
    clock.advance(120);
    let reclaim = orch
        .database_mut()
        .reclaim_stale_lease(PROJECT, "task-live", &clock, &redactor)
        .unwrap_err();
    assert!(matches!(
        reclaim,
        StorageError::Emergency("emergency_stop_active")
    ));
    let fence = DelegationFence::from_claim(&claimed).expect("fence");
    let root_start = orch
        .database_mut()
        .start_delegation(fence, "late-slot", true, &clock)
        .unwrap_err();
    assert!(matches!(
        root_start,
        StorageError::Emergency("emergency_stop_active")
    ));
    let nested_start = orch
        .database_mut()
        .start_nested_delegation(fence, "root-slot", "child-slot", true, &clock)
        .unwrap_err();
    assert!(matches!(
        nested_start,
        StorageError::Emergency("emergency_stop_active")
    ));
    assert_eq!(
        orch.evaluate_due_triggers(PROJECT, &clock, &redactor)
            .unwrap_err()
            .label(),
        "emergency_stop_active"
    );
    let update = TriggerUpdateRequest {
        project_id: PROJECT,
        trigger_id: "tick-2",
        expected_version: 1,
        actor: "owner",
    };
    let changed = interval_draft("tick-2", 120);
    assert_eq!(
        orch.update_trigger(update, &changed, &clock, &redactor)
            .unwrap_err()
            .label(),
        "emergency_stop_active"
    );
    assert_eq!(
        orch.activate_trigger(
            TriggerControl {
                project_id: PROJECT,
                trigger_id: "tick-2",
                expected_version: 1,
                actor: "owner",
            },
            &clock
        )
        .unwrap_err()
        .label(),
        "emergency_stop_active"
    );
    let confirm = orch
        .database_mut()
        .confirm_effect("idem-2", &json!({"ok": true}), &clock, &redactor)
        .unwrap_err();
    assert!(matches!(
        confirm,
        StorageError::Emergency("emergency_stop_active")
    ));
    let replay = orch
        .database_mut()
        .recover_task(
            PROJECT,
            "task-reconciling",
            &mut NoopReceiver,
            &clock,
            &redactor,
        )
        .unwrap_err();
    assert!(matches!(
        replay,
        StorageError::Emergency("emergency_stop_active")
    ));

    // Refused attempts mutated no task, schedule, firing, slot, journal,
    // lease, version or event.
    assert_eq!(snapshot(&orch, &clock), before_attempts);
    assert_eq!(
        orch.activate_emergency_stop("owner", None, &clock)
            .unwrap_err()
            .label(),
        "emergency_stop_already_active"
    );
    assert_eq!(
        orch.activate_emergency_stop("bad actor!", None, &clock)
            .unwrap_err()
            .label(),
        "emergency_stop_actor"
    );

    // A fresh service process reopening the durable database cannot start work
    // even after the lease expired and the trigger slot fell due.
    drop(orch);
    let reopen_clock = FixedClock::new(NOW + 120);
    let mut orch = open_orch(&path, &reopen_clock);
    let before_reopen_attempts = snapshot(&orch, &reopen_clock);
    assert_eq!(
        orch.claim_next(PROJECT, "worker", 30, &reopen_clock, &redactor)
            .unwrap_err()
            .label(),
        "emergency_stop_active"
    );
    let recovery = orch
        .recover(
            PROJECT,
            &mut NoopReceiver,
            &HashMap::new(),
            None,
            &reopen_clock,
            &redactor,
        )
        .expect("recovery report");
    assert!(recovery.resumed.is_empty());
    assert_eq!(recovery.blocked.len(), 5);
    assert!(
        recovery
            .blocked
            .iter()
            .all(|blocked| blocked.reason == "emergency_stop_active")
    );
    assert_eq!(
        orch.evaluate_due_triggers(PROJECT, &reopen_clock, &redactor)
            .unwrap_err()
            .label(),
        "emergency_stop_active"
    );
    assert_eq!(snapshot(&orch, &reopen_clock), before_reopen_attempts);
    let state = orch.emergency_stop_state().expect("state");
    assert!(state.active);
    assert_eq!((state.version, state.stop_epoch), (1, 1));
}

#[test]
fn release_is_selective_and_never_mass_resumes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("release.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);

    create_task(&mut orch, &clock, &redactor, PROJECT, "task-t");
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-a");
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-b");
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-c");
    create_task(&mut orch, &clock, &redactor, OTHER, "other-task");
    let claimed = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("task-t claimed");
    assert_eq!(claimed.task.task_id, "task-t");
    orch.finish(
        &FinishRequest {
            project_id: PROJECT,
            task_id: "task-t",
            expected_version: claimed.task.version,
            proof: LeaseProof {
                owner: "worker",
                lease_epoch: claimed.lease.lease_epoch,
            },
            outcome: FinishOutcome::Completed,
        },
        &clock,
        &redactor,
    )
    .expect("finish terminal");
    let draft = interval_draft("tick-3", 60);
    orch.create_trigger(PROJECT, &draft, &clock, &redactor)
        .expect("create trigger");
    activate_trigger(&mut orch, &clock, "tick-3", 1);

    orch.activate_emergency_stop("owner", None, &clock)
        .expect("activate");
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-late");

    // Ordered release validation leaves state untouched on every refusal.
    assert_eq!(
        orch.release_emergency_stop("owner", 2, &[], None, &clock)
            .unwrap_err()
            .label(),
        "emergency_stop_version_conflict"
    );
    assert_eq!(
        orch.release_emergency_stop("bad actor!", 1, &[], None, &clock)
            .unwrap_err()
            .label(),
        "emergency_stop_actor"
    );
    assert_eq!(
        orch.release_emergency_stop("owner", 1, &[task_ref(PROJECT, "missing")], None, &clock)
            .unwrap_err()
            .label(),
        "emergency_stop_task_ineligible"
    );
    assert_eq!(
        orch.release_emergency_stop("owner", 1, &[task_ref(OTHER, "task-a")], None, &clock)
            .unwrap_err()
            .label(),
        "emergency_stop_task_ineligible"
    );
    assert_eq!(
        orch.release_emergency_stop("owner", 1, &[task_ref(PROJECT, "task-t")], None, &clock)
            .unwrap_err()
            .label(),
        "emergency_stop_task_ineligible"
    );
    assert_eq!(
        orch.release_emergency_stop(
            "owner",
            1,
            &[task_ref(PROJECT, "task-a"), task_ref(PROJECT, "task-a")],
            None,
            &clock
        )
        .unwrap_err()
        .label(),
        "emergency_stop_selection_duplicate"
    );
    assert_eq!(
        orch.release_emergency_stop(
            "owner",
            1,
            &[EmergencyTaskRef {
                project_id: "bad id".to_string(),
                task_id: "task-a".to_string(),
            }],
            None,
            &clock
        )
        .unwrap_err()
        .label(),
        "emergency_stop_selection"
    );
    assert!(orch.emergency_stop_state().expect("state").active);
    assert!(
        orch.emergency_stop_report()
            .expect("report")
            .interrupted
            .iter()
            .all(|task| !task.released)
    );
    assert_eq!(orch.emergency_stop_history().expect("history").len(), 1);

    // Owner release selecting only task-a.
    let report = orch
        .release_emergency_stop("owner", 1, &[task_ref(PROJECT, "task-a")], None, &clock)
        .expect("release");
    assert!(!report.state.active);
    assert_eq!((report.state.version, report.state.stop_epoch), (2, 1));
    assert_eq!(report.state.last_actor, "owner");
    assert_eq!(report.state.released_at, Some(NOW));
    let released: Vec<(&str, bool)> = report
        .interrupted
        .iter()
        .map(|task| (task.task_id.as_str(), task.released))
        .collect();
    assert!(released.contains(&("task-a", true)));
    assert!(released.contains(&("task-b", false)));
    assert!(released.contains(&("task-c", false)));
    let history = orch.emergency_stop_history().expect("history");
    assert_eq!(history.len(), 2);
    assert_eq!(history[1].action, "released");
    assert_eq!(history[1].selected_tasks.len(), 1);
    assert_eq!(history[1].selected_tasks[0].task_id, "task-a");

    // Recovery resumes only the selected task; the others stay reported
    // blocked and unclaimable without mutation.
    let mut checks = HashMap::new();
    checks.insert("task-a".to_string(), TaskRevalidation::all_clear());
    let recovery = orch
        .recover(PROJECT, &mut NoopReceiver, &checks, None, &clock, &redactor)
        .expect("recovery");
    let resumed: Vec<&str> = recovery
        .resumed
        .iter()
        .map(|task| task.task_id.as_str())
        .collect();
    assert_eq!(resumed, vec!["task-a"]);
    assert!(
        recovery
            .blocked
            .iter()
            .any(|blocked| blocked.task_id == "task-b"
                && blocked.reason == "emergency_stop_not_released")
    );
    assert!(
        recovery
            .blocked
            .iter()
            .any(|blocked| blocked.task_id == "task-c"
                && blocked.reason == "emergency_stop_not_released")
    );
    assert!(
        recovery
            .blocked
            .iter()
            .any(|blocked| blocked.task_id == "task-late"
                && blocked.reason == "emergency_stop_not_released")
    );
    let claimed_a = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("task-a claim");
    assert_eq!(claimed_a.task.task_id, "task-a");
    assert!(
        orch.claim_next(PROJECT, "worker", 30, &clock, &redactor)
            .expect("claim")
            .is_none()
    );

    // Triggers stay halted after release until an explicit owner activation.
    let fired = orch
        .evaluate_due_triggers(PROJECT, &clock, &redactor)
        .expect("tick");
    assert!(fired.is_empty());
    let trigger = orch.get_trigger(PROJECT, "tick-3").expect("trigger");
    assert_eq!(trigger.state, TriggerState::Disabled);
    let reactivated = orch
        .activate_trigger(
            TriggerControl {
                project_id: PROJECT,
                trigger_id: "tick-3",
                expected_version: trigger.version,
                actor: "owner",
            },
            &clock,
        )
        .expect("explicit reactivation");
    assert_eq!(reactivated.state, TriggerState::Enabled);

    // Explicit individual control on a non-selected halted task clears only
    // that task's halt; a second release is refused.
    let retried = orch
        .retry_later(PROJECT, "task-b", 1, None, &clock, &redactor)
        .expect("explicit control");
    assert_eq!(retried.status, TaskStatus::Retrying);
    let claimed_b = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("task-b claim");
    assert_eq!(claimed_b.task.task_id, "task-b");
    assert!(
        orch.claim_next(PROJECT, "worker", 30, &clock, &redactor)
            .expect("claim")
            .is_none()
    );
    let history = orch.emergency_stop_history().expect("history");
    assert_eq!(history[1].action, "released");
    assert_eq!(history[1].selected_tasks.len(), 1);
    assert_eq!(history[1].selected_tasks[0].task_id, "task-a");
    assert_eq!(
        orch.release_emergency_stop("owner", 2, &[], None, &clock)
            .unwrap_err()
            .label(),
        "emergency_stop_not_active"
    );

    // Empty-selection release leaves every task halted until individually
    // controlled.
    let path = dir.path().join("empty.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&path, &clock);
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-x");
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-y");
    orch.activate_emergency_stop("owner", None, &clock)
        .expect("activate");
    let report = orch
        .release_emergency_stop("owner", 1, &[], None, &clock)
        .expect("empty release");
    assert!(!report.state.active);
    assert!(report.interrupted.iter().all(|task| !task.released));
    assert!(
        orch.claim_next(PROJECT, "worker", 30, &clock, &redactor)
            .expect("claim")
            .is_none()
    );
    let recovery = orch
        .recover(
            PROJECT,
            &mut NoopReceiver,
            &HashMap::new(),
            None,
            &clock,
            &redactor,
        )
        .expect("recovery");
    assert!(recovery.resumed.is_empty());
    assert!(recovery.blocked.iter().all(|blocked| {
        matches!(blocked.task_id.as_str(), "task-x" | "task-y")
            && blocked.reason == "emergency_stop_not_released"
    }));
    let retried = orch
        .retry_later(PROJECT, "task-x", 1, Some(NOW + 30), &clock, &redactor)
        .expect("explicit control");
    assert_eq!(retried.status, TaskStatus::Retrying);
    assert!(
        orch.claim_next(PROJECT, "worker", 30, &clock, &redactor)
            .expect("claim")
            .is_none()
    );
    clock.advance(31);
    let claimed_x = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("task-x claim");
    assert_eq!(claimed_x.task.task_id, "task-x");
    assert!(
        orch.claim_next(PROJECT, "worker", 30, &clock, &redactor)
            .expect("claim")
            .is_none()
    );
}

#[test]
fn activation_revokes_temporary_grants_and_watermark_blocks_old_authority() {
    // Supplied WP02 broker: temporary grants are revoked at activation.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("grants.sqlite");
    let clock = Arc::new(FixedClock::new(NOW));
    let redactor = Redactor::empty();
    let (approvals, broker) = build_stores(dir.path(), &clock);
    broker
        .store_grant(grant("g-temp", NOW, Some(NOW + 3600), false))
        .expect("store temp grant");
    broker
        .store_grant(grant("g-perm", NOW, None, false))
        .expect("store perm grant");
    broker
        .store_grant(grant("g-once", NOW, None, true))
        .expect("store once grant");
    broker
        .store_grant(grant("g-pre-revoked", NOW, None, false))
        .expect("store pre-revoked grant");
    broker.revoke_grant("g-pre-revoked").expect("pre-revoke");
    let mut orch = open_orch(&path, &clock);
    create_task(&mut orch, clock.as_ref(), &redactor, PROJECT, "task-a");
    orch.activate_emergency_stop("owner", Some(&broker), clock.as_ref())
        .expect("activate");
    let grants = broker.list_grants().expect("list grants");
    assert!(
        grants
            .iter()
            .find(|grant| grant.id == "g-temp")
            .expect("temp grant")
            .revoked
    );
    assert!(
        !grants
            .iter()
            .find(|grant| grant.id == "g-perm")
            .expect("perm grant")
            .revoked
    );
    assert!(
        grants
            .iter()
            .find(|grant| grant.id == "g-once")
            .expect("once grant")
            .revoked
    );
    assert!(
        grants
            .iter()
            .find(|grant| grant.id == "g-pre-revoked")
            .expect("pre-revoked grant")
            .revoked
    );
    orch.release_emergency_stop(
        "owner",
        1,
        &[task_ref(PROJECT, "task-a")],
        Some(&broker),
        clock.as_ref(),
    )
    .expect("release");
    let mut refs = HashMap::new();
    refs.insert(
        "task-a".to_string(),
        TaskAuthorityRefs {
            grant_ids: vec!["g-temp".to_string()],
            ..TaskAuthorityRefs::default()
        },
    );
    let mut checks = HashMap::new();
    checks.insert("task-a".to_string(), TaskRevalidation::all_clear());
    let authority = RecoveryAuthority {
        stores: AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        },
        refs: &refs,
    };
    let recovery = orch
        .recover(
            PROJECT,
            &mut NoopReceiver,
            &checks,
            Some(&authority),
            clock.as_ref(),
            &redactor,
        )
        .expect("recovery");
    assert!(recovery.resumed.is_empty());
    assert!(
        recovery
            .blocked
            .iter()
            .any(|blocked| blocked.task_id == "task-a" && blocked.reason == "grant_revoked")
    );

    // Activation without a broker store still records a durable watermark that
    // fails pre-stop grants and approvals closed; authority created after the
    // watermark passes ordinary revalidation.
    let dir2 = tempfile::tempdir().expect("tempdir 2");
    let path2 = dir2.path().join("watermark.sqlite");
    let clock2 = Arc::new(FixedClock::new(NOW));
    let (approvals2, broker2) = build_stores(dir2.path(), &clock2);
    broker2
        .store_grant(grant("g-old", NOW, None, false))
        .expect("store old grant");
    let scope_old = ApprovalScope {
        project_id: PROJECT.to_string(),
        task_id: "task-approval-old".to_string(),
        tool: "fixture".to_string(),
        operation: "op".to_string(),
        target: "target".to_string(),
        parameters: json!({}),
        credential_scope: vec![],
        risk: RiskTier::R2Modify,
    };
    let approval_old = approvals2.submit(scope_old.clone(), None, true).unwrap();
    approvals2
        .approve(&approval_old, &scope_old, "owner", None)
        .unwrap();

    let scope_pending = ApprovalScope {
        project_id: PROJECT.to_string(),
        task_id: "task-pending".to_string(),
        tool: "fixture".to_string(),
        operation: "op".to_string(),
        target: "target".to_string(),
        parameters: json!({}),
        credential_scope: vec![],
        risk: RiskTier::R2Modify,
    };
    let approval_pending = approvals2.submit(scope_pending, None, true).unwrap();
    let scope_denied = ApprovalScope {
        project_id: PROJECT.to_string(),
        task_id: "task-denied".to_string(),
        tool: "fixture".to_string(),
        operation: "op".to_string(),
        target: "target".to_string(),
        parameters: json!({}),
        credential_scope: vec![],
        risk: RiskTier::R2Modify,
    };
    let approval_denied = approvals2.submit(scope_denied, None, true).unwrap();
    approvals2.deny(&approval_denied).unwrap();

    let mut orch2 = open_orch(&path2, &clock2);
    for task in [
        "task-old",
        "task-approval-old",
        "task-pending",
        "task-denied",
        "task-new",
    ] {
        create_task(&mut orch2, clock2.as_ref(), &redactor, PROJECT, task);
    }
    orch2
        .activate_emergency_stop("owner", None, clock2.as_ref())
        .expect("activate without broker");
    // Fresh authority created after activation at a later timestamp.
    clock2.advance(1);
    broker2
        .store_grant(grant("g-new", clock2.now_unix_seconds(), None, false))
        .expect("store new grant");
    let scope_new = ApprovalScope {
        project_id: PROJECT.to_string(),
        task_id: "task-new".to_string(),
        tool: "fixture".to_string(),
        operation: "op".to_string(),
        target: "target".to_string(),
        parameters: json!({}),
        credential_scope: vec![],
        risk: RiskTier::R2Modify,
    };
    let approval_new = approvals2.submit(scope_new.clone(), None, true).unwrap();
    approvals2
        .approve(&approval_new, &scope_new, "owner", None)
        .unwrap();
    // Exercise the watermark without broker-side revocation for this case.
    orch2
        .release_emergency_stop(
            "owner",
            1,
            &[
                task_ref(PROJECT, "task-old"),
                task_ref(PROJECT, "task-approval-old"),
                task_ref(PROJECT, "task-pending"),
                task_ref(PROJECT, "task-denied"),
                task_ref(PROJECT, "task-new"),
            ],
            None,
            clock2.as_ref(),
        )
        .expect("release");
    let mut refs2 = HashMap::new();
    refs2.insert(
        "task-old".to_string(),
        TaskAuthorityRefs {
            grant_ids: vec!["g-old".to_string()],
            ..TaskAuthorityRefs::default()
        },
    );
    refs2.insert(
        "task-approval-old".to_string(),
        TaskAuthorityRefs {
            approval_ids: vec![approval_old.clone()],
            ..TaskAuthorityRefs::default()
        },
    );
    refs2.insert(
        "task-pending".to_string(),
        TaskAuthorityRefs {
            grant_ids: vec!["g-old".to_string()],
            approval_ids: vec![approval_pending.clone()],
            ..TaskAuthorityRefs::default()
        },
    );
    refs2.insert(
        "task-denied".to_string(),
        TaskAuthorityRefs {
            grant_ids: vec!["g-old".to_string()],
            approval_ids: vec![approval_denied.clone()],
            ..TaskAuthorityRefs::default()
        },
    );
    refs2.insert(
        "task-new".to_string(),
        TaskAuthorityRefs {
            grant_ids: vec!["g-new".to_string()],
            approval_ids: vec![approval_new.clone()],
            ..TaskAuthorityRefs::default()
        },
    );
    let mut checks2 = HashMap::new();
    for task in [
        "task-old",
        "task-approval-old",
        "task-pending",
        "task-denied",
        "task-new",
    ] {
        checks2.insert(task.to_string(), TaskRevalidation::all_clear());
    }
    let authority2 = RecoveryAuthority {
        stores: AuthorityStores {
            approvals: approvals2.as_ref(),
            broker: &broker2,
        },
        refs: &refs2,
    };
    let recovery = orch2
        .recover(
            PROJECT,
            &mut NoopReceiver,
            &checks2,
            Some(&authority2),
            clock2.as_ref(),
            &redactor,
        )
        .expect("recovery with watermark");
    let resumed: Vec<&str> = recovery
        .resumed
        .iter()
        .map(|task| task.task_id.as_str())
        .collect();
    assert_eq!(resumed, vec!["task-new"]);
    assert!(recovery.blocked.iter().any(|blocked| {
        blocked.task_id == "task-old" && blocked.reason == "emergency_stop_authority"
    }));
    assert!(recovery.blocked.iter().any(|blocked| {
        blocked.task_id == "task-approval-old" && blocked.reason == "emergency_stop_authority"
    }));
    assert!(recovery.blocked.iter().any(|blocked| {
        blocked.task_id == "task-pending" && blocked.reason == "approval_pending"
    }));
    assert!(recovery.blocked.iter().any(|blocked| {
        blocked.task_id == "task-denied" && blocked.reason == "approval_denied"
    }));
}

#[test]
fn schema_eleven_fails_closed_then_upgrades_without_backfill() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("legacy.sqlite");
    let raw = Connection::open(&path).expect("raw sqlite");
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .expect("schema table");
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 11) {
        raw.execute_batch(migration.sql).expect("migration");
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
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
    raw.execute(
        "INSERT INTO trigger_definitions
            (project_id, trigger_id, kind, timezone, interval_seconds, anchor_at, missed_policy, template, state, version, actor, created_at, updated_at, effective_from)
         VALUES ('project', 'legacy-trigger', 'interval', 'UTC', 60, 100, 'skip', 'legacy goal', 'enabled', 2, 'owner', 100, 100, 100)",
        [],
    )
    .expect("legacy trigger");
    drop(raw);

    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut legacy = Database::open(&path).expect("open legacy");
    assert_eq!(legacy.schema_version().expect("schema"), 11);

    let schema_errors = [
        legacy.emergency_stop_state().unwrap_err(),
        legacy.emergency_stop_report().unwrap_err(),
        legacy.emergency_stop_history().unwrap_err(),
        legacy
            .emergency_stop_task_gate(PROJECT, "legacy-task")
            .unwrap_err(),
        legacy.emergency_authority_watermark().unwrap_err(),
        legacy.activate_emergency_stop("owner", &clock).unwrap_err(),
        legacy
            .release_emergency_stop("owner", 1, &[], &clock)
            .unwrap_err(),
    ];
    for error in schema_errors {
        assert!(
            matches!(&error, StorageError::InvalidInput(reason) if reason == "emergency_stop_schema"),
            "unexpected schema refusal: {error:?}"
        );
    }
    assert!(
        legacy
            .emergency_start_block(PROJECT, "legacy-task")
            .expect("start gate")
            .is_none()
    );
    assert!(
        legacy
            .emergency_authority_watermark_gate()
            .expect("watermark gate")
            .is_none()
    );
    // Previous-schema paths keep working: claim and enabled trigger.
    let claim = support::legacy_claim(
        &mut legacy,
        &path,
        (PROJECT, "legacy-task"),
        "worker",
        30,
        &clock,
        &redactor,
    );
    assert_eq!(claim.task.task_id, "legacy-task");
    assert_eq!(
        legacy
            .get_trigger(PROJECT, "legacy-trigger")
            .expect("trigger")
            .state,
        TriggerState::Enabled
    );

    let applied = legacy.migrate(&clock).expect("migrate");
    assert_eq!(applied.len(), 40);
    assert_eq!(applied[0].name, "0012_emergency_stop");
    assert_eq!(applied[1].name, "0013_session_handover");
    assert_eq!(applied[2].name, "0014_eta");
    assert_eq!(applied[3].name, "0015_quota_failover");
    assert_eq!(applied[4].name, "0016_route_scope_policy");
    assert_eq!(applied[5].name, "0017_route_health_clock");
    assert_eq!(applied[6].name, "0018_context_engine");
    assert_eq!(applied[7].name, "0019_context_profiles");
    assert_eq!(applied[8].name, "0020_context_inspector_cache");
    assert_eq!(applied[9].name, "0021_project_knowledge");
    assert_eq!(applied[10].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[11].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[12].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[13].name, "0025_knowledge_telemetry");
    assert_eq!(applied[14].name, "0026_extensions");
    assert_eq!(applied[16].name, "0028_extension_workers");
    assert_eq!(applied[17].version, 29);
    assert_eq!(applied[17].name, "0029_extension_hooks_workflows");
    assert_eq!(legacy.schema_version().expect("schema"), 51);
    let state = legacy.emergency_stop_state().expect("state");
    assert!(!state.active);
    assert_eq!((state.version, state.stop_epoch), (0, 0));
    assert!(legacy.emergency_stop_history().expect("history").is_empty());
    assert!(
        legacy
            .emergency_stop_report()
            .expect("report")
            .interrupted
            .is_empty()
    );
    assert!(
        legacy
            .emergency_authority_watermark()
            .expect("watermark")
            .is_none()
    );
    // No rows backfilled: enabled trigger and running task stay untouched.
    let trigger = legacy
        .get_trigger(PROJECT, "legacy-trigger")
        .expect("trigger");
    assert_eq!(trigger.state, TriggerState::Enabled);
    assert_eq!(trigger.version, 2);
    let preserved = legacy.get_task(PROJECT, "legacy-task").expect("task");
    assert_eq!(preserved.status, TaskStatus::Running);
    assert_eq!(preserved.attempt, 1);
    // Activation now snapshots the legacy rows.
    let report = legacy
        .activate_emergency_stop("owner", &clock)
        .expect("activate after upgrade");
    assert_eq!(report.state.stop_epoch, 1);
    assert_eq!(report.interrupted.len(), 1);
    assert_eq!(report.interrupted[0].task_id, "legacy-task");
    assert_eq!(report.halted_triggers.len(), 1);
    assert_eq!(report.halted_triggers[0].trigger_id, "legacy-trigger");
}

#[test]
fn activation_and_release_roll_back_on_late_storage_failure() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("rollback.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-a");
    let draft = interval_draft("tick-r", 60);
    orch.create_trigger(PROJECT, &draft, &clock, &redactor)
        .expect("create trigger");
    activate_trigger(&mut orch, &clock, "tick-r", 1);

    // Fail activation after state, history and task snapshot rows were written
    // and while disabling the enabled trigger.
    {
        let raw = Connection::open(&path).expect("raw sqlite");
        raw.execute_batch(
            "CREATE TRIGGER fail_trigger_update BEFORE UPDATE ON trigger_definitions
             BEGIN SELECT RAISE(ABORT, 'injected_failure'); END;",
        )
        .expect("trigger");
    }
    let failed = orch
        .activate_emergency_stop("owner", None, &clock)
        .unwrap_err();
    assert_eq!(failed.label(), "storage_error");
    let state = orch.emergency_stop_state().expect("state");
    assert!(!state.active);
    assert_eq!((state.version, state.stop_epoch), (0, 0));
    assert!(orch.emergency_stop_history().expect("history").is_empty());
    assert!(
        orch.emergency_stop_report()
            .expect("report")
            .interrupted
            .is_empty()
    );
    let trigger = orch.get_trigger(PROJECT, "tick-r").expect("trigger");
    assert_eq!(trigger.state, TriggerState::Enabled);
    assert_eq!(trigger.version, 2);
    {
        let raw = Connection::open(&path).expect("raw sqlite");
        raw.execute_batch("DROP TRIGGER fail_trigger_update;")
            .expect("drop trigger");
    }

    orch.activate_emergency_stop("owner", None, &clock)
        .expect("activation succeeds after rollback");
    let task_before = orch.database().get_task(PROJECT, "task-a").unwrap();

    // Fail release after the state update and selection insert.
    {
        let raw = Connection::open(&path).expect("raw sqlite");
        raw.execute_batch(
            "CREATE TRIGGER fail_release_history BEFORE INSERT ON emergency_stop_history
             WHEN NEW.action = 'released'
             BEGIN SELECT RAISE(ABORT, 'injected_release'); END;",
        )
        .expect("release trigger");
    }
    let failed = orch
        .release_emergency_stop("owner", 1, &[task_ref(PROJECT, "task-a")], None, &clock)
        .unwrap_err();
    assert_eq!(failed.label(), "storage_error");
    let state = orch.emergency_stop_state().expect("state");
    assert!(state.active);
    assert_eq!((state.version, state.stop_epoch), (1, 1));
    assert_eq!(orch.emergency_stop_history().expect("history").len(), 1);
    let report = orch.emergency_stop_report().expect("report");
    assert!(report.interrupted.iter().all(|task| !task.released));
    assert_eq!(
        orch.database().get_task(PROJECT, "task-a").unwrap(),
        task_before
    );
    assert_eq!(
        orch.claim_next(PROJECT, "worker", 30, &clock, &redactor)
            .unwrap_err()
            .label(),
        "emergency_stop_active"
    );
    {
        let raw = Connection::open(&path).expect("raw sqlite");
        raw.execute_batch("DROP TRIGGER fail_release_history;")
            .expect("drop release trigger");
    }
    let report = orch
        .release_emergency_stop("owner", 1, &[task_ref(PROJECT, "task-a")], None, &clock)
        .expect("release succeeds after rollback");
    assert!(!report.state.active);
    assert_eq!(report.state.version, 2);
    assert!(
        report
            .interrupted
            .iter()
            .find(|task| task.task_id == "task-a")
            .unwrap()
            .released
    );
}

#[derive(Default)]
struct CountingReceiver {
    dispatch: Cell<usize>,
    read_back: Cell<usize>,
}

impl EffectReceiver for CountingReceiver {
    fn dispatch(
        &mut self,
        _idem_key: &str,
        _effect_id: &str,
        _payload_json: &str,
    ) -> Result<Value, ReceiverError> {
        self.dispatch.set(self.dispatch.get() + 1);
        Ok(Value::Null)
    }

    fn read_back(&self, _idem_key: &str) -> ReadBack {
        self.read_back.set(self.read_back.get() + 1);
        ReadBack::NotApplied
    }
}

#[test]
fn durable_delegation_dispatch_refuses_active_stop_before_authority_or_debit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("delegation.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-d");
    let claimed = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    let task_before = orch.database().get_task(PROJECT, "task-d").expect("task");
    let lease_before = orch.database().get_lease(PROJECT, "task-d").expect("lease");
    let events_before = match orch
        .database()
        .replay(PROJECT, "task-d", None)
        .expect("replay")
    {
        ReplayOutcome::Events(page) => page.events.len(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    orch.activate_emergency_stop("owner", None, &clock)
        .expect("activate");

    let assignment = Assignment {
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
        budget: DelegationBudget {
            tokens: 10,
            micros_eur: 0,
            seconds: 5,
        },
    };
    let authority = DelegationAuthority {
        stores: None,
        refs: TaskAuthorityRefs::default(),
    };
    let pool = DelegationPool::new(&Instant::now);
    let scope = pool
        .root(DelegationBudget {
            tokens: 100,
            micros_eur: 100,
            seconds: 30,
        })
        .expect("scope");
    let fence = DelegationFence::from_claim(&claimed).expect("fence");
    let mut dispatched = 0usize;
    let outcome = scope.dispatch_durable(
        orch.database_mut(),
        DurableAssignment {
            fence,
            slot: "slot-a",
            assignment: &assignment,
            authority: &authority,
        },
        &clock,
        &redactor,
        |_id, _, _, _| {
            dispatched += 1;
            Claim::Failed
        },
        |_, _, _| None,
    );
    assert_eq!(dispatched, 0);
    assert!(
        matches!(
            outcome,
            Err(DurableError::Storage(StorageError::Emergency(
                "emergency_stop_active"
            )))
        ),
        "unexpected outcome: {outcome:?}"
    );
    assert!(
        orch.database()
            .get_delegation(PROJECT, "task-d", "slot-a")
            .expect("delegations")
            .is_none()
    );
    assert_eq!(
        orch.database().get_task(PROJECT, "task-d").expect("task"),
        task_before
    );
    assert_eq!(
        orch.database().get_lease(PROJECT, "task-d").expect("lease"),
        lease_before
    );
    let events_after = match orch
        .database()
        .replay(PROJECT, "task-d", None)
        .expect("replay")
    {
        ReplayOutcome::Events(page) => page.events.len(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    assert_eq!(events_after, events_before);
}

#[test]
fn released_halted_task_stays_blocked_on_every_start_path() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("halted.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-live");
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-a");
    let claimed = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    let fence = DelegationFence::from_claim(&claimed).expect("fence");
    orch.database_mut()
        .start_delegation(fence, "root-slot", true, &clock)
        .expect("root delegation");
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-live",
                idem_key: "idem-prepared",
                effect_id: "effect-prepared",
                payload: &json!({"step": "prepared"}),
            },
            &clock,
            &redactor,
        )
        .expect("prepare");
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-live",
                idem_key: "idem-conf",
                effect_id: "effect-conf",
                payload: &json!({"step": "confirmed"}),
            },
            &clock,
            &redactor,
        )
        .expect("prepare confirm");
    orch.database_mut()
        .try_mark_dispatched("idem-conf", &clock, &redactor)
        .expect("dispatch confirm");
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-waiting");
    orch.database_mut()
        .mark_waiting(
            &WaitRequest {
                project_id: PROJECT,
                task_id: "task-waiting",
                expected_version: 1,
                reason: WaitReason::Input,
                resume_policy: ResumePolicy::Auto,
                next_eligible_at: None,
            },
            &clock,
            &redactor,
        )
        .expect("waiting");
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-paused");
    orch.pause(
        PROJECT,
        "task-paused",
        1,
        &CheckpointDraft::minimal(1, "goal", "next"),
        &clock,
        &redactor,
    )
    .expect("pause");
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-cancelled");
    orch.cancel(PROJECT, "task-cancelled", 1, &clock, &redactor)
        .expect("cancel");
    create_task(&mut orch, &clock, &redactor, PROJECT, "task-stopped");
    orch.stop(PROJECT, "task-stopped", 1, None, &clock, &redactor)
        .expect("stop");

    let snap = |orch: &Orchestrator| -> String {
        let tasks = orch.database().list_tasks(PROJECT).expect("tasks");
        let journal = format!(
            "{:?}{:?}",
            orch.database()
                .get_journal("idem-prepared")
                .expect("journal"),
            orch.database().get_journal("idem-conf").expect("journal")
        );
        let lease = format!(
            "{:?}",
            orch.database()
                .get_lease(PROJECT, "task-live")
                .expect("lease")
        );
        let stable = FixedClock::new(NOW);
        let delegations = orch
            .database()
            .list_delegations(PROJECT, "task-live", &stable)
            .expect("delegations");
        let mut events = 0usize;
        for task in &tasks {
            if let ReplayOutcome::Events(page) = orch
                .database()
                .replay(PROJECT, &task.task_id, None)
                .expect("replay")
            {
                events += page.events.len();
            }
        }
        format!("{tasks:?}|{journal}|{lease}|{delegations:?}|{events}")
    };
    orch.activate_emergency_stop("owner", None, &clock)
        .expect("activate");
    let after_activate = snap(&orch);
    let mut receiver = CountingReceiver::default();

    // Active stop: every journal, control and promotion path refuses with the
    // fixed active label and no receiver call or mutation.
    let new_effect = NewEffect {
        project_id: PROJECT,
        task_id: "task-a",
        idem_key: "idem-new",
        effect_id: "effect-new",
        payload: &json!({"step": "new"}),
    };
    assert!(matches!(
        orch.database_mut()
            .prepare_effect(&new_effect, &clock, &redactor)
            .unwrap_err(),
        StorageError::Emergency("emergency_stop_active")
    ));
    assert!(matches!(
        orch.database_mut()
            .try_mark_dispatched("idem-prepared", &clock, &redactor)
            .unwrap_err(),
        StorageError::Emergency("emergency_stop_active")
    ));
    assert!(matches!(
        orch.database_mut()
            .mark_dispatched("idem-conf", &clock, &redactor)
            .unwrap_err(),
        StorageError::Emergency("emergency_stop_active")
    ));
    assert!(matches!(
        orch.database_mut()
            .confirm_effect("idem-conf", &json!({"ok": true}), &clock, &redactor)
            .unwrap_err(),
        StorageError::Emergency("emergency_stop_active")
    ));
    assert!(matches!(
        orch.database_mut()
            .mark_effect_uncertain("idem-conf", "reason", &clock, &redactor)
            .unwrap_err(),
        StorageError::Emergency("emergency_stop_active")
    ));
    assert!(matches!(
        orch.database_mut()
            .reject_effect("idem-prepared", "reason", &clock, &redactor)
            .unwrap_err(),
        StorageError::Emergency("emergency_stop_active")
    ));
    assert!(matches!(
        orch.database_mut()
            .requeue_waiting(PROJECT, "task-waiting", 2, &clock, &redactor)
            .unwrap_err(),
        StorageError::Emergency("emergency_stop_active")
    ));
    assert!(matches!(
        orch.database_mut()
            .settle_delegation(fence, "root-slot", DelegationState::Verified, &clock)
            .unwrap_err(),
        StorageError::Emergency("emergency_stop_active")
    ));
    assert!(matches!(
        orch.database_mut()
            .settle_verified_delegation(
                fence,
                "root-slot",
                &[NonZeroU32::new(1).expect("receipt")],
                &clock,
            )
            .unwrap_err(),
        StorageError::Emergency("emergency_stop_active")
    ));
    assert!(matches!(
        orch.database_mut()
            .reconcile_delegation(
                PROJECT,
                "task-live",
                "root-slot",
                DelegationState::Verified,
                &clock,
            )
            .unwrap_err(),
        StorageError::Emergency("emergency_stop_active")
    ));
    assert!(matches!(
        orch.database_mut()
            .check_delegation_fence(fence, &clock)
            .unwrap_err(),
        StorageError::Emergency("emergency_stop_active")
    ));
    let promotion = ConflictPromotionRequest {
        project_id: PROJECT,
        task_id: "task-a",
        expected_task_version: 1,
        attempt: 1,
        write_target: "src/lib.rs",
        base_revision: "base-1",
        candidate: "candidate-1",
        actor: "owner",
        authority: ConflictPromotionAuthority {
            stores: None,
            refs: TaskAuthorityRefs::default(),
        },
    };
    assert_eq!(
        orch.promote_conflict(promotion, &mut receiver, &clock, &redactor)
            .unwrap_err()
            .label(),
        "emergency_stop_active"
    );
    let active_report = orch
        .recover(
            PROJECT,
            &mut receiver,
            &HashMap::new(),
            None,
            &clock,
            &redactor,
        )
        .expect("recover");
    assert!(active_report.resumed.is_empty());
    assert!(
        active_report
            .blocked
            .iter()
            .all(|blocked| blocked.reason == "emergency_stop_active")
    );
    assert_eq!(snap(&orch), after_activate);
    assert_eq!((receiver.dispatch.get(), receiver.read_back.get()), (0, 0));

    // Empty-selection release leaves every halted task blocked on all start
    // paths of the storage and orchestrator boundary.
    let report = orch
        .release_emergency_stop("owner", 1, &[], None, &clock)
        .expect("empty release");
    assert!(!report.state.active);
    assert_eq!(report.state.version, 2);
    let evidence = [NonZeroU32::new(1).expect("receipt")];
    let attempts: Vec<(Result<(), StorageError>, &str)> = vec![
        (
            orch.database_mut()
                .start_delegation(fence, "new-slot", true, &clock)
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
        (
            orch.database_mut()
                .start_nested_delegation(fence, "root-slot", "child", true, &clock)
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
        (
            orch.database_mut()
                .prepare_effect(&new_effect, &clock, &redactor)
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
        (
            orch.database_mut()
                .try_mark_dispatched("idem-prepared", &clock, &redactor)
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
        (
            orch.database_mut()
                .mark_dispatched("idem-conf", &clock, &redactor)
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
        (
            orch.database_mut()
                .confirm_effect("idem-conf", &json!({"ok": true}), &clock, &redactor)
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
        (
            orch.database_mut()
                .mark_effect_uncertain("idem-conf", "reason", &clock, &redactor)
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
        (
            orch.database_mut()
                .reject_effect("idem-prepared", "reason", &clock, &redactor)
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
        (
            orch.database_mut()
                .requeue_waiting(PROJECT, "task-waiting", 2, &clock, &redactor)
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
        (
            orch.database_mut()
                .recover_task(PROJECT, "task-live", &mut receiver, &clock, &redactor)
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
        (
            orch.database_mut()
                .reclaim_stale_lease(PROJECT, "task-live", &FixedClock::new(NOW + 120), &redactor)
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
        (
            orch.database_mut()
                .settle_delegation(fence, "root-slot", DelegationState::Verified, &clock)
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
        (
            orch.database_mut()
                .settle_verified_delegation(fence, "root-slot", &evidence, &clock)
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
        (
            orch.database_mut()
                .reconcile_delegation(
                    PROJECT,
                    "task-live",
                    "root-slot",
                    DelegationState::Verified,
                    &clock,
                )
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
        (
            orch.database_mut()
                .check_delegation_fence(fence, &clock)
                .map(|_| ()),
            "emergency_stop_not_released",
        ),
    ];
    for (result, expected) in attempts {
        match result {
            Err(StorageError::Emergency(label)) => assert_eq!(label, expected),
            other => panic!("unexpected result: {other:?}"),
        }
    }
    let post_assignment = Assignment {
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
        budget: DelegationBudget {
            tokens: 10,
            micros_eur: 0,
            seconds: 5,
        },
    };
    let post_authority = DelegationAuthority {
        stores: None,
        refs: TaskAuthorityRefs::default(),
    };
    let post_pool = DelegationPool::new(&Instant::now);
    let post_scope = post_pool
        .root(DelegationBudget {
            tokens: 100,
            micros_eur: 100,
            seconds: 30,
        })
        .expect("scope");
    let mut post_dispatched = 0usize;
    let post_outcome = post_scope.dispatch_durable(
        orch.database_mut(),
        DurableAssignment {
            fence,
            slot: "dispatch-slot",
            assignment: &post_assignment,
            authority: &post_authority,
        },
        &clock,
        &redactor,
        |_id, _, _, _| {
            post_dispatched += 1;
            Claim::Failed
        },
        |_, _, _| None,
    );
    assert_eq!(post_dispatched, 0);
    assert!(matches!(
        post_outcome,
        Err(DurableError::Storage(StorageError::Emergency(
            "emergency_stop_not_released"
        )))
    ));
    assert!(
        orch.database()
            .get_delegation(PROJECT, "task-live", "dispatch-slot")
            .expect("delegations")
            .is_none()
    );
    assert!(
        orch.claim_next(PROJECT, "worker", 30, &clock, &redactor)
            .expect("claim")
            .is_none()
    );
    let recovery = orch
        .recover(
            PROJECT,
            &mut receiver,
            &HashMap::new(),
            None,
            &clock,
            &redactor,
        )
        .expect("recover");
    assert!(recovery.resumed.is_empty());
    for task in [
        "task-live",
        "task-a",
        "task-waiting",
        "task-paused",
        "task-stopped",
    ] {
        assert!(
            recovery
                .blocked
                .iter()
                .any(|blocked| blocked.task_id == task
                    && blocked.reason == "emergency_stop_not_released"),
            "missing blocked {task}"
        );
    }
    assert_eq!(snap(&orch), after_activate);
    assert_eq!((receiver.dispatch.get(), receiver.read_back.get()), (0, 0));

    // Explicit control clears only the controlled task.
    let retried = orch
        .retry_later(PROJECT, "task-waiting", 2, None, &clock, &redactor)
        .expect("explicit control");
    assert_eq!(retried.status, TaskStatus::Retrying);
    let claimed_waiting = orch
        .claim_next(PROJECT, "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("controlled task claims");
    assert_eq!(claimed_waiting.task.task_id, "task-waiting");
    assert!(
        orch.claim_next(PROJECT, "worker", 30, &clock, &redactor)
            .expect("claim")
            .is_none()
    );
    let paused_version = orch
        .database()
        .get_task(PROJECT, "task-paused")
        .expect("task")
        .version;
    let resumed = orch
        .resume(PROJECT, "task-paused", paused_version, &clock, &redactor)
        .expect("resume control");
    assert_eq!(resumed.status, TaskStatus::Queued);
    let cancelled_version = orch
        .database()
        .get_task(PROJECT, "task-cancelled")
        .expect("task")
        .version;
    let retried = orch
        .retry(
            PROJECT,
            "task-cancelled",
            cancelled_version,
            None,
            &clock,
            &redactor,
        )
        .expect("retry control");
    assert_eq!(retried.status, TaskStatus::Queued);
    let stopped_version = orch
        .database()
        .get_task(PROJECT, "task-stopped")
        .expect("task")
        .version;
    let restarted = orch
        .restart(
            PROJECT,
            "task-stopped",
            stopped_version,
            &json!({"strategy": "fresh-start", "limit": 1}),
            &clock,
            &redactor,
        )
        .expect("restart control");
    assert_eq!(restarted.status, TaskStatus::Queued);
    let report = orch.emergency_stop_report().expect("report");
    for task in ["task-paused", "task-stopped"] {
        assert!(
            report
                .interrupted
                .iter()
                .find(|entry| entry.task_id == task)
                .expect("halted entry")
                .released
        );
    }
    assert!(
        !report
            .interrupted
            .iter()
            .find(|entry| entry.task_id == "task-a")
            .expect("halted entry")
            .released
    );
}

#[test]
fn grant_revocation_failure_keeps_stop_active_with_fixed_label() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("revocation.sqlite");
    let clock = Arc::new(FixedClock::new(NOW));
    let redactor = Redactor::empty();
    let (_, broker) = build_stores(dir.path(), &clock);
    broker
        .store_grant(grant("g-temp", NOW, Some(NOW + 3600), false))
        .expect("store temp grant");
    let raw = Connection::open(dir.path().join("grants.sqlite")).expect("grant sqlite");
    raw.execute_batch(
        "CREATE TRIGGER refuse_revoke BEFORE UPDATE OF revoked ON broker_grants
         BEGIN SELECT RAISE(ABORT, 'injected_revoke_failure'); END;",
    )
    .expect("install failure trigger");
    let mut orch = open_orch(&path, &clock);
    create_task(&mut orch, clock.as_ref(), &redactor, PROJECT, "task-a");
    assert_eq!(
        orch.release_emergency_stop("owner", 1, &[], Some(&broker), clock.as_ref())
            .unwrap_err()
            .label(),
        "emergency_stop_not_active"
    );
    let error = orch
        .activate_emergency_stop("owner", Some(&broker), clock.as_ref())
        .unwrap_err();
    assert_eq!(error.label(), "emergency_stop_grant_revoke_failed");
    let state = orch.emergency_stop_state().expect("state");
    assert!(state.active);
    assert_eq!(state.version, 1);
    let history = orch.emergency_stop_history().expect("history");
    let selected = [task_ref(PROJECT, "task-a")];
    assert_eq!(
        orch.release_emergency_stop("owner", 2, &selected, Some(&broker), clock.as_ref())
            .unwrap_err()
            .label(),
        "emergency_stop_version_conflict"
    );
    assert_eq!(
        orch.release_emergency_stop("owner", 1, &selected, Some(&broker), clock.as_ref())
            .unwrap_err()
            .label(),
        "emergency_stop_grant_revoke_failed"
    );
    assert_eq!(orch.emergency_stop_state().expect("state"), state);
    assert_eq!(orch.emergency_stop_history().expect("history"), history);
    assert_eq!(
        orch.emergency_stop_task_gate(PROJECT, "task-a").unwrap(),
        Some("emergency_stop_active")
    );
    let revoked = |id: &str| {
        broker
            .list_grants()
            .unwrap()
            .into_iter()
            .find(|grant| grant.id == id)
            .unwrap()
            .revoked
    };
    assert!(!revoked("g-temp"));

    raw.execute_batch("DROP TRIGGER refuse_revoke;")
        .expect("remove failure trigger");
    raw.execute_batch("ALTER TABLE broker_grants RENAME TO unavailable_grants;")
        .expect("make grant listing unavailable");
    assert_eq!(
        orch.release_emergency_stop("owner", 1, &selected, Some(&broker), clock.as_ref())
            .unwrap_err()
            .label(),
        "emergency_stop_grant_revoke_failed"
    );
    assert_eq!(orch.emergency_stop_state().expect("state"), state);
    assert_eq!(orch.emergency_stop_history().expect("history"), history);
    raw.execute_batch("ALTER TABLE unavailable_grants RENAME TO broker_grants;")
        .expect("restore grant listing");
    clock.advance(1);
    for (id, created_at, one_time) in [
        ("g-future", NOW + 2, true),
        ("g-new", NOW + 1, true),
        ("g-permanent", NOW, false),
    ] {
        broker
            .store_grant(grant(id, created_at, None, one_time))
            .unwrap();
    }
    let released = orch
        .release_emergency_stop("owner", 1, &selected, Some(&broker), clock.as_ref())
        .expect("release after grant store repair");
    assert!(!released.state.active);
    assert_eq!(released.state.version, 2);
    assert!(
        released
            .interrupted
            .iter()
            .any(|entry| entry.task_id == "task-a" && entry.released)
    );
    assert!(revoked("g-temp"));
    assert!(revoked("g-future"));
    assert!(!revoked("g-new"));
    assert!(!revoked("g-permanent"));
}

#[test]
fn stop_history_and_report_are_bounded_and_reactivation_advances_epoch_and_watermark() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("bounds.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&path, &clock);
    for index in 0..260 {
        create_task(
            &mut orch,
            &clock,
            &redactor,
            PROJECT,
            &format!("task-{index:03}"),
        );
    }
    let first = orch
        .activate_emergency_stop("owner", None, &clock)
        .expect("activate");
    assert_eq!(first.state.stop_epoch, 1);
    assert_eq!(first.interrupted.len(), MAX_EMERGENCY_REPORT_ROWS);
    assert_eq!(
        orch.emergency_stop_report()
            .expect("report")
            .interrupted
            .len(),
        MAX_EMERGENCY_REPORT_ROWS
    );
    assert_eq!(
        orch.release_emergency_stop("owner", 1, &[], None, &clock)
            .expect("release")
            .state
            .version,
        2
    );
    clock.advance(100);
    let second = orch
        .activate_emergency_stop("owner", None, &clock)
        .expect("second activate");
    assert_eq!((second.state.version, second.state.stop_epoch), (3, 2));
    assert_eq!(second.state.activated_at, Some(NOW + 100));
    assert_eq!(
        orch.database()
            .emergency_authority_watermark()
            .expect("watermark"),
        Some(NOW + 100)
    );
    assert_eq!(
        orch.release_emergency_stop("owner", 3, &[], None, &clock)
            .expect("second release")
            .state
            .version,
        4
    );
    let mut version = 4u32;
    for _ in 0..40 {
        clock.advance(1);
        let activated = orch
            .activate_emergency_stop("owner", None, &clock)
            .expect("activate cycle");
        version += 1;
        assert_eq!(activated.state.version, version);
        let released = orch
            .release_emergency_stop("owner", version, &[], None, &clock)
            .expect("release cycle");
        version += 1;
        assert_eq!(released.state.version, version);
    }
    let history = orch.emergency_stop_history().expect("history");
    assert_eq!(history.len(), 64);
    assert!(
        history
            .windows(2)
            .all(|pair| pair[0].version < pair[1].version)
    );
    assert_eq!(history.last().expect("latest").version, version);
    assert_eq!(orch.emergency_stop_state().expect("state").stop_epoch, 42);
    assert_eq!(
        orch.emergency_stop_state().expect("state").activated_at,
        Some(NOW + 100 + 40)
    );
}
