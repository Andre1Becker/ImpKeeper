use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};
use synapbench_core::DB_SCHEMA_VERSION;
use synapbench_core::clock::FixedClock;
use synapbench_core::event::{EventEnvelope, EventType, NewEvent};
use synapbench_core::ids::DeterministicRandom;
use synapbench_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use synapbench_core::task::TaskStatus;
use synapbench_storage::{
    Database, EffectReceiver, JournalState, NewEffect, ReadBackMode, RecoveryOutcome,
    ReplayOutcome, SqliteEffectReceiver, StorageError, Transition, migrations,
};

const NOW: i64 = 1_767_225_600;

fn open_db(dir: &tempfile::TempDir) -> (Database, FixedClock, std::path::PathBuf) {
    let path = dir.path().join("synapbench.sqlite");
    let clock = FixedClock::new(NOW);
    let mut random = DeterministicRandom::new(42);
    let db = Database::open_migrated(&path, &clock, &mut random).expect("open migrated");
    (db, clock, path)
}

fn event_count(db: &Database) -> usize {
    match db.replay("project-a", "task-1", None).expect("replay") {
        ReplayOutcome::Events(page) => page.events.len(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

fn events(db: &Database) -> Vec<EventEnvelope> {
    match db.replay("project-a", "task-1", None).expect("replay") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

struct FailingRedactor;

impl PayloadRedactor for FailingRedactor {
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Err(RedactionError::Failed)
    }
}

#[test]
fn migrations_are_idempotent_and_fts5_is_project_scoped() {
    assert_eq!(migrations::latest_version(), i64::from(DB_SCHEMA_VERSION));
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("migrate.sqlite");
    let clock = FixedClock::new(NOW);
    let mut db = Database::open(&path).expect("open");
    let applied = db.migrate(&clock).expect("migrate");
    assert_eq!(applied.len(), 3);
    assert_eq!(applied[0].name, "0001_foundation");
    assert_eq!(applied[1].name, "0002_security");
    assert_eq!(applied[2].name, "0003_provider_catalog");
    assert_eq!(db.schema_version().expect("version"), 3);
    assert!(db.migrate(&clock).expect("re-migrate").is_empty());

    let redactor = Redactor::empty();
    db.create_task("project-a", "task-1", &clock, &redactor)
        .expect("create a");
    db.create_task("project-b", "task-2", &clock, &redactor)
        .expect("create b");
    let hits_a = db.search_events("project-a", "project-a").expect("fts a");
    assert_eq!(hits_a.len(), 1);
    assert_eq!(hits_a[0].task_id, "task-1");
    let hits_b = db.search_events("project-b", "project-a").expect("fts b");
    assert!(hits_b.is_empty());
    // FTS query for a term only present in project-b must not leak into a.
    assert!(
        db.search_events("project-a", "project-b")
            .expect("fts cross")
            .is_empty()
    );
}

#[test]
fn state_and_events_commit_or_rollback_together() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    let created = db
        .create_task("project-a", "task-1", &clock, &redactor)
        .expect("create");
    assert_eq!(created.event_type, EventType::TaskCreated);
    assert_eq!(event_count(&db), 1);

    let running = db
        .transition_task(
            &Transition {
                project_id: "project-a",
                task_id: "task-1",
                expected_version: 1,
                new_status: TaskStatus::Running,
                wait_reason: None,
                step: Some(1),
                events: vec![NewEvent::new(
                    EventType::TaskStatusChanged,
                    json!({"from": "queued", "to": "running"}),
                )],
            },
            &clock,
            &redactor,
        )
        .expect("transition");
    assert_eq!(running.len(), 1);
    assert_eq!(running[0].state_version, 2);
    let task = db.get_task("project-a", "task-1").expect("task");
    assert_eq!(task.status, TaskStatus::Running);
    assert_eq!(task.version, 2);
    assert_eq!(event_count(&db), 2);

    // A failing redaction inside the transaction must roll back both the task
    // update and the event insert.
    let failed = db.transition_task(
        &Transition {
            project_id: "project-a",
            task_id: "task-1",
            expected_version: 2,
            new_status: TaskStatus::Completed,
            wait_reason: None,
            step: Some(2),
            events: vec![NewEvent::new(
                EventType::TaskStatusChanged,
                json!({"from": "running", "to": "completed"}),
            )],
        },
        &clock,
        &FailingRedactor,
    );
    assert!(failed.is_err());
    let task = db
        .get_task("project-a", "task-1")
        .expect("task after rollback");
    assert_eq!(task.status, TaskStatus::Running);
    assert_eq!(task.version, 2);
    assert_eq!(event_count(&db), 2);

    // Optimistic concurrency and project binding.
    let conflict = db.transition_task(
        &Transition {
            project_id: "project-a",
            task_id: "task-1",
            expected_version: 1,
            new_status: TaskStatus::Paused,
            wait_reason: None,
            step: None,
            events: vec![],
        },
        &clock,
        &redactor,
    );
    assert!(matches!(
        conflict,
        Err(StorageError::VersionConflict { .. })
    ));
    let mismatch = db.get_task("project-b", "task-1");
    assert!(matches!(
        mismatch,
        Err(StorageError::ProjectMismatch { .. })
    ));

    // Checkpoint failure also rolls back task progress and event.
    let failed_checkpoint = db.save_checkpoint(
        "project-a",
        "task-1",
        9,
        &json!({"x": 1}),
        &clock,
        &FailingRedactor,
    );
    assert!(failed_checkpoint.is_err());
    assert_eq!(db.get_task("project-a", "task-1").expect("task").version, 2);
    assert_eq!(event_count(&db), 2);

    let (checkpoint, event) = db
        .save_checkpoint(
            "project-a",
            "task-1",
            1,
            &json!({"progress": "step-1"}),
            &clock,
            &redactor,
        )
        .expect("checkpoint");
    assert_eq!(checkpoint.event_seq, event.seq);
    assert_eq!(checkpoint.state, json!({"progress": "step-1"}));
    assert_eq!(event.event_type, EventType::CheckpointSaved);
    assert_eq!(db.get_task("project-a", "task-1").expect("task").version, 3);
}

#[test]
fn replay_cursors_are_signed_scoped_and_gap_aware() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    db.create_task("project-a", "task-1", &clock, &redactor)
        .expect("create");
    for i in 1..=3 {
        db.transition_task(
            &Transition {
                project_id: "project-a",
                task_id: "task-1",
                expected_version: i,
                new_status: TaskStatus::Running,
                wait_reason: None,
                step: Some(i64::from(i)),
                events: vec![NewEvent::new(
                    EventType::TaskStatusChanged,
                    json!({"step": i}),
                )],
            },
            &clock,
            &redactor,
        )
        .expect("transition");
    }
    let all = events(&db);
    assert_eq!(all.len(), 4);
    let seqs: Vec<i64> = all.iter().map(|e| e.seq).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]));

    let secret = db.cursor_secret().expect("secret");
    let mid_cursor =
        synapbench_core::cursor::encode_cursor(&secret, "project-a", "task-1", seqs[1])
            .expect("encode cursor");
    let page = match db
        .replay("project-a", "task-1", Some(&mid_cursor))
        .expect("replay mid")
    {
        ReplayOutcome::Events(page) => page,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    let tail: Vec<i64> = page.events.iter().map(|e| e.seq).collect();
    assert_eq!(tail, seqs[2..].to_vec());
    let next = page.next_cursor.expect("next cursor");
    let empty = match db
        .replay("project-a", "task-1", Some(&next))
        .expect("replay end")
    {
        ReplayOutcome::Events(page) => page,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    assert!(empty.events.is_empty());

    // Tampered signature/payload is rejected.
    let mut parts: Vec<String> = mid_cursor.split('.').map(str::to_string).collect();
    let mut chars: Vec<char> = parts[1].chars().collect();
    chars[10] = if chars[10] == '0' { '1' } else { '0' };
    parts[1] = chars.into_iter().collect();
    let tampered = parts.join(".");
    assert!(matches!(
        db.replay("project-a", "task-1", Some(&tampered)),
        Err(StorageError::Cursor(
            synapbench_core::cursor::CursorError::Tampered
        ))
    ));

    // Cross-project, cross-task and future cursors are rejected.
    let cross_project =
        synapbench_core::cursor::encode_cursor(&secret, "project-b", "task-1", seqs[0])
            .expect("encode");
    assert!(matches!(
        db.replay("project-a", "task-1", Some(&cross_project)),
        Err(StorageError::Cursor(
            synapbench_core::cursor::CursorError::CrossProject
        ))
    ));
    let cross_task =
        synapbench_core::cursor::encode_cursor(&secret, "project-a", "task-2", seqs[0])
            .expect("encode");
    assert!(matches!(
        db.replay("project-a", "task-1", Some(&cross_task)),
        Err(StorageError::Cursor(
            synapbench_core::cursor::CursorError::CrossTask
        ))
    ));
    let future = synapbench_core::cursor::encode_cursor(&secret, "project-a", "task-1", 999)
        .expect("encode");
    assert!(matches!(
        db.replay("project-a", "task-1", Some(&future)),
        Err(StorageError::FutureCursor { .. })
    ));

    // Retention gap returns an explicit resync instead of silently skipping.
    let deleted = db
        .prune_events_before("project-a", "task-1", seqs[2])
        .expect("prune");
    assert_eq!(deleted, 2);
    let old_cursor =
        synapbench_core::cursor::encode_cursor(&secret, "project-a", "task-1", seqs[0])
            .expect("encode");
    assert!(matches!(
        db.replay("project-a", "task-1", Some(&old_cursor))
            .expect("replay old"),
        ReplayOutcome::ResyncRequired { .. }
    ));
    let before_floor =
        synapbench_core::cursor::encode_cursor(&secret, "project-a", "task-1", seqs[1])
            .expect("encode");
    let remaining = match db
        .replay("project-a", "task-1", Some(&before_floor))
        .expect("replay floor")
    {
        ReplayOutcome::Events(page) => page,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync at floor"),
    };
    assert_eq!(remaining.events.len(), 2);
}

#[test]
fn secrets_never_reach_database_wal_or_exports() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("redaction.sqlite");
    let clock = FixedClock::new(NOW);
    let mut random = DeterministicRandom::new(5);
    let mut db = Database::open_migrated(&path, &clock, &mut random).expect("open");
    let canary = "CANARY_SECRET_B_7F3A";
    let redactor = Redactor::new([canary]).expect("redactor");

    db.create_task("project-a", "task-1", &clock, &redactor)
        .expect("create");
    db.transition_task(
        &Transition {
            project_id: "project-a",
            task_id: "task-1",
            expected_version: 1,
            new_status: TaskStatus::Running,
            wait_reason: None,
            step: None,
            events: vec![NewEvent::new(
                EventType::TaskStatusChanged,
                json!({"note": format!("token={canary}")}),
            )],
        },
        &clock,
        &redactor,
    )
    .expect("transition");
    db.save_checkpoint(
        "project-a",
        "task-1",
        1,
        &json!({"nested": {"secret": canary}}),
        &clock,
        &redactor,
    )
    .expect("checkpoint");
    db.prepare_effect(
        &NewEffect {
            project_id: "project-a",
            task_id: "task-1",
            idem_key: "idem-1",
            effect_id: "effect-1",
            payload: &json!({"authorization": format!("Bearer {canary}")}),
        },
        &clock,
        &redactor,
    )
    .expect("prepare");

    let replay = db.replay("project-a", "task-1", None).expect("replay");
    let export = match replay {
        ReplayOutcome::Events(page) => serde_json::to_string(&page.events).expect("serialize"),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    assert!(!export.contains(canary));
    assert!(export.contains("[REDACTED]"));
    let journal = db.get_journal("idem-1").expect("journal");
    assert!(!journal.payload.to_string().contains(canary));

    for suffix in ["", "-wal", "-shm"] {
        let candidate = PathBuf::from(format!("{}{suffix}", path.display()));
        if let Ok(bytes) = fs::read(&candidate) {
            let text = String::from_utf8_lossy(&bytes);
            assert!(
                !text.contains(canary),
                "canary leaked into {}",
                candidate.display()
            );
        }
    }
}

#[test]
fn journal_recovery_reconciles_without_redispatch_and_stops_when_uncertain() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    let receiver_path = dir.path().join("receiver.sqlite");
    let mut receiver =
        SqliteEffectReceiver::open(&receiver_path, ReadBackMode::Authoritative).expect("receiver");

    db.create_task("project-a", "task-1", &clock, &redactor)
        .expect("create");
    let payload = json!({"action": "write", "target": "fixture"});
    db.prepare_effect(
        &NewEffect {
            project_id: "project-a",
            task_id: "task-1",
            idem_key: "idem-1",
            effect_id: "effect-1",
            payload: &payload,
        },
        &clock,
        &redactor,
    )
    .expect("prepare");
    db.mark_dispatched("idem-1", &clock, &redactor)
        .expect("dispatch local");
    let payload_json = serde_json::to_string(&payload).expect("serialize");
    receiver
        .dispatch("idem-1", "effect-1", &payload_json)
        .expect("remote effect");
    // Simulated crash: local confirmation was never committed.

    let outcomes = db
        .recover_task("project-a", "task-1", &mut receiver, &clock, &redactor)
        .expect("recover");
    assert_eq!(
        outcomes,
        vec![RecoveryOutcome::ConfirmedFromReadBack {
            idem_key: "idem-1".to_string()
        }]
    );
    assert_eq!(
        db.get_journal("idem-1").expect("journal").state,
        JournalState::Reconciled
    );
    assert_eq!(receiver.applied_count("idem-1").expect("count"), 1);
    assert_eq!(receiver.dispatch_calls(), 1);
    assert_eq!(receiver.read_back_calls(), 1);
    let all = events(&db);
    assert_eq!(
        all.last().expect("event").event_type,
        EventType::EffectReconciled
    );
    let task = db.get_task("project-a", "task-1").expect("task");
    assert_eq!(all.last().expect("event").state_version, task.version);

    // A second recovery pass never redispatches.
    let outcomes = db
        .recover_task("project-a", "task-1", &mut receiver, &clock, &redactor)
        .expect("recover again");
    assert_eq!(
        outcomes,
        vec![RecoveryOutcome::SkippedFinal {
            idem_key: "idem-1".to_string()
        }]
    );
    assert_eq!(receiver.dispatch_calls(), 1);
    assert_eq!(receiver.applied_count("idem-1").expect("count"), 1);
}

