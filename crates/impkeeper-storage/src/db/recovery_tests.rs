use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::redaction::Redactor;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};

use super::*;
use crate::{
    DelegationFence, GoalContractDraft, ProgressOutcome, ProgressReportInput, ReceiverError,
};

const PROJECT: &str = "project";
const TASK: &str = "task";

struct ReadBackProbe {
    writer: Arc<Mutex<Database>>,
    read_backs: RefCell<Vec<String>>,
    dispatches: u32,
    writer_was_locked: Cell<bool>,
}

impl EffectReceiver for ReadBackProbe {
    fn dispatch(&mut self, _: &str, _: &str, _: &str) -> Result<Value, ReceiverError> {
        self.dispatches += 1;
        Ok(Value::Null)
    }

    fn read_back(&self, key: &str) -> ReadBack {
        self.read_backs.borrow_mut().push(key.to_owned());
        if key == "effect-a" {
            // A nonblocking lock probe, not a write. No waiting or re-entry
            // on the recovery connection.
            let writer = self.writer.lock().unwrap();
            match writer.conn.execute_batch("BEGIN IMMEDIATE") {
                Ok(()) => writer.conn.execute_batch("ROLLBACK").unwrap(),
                Err(error) => self
                    .writer_was_locked
                    .set(error.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy)),
            }
        }
        ReadBack::Applied {
            receipt: json!({"applied": key}),
        }
    }
}

fn progress_input(claim: &crate::ClaimedTask, checkpoint_version: u32) -> ProgressReportInput<'_> {
    ProgressReportInput {
        fence: DelegationFence::from_claim(claim).unwrap(),
        checkpoint_version,
        touched_paths: &[],
        step_tags: &[],
        tokens_spent: 1,
        cost_spent_micros: 0,
        criteria: &[],
        evidence: &[],
        artifacts: &[],
    }
}

#[test]
fn recovery_admits_each_read_back_under_the_writer_lock_and_stops_between_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("recovery.sqlite");
    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut recovery = Database::open(&path).unwrap();
    recovery.migrate(&clock).unwrap();
    for step in crate::setup::SETUP_STEPS {
        recovery.complete_setup_step(step, &json!({}), 100).unwrap();
    }
    recovery.activate_setup(100).unwrap();
    recovery
        .create_task(PROJECT, TASK, &clock, &redactor)
        .unwrap();
    recovery
        .record_goal_contract(
            GoalContractDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: 1,
                criteria: &["criterion"],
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
        .unwrap();
    let mut claim = recovery
        .claim_next_task(PROJECT, "worker", 60, &clock, &redactor)
        .unwrap()
        .unwrap();
    for step in 1..=2 {
        recovery
            .save_checkpoint(PROJECT, TASK, step, &json!({}), &clock, &redactor)
            .unwrap();
        claim.task = recovery.get_task(PROJECT, TASK).unwrap();
        if step == 1 {
            let first = recovery
                .record_checkpoint_progress(progress_input(&claim, 1), &clock, &redactor)
                .unwrap();
            assert!(first.stagnation_stop.is_none());
        }
    }
    for key in ["effect-a", "effect-b", "effect-c"] {
        recovery
            .prepare_effect(
                &NewEffect {
                    project_id: PROJECT,
                    task_id: TASK,
                    idem_key: key,
                    effect_id: key,
                    payload: &Value::Null,
                },
                &clock,
                &redactor,
            )
            .unwrap();
        recovery.mark_dispatched(key, &clock, &redactor).unwrap();
    }
    let before = ["effect-b", "effect-c"].map(|key| recovery.get_journal(key).unwrap());
    let event_count = select_events_after(&recovery.conn, PROJECT, TASK, 0)
        .unwrap()
        .len();
    let writer = Arc::new(Mutex::new(Database::open(&path).unwrap()));
    writer
        .lock()
        .unwrap()
        .conn
        .busy_timeout(Duration::ZERO)
        .unwrap();
    let mut receiver = ReadBackProbe {
        writer: writer.clone(),
        read_backs: RefCell::default(),
        dispatches: 0,
        writer_was_locked: Cell::new(false),
    };

    // At SQL prepare time the second BEGIN has not acquired a lock yet.
    // Persist a real stop on the other connection in that exact inter-row gap.
    let mut begins = 0;
    let stop_writer = writer.clone();
    recovery
        .conn
        .authorizer(Some(move |ctx: AuthContext<'_>| {
            if matches!(
                ctx.action,
                AuthAction::Transaction {
                    operation: TransactionOperation::Begin
                }
            ) {
                begins += 1;
                if begins == 2 {
                    let result = stop_writer
                        .lock()
                        .unwrap()
                        .record_checkpoint_progress(progress_input(&claim, 2), &clock, &redactor)
                        .expect("persist stop between row transactions");
                    assert_eq!(result.report.outcome, ProgressOutcome::StagnationDetected);
                }
            }
            Authorization::Allow
        }))
        .unwrap();

    let result = recovery.recover_task(
        PROJECT,
        TASK,
        &mut receiver,
        &FixedClock::new(100),
        &Redactor::empty(),
    );
    assert_eq!(receiver.read_backs.into_inner(), ["effect-a"]);
    assert!(receiver.writer_was_locked.get());
    assert_eq!(receiver.dispatches, 0);
    assert!(matches!(
        result,
        Err(StorageError::Drift("stagnation_strategy_required"))
    ));
    let writer = writer.lock().unwrap();
    let first = writer.get_journal("effect-a").unwrap();
    assert_eq!(first.state, JournalState::Reconciled);
    assert_eq!(first.receipt, Some(json!({"applied": "effect-a"})));
    assert_eq!(
        ["effect-b", "effect-c"].map(|key| writer.get_journal(key).unwrap()),
        before
    );
    let events = select_events_after(&writer.conn, PROJECT, TASK, 0).unwrap();
    assert_eq!(events.len(), event_count + 2);
    assert_eq!(events[event_count].event_type, EventType::EffectReconciled);
    assert_eq!(
        events[event_count + 1].payload["reason"],
        "stagnation_detected"
    );
}