#[test]
fn withheld_read_back_marks_uncertain_with_zero_retries() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    let receiver_path = dir.path().join("receiver.sqlite");
    let mut receiver =
        SqliteEffectReceiver::open(&receiver_path, ReadBackMode::Authoritative).expect("receiver");

    db.create_task("project-a", "task-1", &clock, &redactor)
        .expect("create");
    let payload = json!({"action": "write"});
    db.prepare_effect(
        &NewEffect {
            project_id: "project-a",
            task_id: "task-1",
            idem_key: "idem-1",
            effect_id: "effect-1",
            payload: &payload,
        },
        &clock,
        &redactor,
    )
    .expect("prepare");
    db.mark_dispatched("idem-1", &clock, &redactor)
        .expect("dispatched");
    receiver
        .dispatch(
            "idem-1",
            "effect-1",
            &serde_json::to_string(&payload).expect("json"),
        )
        .expect("remote effect");

    receiver.set_readback_mode(ReadBackMode::Withheld);
    let outcomes = db
        .recover_task("project-a", "task-1", &mut receiver, &clock, &redactor)
        .expect("recover withheld");
    assert_eq!(
        outcomes,
        vec![RecoveryOutcome::MarkedUncertain {
            idem_key: "idem-1".to_string(),
            reason: "read_back_unavailable".to_string()
        }]
    );
    let journal = db.get_journal("idem-1").expect("journal");
    assert_eq!(journal.state, JournalState::Uncertain);
    let task = db.get_task("project-a", "task-1").expect("task");
    assert_eq!(task.status, TaskStatus::Reconciling);
    assert_eq!(task.wait_reason.as_deref(), Some("reconciliation_required"));
    assert_eq!(receiver.applied_count("idem-1").expect("count"), 1);
    assert_eq!(receiver.dispatch_calls(), 1);

    // Even if read-back becomes authoritative later, automatic recovery must
    // not retry an uncertain effect; it waits for owner reconciliation.
    receiver.set_readback_mode(ReadBackMode::Authoritative);
    let outcomes = db
        .recover_task("project-a", "task-1", &mut receiver, &clock, &redactor)
        .expect("recover uncertain");
    assert_eq!(
        outcomes,
        vec![RecoveryOutcome::SkippedUncertain {
            idem_key: "idem-1".to_string()
        }]
    );
    assert_eq!(receiver.dispatch_calls(), 1);
    assert_eq!(receiver.applied_count("idem-1").expect("count"), 1);
    assert_eq!(
        db.get_journal("idem-1").expect("journal").state,
        JournalState::Uncertain
    );
}

#[test]
fn not_applied_effect_retries_only_under_same_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    let receiver_path = dir.path().join("receiver.sqlite");
    let mut receiver =
        SqliteEffectReceiver::open(&receiver_path, ReadBackMode::Authoritative).expect("receiver");

    db.create_task("project-a", "task-1", &clock, &redactor)
        .expect("create");
    let payload = json!({"action": "noop"});
    db.prepare_effect(
        &NewEffect {
            project_id: "project-a",
            task_id: "task-1",
            idem_key: "idem-1",
            effect_id: "effect-1",
            payload: &payload,
        },
        &clock,
        &redactor,
    )
    .expect("prepare");
    db.mark_dispatched("idem-1", &clock, &redactor)
        .expect("dispatched");
    let outcomes = db
        .recover_task("project-a", "task-1", &mut receiver, &clock, &redactor)
        .expect("recover");
    assert_eq!(
        outcomes,
        vec![RecoveryOutcome::RetriedConfirmed {
            idem_key: "idem-1".to_string()
        }]
    );
    assert_eq!(receiver.dispatch_calls(), 1);
    assert_eq!(receiver.applied_count("idem-1").expect("count"), 1);
    assert_eq!(
        db.get_journal("idem-1").expect("journal").state,
        JournalState::Confirmed
    );
    let outcomes = db
        .recover_task("project-a", "task-1", &mut receiver, &clock, &redactor)
        .expect("recover again");
    assert_eq!(
        outcomes,
        vec![RecoveryOutcome::SkippedFinal {
            idem_key: "idem-1".to_string()
        }]
    );
    assert_eq!(receiver.dispatch_calls(), 1);
    assert_eq!(receiver.applied_count("idem-1").expect("count"), 1);
}
