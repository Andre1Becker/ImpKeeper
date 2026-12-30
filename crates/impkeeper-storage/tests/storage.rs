use std::fs;
mod support;
use std::path::PathBuf;

use impkeeper_core::DB_SCHEMA_VERSION;
use impkeeper_core::clock::FixedClock;
use impkeeper_core::event::{EventEnvelope, EventType, NewEvent};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::quota::{
    LimitScope, ProjectPolicy, QuotaLabel, QuotaWindow, RouteMode, RouteScopeKind,
};
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_storage::{
    APPROVALS_CONFLICT_LABEL, APPROVALS_INVALID_LABEL, APPROVALS_REDACTION_LABEL,
    APPROVALS_SCHEMA_REASON, ApprovalRecord, ApprovalRecordStatus, Database, DurableApprovalStore,
    EffectReceiver, FinishOutcome, JournalState, LeaseProof, MAX_QUOTA_LIST, MIGRATIONS,
    MissedPolicy, NewEffect, QuotaSnapshotDraft, ReadBackMode, RecoveryOutcome, ReplayOutcome,
    RouteScopeSettingDraft, SqliteEffectReceiver, SteerUpdate, StorageError, Transition,
    TriggerControl, TriggerDraft, TriggerKind, WaitRequest, migrations,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const NOW: i64 = 1_767_225_600;

fn open_db(dir: &tempfile::TempDir) -> (Database, FixedClock, std::path::PathBuf) {
    let path = dir.path().join("impkeeper.sqlite");
    let clock = FixedClock::new(NOW);
    let mut random = DeterministicRandom::new(42);
    let mut db = Database::open_migrated(&path, &clock, &mut random).expect("open migrated");
    support::activate_setup(&mut db);
    (db, clock, path)
}

fn event_count(db: &Database) -> usize {
    match db.replay("project-a", "task-1", None).expect("replay") {
        ReplayOutcome::Events(page) => page.events.len(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

/// ADR 0160: the activation watermark is monotonic. A backward wall-clock
/// step between two stop epochs must never lower the watermark, so an
/// approval created between the stepped-back clock and the previous
/// activation stays stale.
#[test]
fn emergency_stop_watermark_is_monotonic_under_a_backward_clock_step() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, _clock, _path) = open_db(&dir);

    // First stop epoch activates at 2000.
    db.activate_emergency_stop("owner", &FixedClock::new(2000))
        .unwrap();
    assert_eq!(db.emergency_authority_watermark().unwrap(), Some(2000));
    db.release_emergency_stop("owner", 1, &[], &FixedClock::new(2001))
        .unwrap();

    // The wall clock steps back to 1900; the second activation must keep
    // the watermark at >= 2000 (max of previous activation, history maximum
    // and the stepped-back now).
    db.activate_emergency_stop("owner", &FixedClock::new(1900))
        .unwrap();
    let watermark = db.emergency_authority_watermark().unwrap();
    assert!(
        watermark.is_some_and(|value| value >= 2000),
        "watermark must not go below the previous activation: {watermark:?}"
    );
    assert_eq!(watermark, Some(2000));
    // The gate variant (previous-schema skip-safe path) agrees.
    assert_eq!(db.emergency_authority_watermark_gate().unwrap(), watermark);

    // An approval created at 1950 (between the stepped-back clock and the
    // first activation) is still stale against the watermark: the inclusive
    // boundary rule is `created_at <= watermark`.
    let created_at = 1950_i64;
    assert!(
        created_at <= watermark.unwrap(),
        "an approval created at 1950 stays stale: 1950 <= {watermark:?}"
    );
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
    assert_eq!(applied.len(), impkeeper_storage::MIGRATIONS.len());
    assert_eq!(applied[0].name, "0001_foundation");
    assert_eq!(applied[1].name, "0002_security");
    assert_eq!(applied[2].name, "0003_provider_catalog");
    assert_eq!(applied[3].name, "0004_orchestrator");
    assert_eq!(applied[4].name, "0005_steering");
    assert_eq!(applied[5].name, "0006_delegation");
    assert_eq!(applied[6].name, "0007_nested_delegation");
    assert_eq!(applied[7].name, "0008_delegation_evidence");
    assert_eq!(applied[8].name, "0009_competing_writes");
    assert_eq!(applied[9].name, "0010_loop_detection");
    assert_eq!(applied[10].name, "0011_triggers_scheduler");
    assert_eq!(applied[11].name, "0012_emergency_stop");
    assert_eq!(
        db.schema_version().expect("version"),
        i64::from(impkeeper_core::DB_SCHEMA_VERSION)
    );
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
    let mid_cursor = impkeeper_core::cursor::encode_cursor(&secret, "project-a", "task-1", seqs[1])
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
            impkeeper_core::cursor::CursorError::Tampered
        ))
    ));

    // Cross-project, cross-task and future cursors are rejected.
    let cross_project =
        impkeeper_core::cursor::encode_cursor(&secret, "project-b", "task-1", seqs[0])
            .expect("encode");
    assert!(matches!(
        db.replay("project-a", "task-1", Some(&cross_project)),
        Err(StorageError::Cursor(
            impkeeper_core::cursor::CursorError::CrossProject
        ))
    ));
    let cross_task = impkeeper_core::cursor::encode_cursor(&secret, "project-a", "task-2", seqs[0])
        .expect("encode");
    assert!(matches!(
        db.replay("project-a", "task-1", Some(&cross_task)),
        Err(StorageError::Cursor(
            impkeeper_core::cursor::CursorError::CrossTask
        ))
    ));
    let future =
        impkeeper_core::cursor::encode_cursor(&secret, "project-a", "task-1", 999).expect("encode");
    assert!(matches!(
        db.replay("project-a", "task-1", Some(&future)),
        Err(StorageError::FutureCursor { .. })
    ));

    // Retention gap returns an explicit resync instead of silently skipping.
    let deleted = db
        .prune_events_before("project-a", "task-1", seqs[2])
        .expect("prune");
    assert_eq!(deleted, 2);
    let old_cursor = impkeeper_core::cursor::encode_cursor(&secret, "project-a", "task-1", seqs[0])
        .expect("encode");
    assert!(matches!(
        db.replay("project-a", "task-1", Some(&old_cursor))
            .expect("replay old"),
        ReplayOutcome::ResyncRequired { .. }
    ));
    let before_floor =
        impkeeper_core::cursor::encode_cursor(&secret, "project-a", "task-1", seqs[1])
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

#[test]
fn migration_0004_backfills_initial_attempts_for_legacy_tasks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("legacy.sqlite");
    let conn = rusqlite::Connection::open(&path).expect("raw sqlite");
    conn.execute_batch(
        "CREATE TABLE schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at INTEGER NOT NULL
        );",
    )
    .expect("schema table");
    conn.execute_batch(include_str!("../../../migrations/0001_foundation.sql"))
        .expect("v1");
    conn.execute_batch(include_str!("../../../migrations/0002_security.sql"))
        .expect("v2");
    conn.execute_batch(include_str!(
        "../../../migrations/0003_provider_catalog.sql"
    ))
    .expect("v3");
    conn.execute_batch(
        "INSERT INTO schema_migrations (version, name, applied_at)
         VALUES (1, '0001_foundation', 0), (2, '0002_security', 0),
                (3, '0003_provider_catalog', 0);",
    )
    .expect("versions");
    conn.execute(
        "INSERT INTO tasks
            (task_id, project_id, status, step, version, wait_reason, updated_at)
         VALUES ('legacy-task', 'project-a', 'queued', 0, 1, NULL, ?1)",
        [NOW],
    )
    .expect("legacy task");
    conn.execute(
        "INSERT INTO tasks
            (task_id, project_id, status, step, version, wait_reason, updated_at)
         VALUES ('legacy-done', 'project-a', 'completed', 0, 1, NULL, ?1)",
        [NOW],
    )
    .expect("legacy terminal task");
    drop(conn);

    let clock = FixedClock::new(NOW);
    let mut random = DeterministicRandom::new(42);
    let redactor = Redactor::empty();
    let mut db = Database::open_migrated(&path, &clock, &mut random).expect("upgrade");
    support::activate_setup(&mut db);
    let attempts = db
        .list_attempts("project-a", "legacy-task")
        .expect("attempts");
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].attempt_number, 1);
    assert_eq!(attempts[0].mode.as_str(), "initial");
    assert_eq!(attempts[0].settings, json!({}));
    assert!(attempts[0].ended_at.is_none());
    let done_attempts = db
        .list_attempts("project-a", "legacy-done")
        .expect("done attempts");
    assert_eq!(done_attempts.len(), 1);
    assert!(done_attempts[0].ended_at.is_some());
    assert_eq!(
        db.get_task("project-a", "legacy-task")
            .expect("legacy task")
            .steering_version,
        0
    );
    let claimed = db
        .claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
        .expect("claim")
        .expect("legacy claim");
    assert_eq!(claimed.task.task_id, "legacy-task");
    assert_eq!(claimed.task.attempt, 1);
}

fn lease_proof<'a>(owner: &'a str, epoch: u32) -> LeaseProof<'a> {
    LeaseProof {
        owner,
        lease_epoch: epoch,
    }
}

#[test]
fn lease_fencing_and_finish_labels_fail_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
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
                json!({"from": "queued", "to": "running"}),
            )],
        },
        &clock,
        &redactor,
    )
    .expect("manual running");

    assert!(matches!(
        db.heartbeat_lease(
            "project-a",
            "task-1",
            lease_proof("worker-1", 1),
            30,
            &clock
        ),
        Err(StorageError::LeaseNotFound { .. })
    ));
    let reclaimed = db
        .reclaim_stale_lease("project-a", "task-1", &clock, &redactor)
        .expect("missing lease reclaim");
    assert_eq!(reclaimed.status, TaskStatus::Queued);

    let claimed = db
        .claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claimed.lease.lease_epoch, 1);
    assert!(matches!(
        db.reclaim_stale_lease("project-a", "task-1", &clock, &redactor),
        Err(StorageError::LeaseActive { .. })
    ));
    assert!(matches!(
        db.heartbeat_lease(
            "project-a",
            "task-1",
            lease_proof("worker-x", 1),
            30,
            &clock
        ),
        Err(StorageError::StaleLease { .. })
    ));
    assert!(matches!(
        db.heartbeat_lease(
            "project-a",
            "task-1",
            lease_proof("worker-1", 2),
            30,
            &clock
        ),
        Err(StorageError::StaleLease { .. })
    ));
    assert!(matches!(
        db.finish_task(
            "project-a",
            "task-1",
            claimed.task.version,
            lease_proof("worker-x", 1),
            FinishOutcome::Failed {
                reason: "Bad Reason"
            },
            &clock,
            &redactor
        ),
        Err(StorageError::InvalidInput(label)) if label == "failure_reason"
    ));
    assert!(matches!(
        db.finish_task(
            "project-a",
            "task-1",
            claimed.task.version,
            lease_proof("worker-x", 1),
            FinishOutcome::Completed,
            &clock,
            &redactor
        ),
        Err(StorageError::StaleLease { .. })
    ));
    assert!(matches!(
        db.finish_task(
            "project-a",
            "task-1",
            claimed.task.version,
            lease_proof("worker-1", 2),
            FinishOutcome::Completed,
            &clock,
            &redactor
        ),
        Err(StorageError::StaleLease { .. })
    ));
    clock.advance(30);
    assert!(matches!(
        db.heartbeat_lease(
            "project-a",
            "task-1",
            lease_proof("worker-1", 1),
            30,
            &clock
        ),
        Err(StorageError::LeaseExpired { .. })
    ));
    assert!(matches!(
        db.finish_task(
            "project-a",
            "task-1",
            claimed.task.version,
            lease_proof("worker-1", 1),
            FinishOutcome::Completed,
            &clock,
            &redactor
        ),
        Err(StorageError::LeaseExpired { .. })
    ));

    db.create_task("project-a", "task-2", &clock, &redactor)
        .expect("create task-2");
    let claimed = db
        .claim_next_task("project-a", "worker-2", 30, &clock, &redactor)
        .expect("claim task-2")
        .expect("claimed task-2");
    let failed = db
        .finish_task(
            "project-a",
            "task-2",
            claimed.task.version,
            lease_proof("worker-2", 1),
            FinishOutcome::Failed {
                reason: "fixture_failure",
            },
            &clock,
            &redactor,
        )
        .expect("failed finish");
    assert_eq!(failed.status, TaskStatus::Failed);
    let attempts = db.list_attempts("project-a", "task-2").expect("attempts");
    assert_eq!(attempts.len(), 1);
    assert!(attempts[0].ended_at.is_some());
    let failed_events = match db
        .replay("project-a", "task-2", None)
        .expect("replay task-2")
    {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    let last = failed_events.last().expect("failed event");
    assert_eq!(last.payload["reason"], "fixture_failure");
    assert_eq!(last.state_version, failed.version);
    assert!(matches!(
        db.finish_task(
            "project-a",
            "task-2",
            failed.version,
            lease_proof("worker-2", 1),
            FinishOutcome::Completed,
            &clock,
            &redactor
        ),
        Err(StorageError::InvalidTaskTransition { .. })
    ));
}

#[test]
fn claim_skips_controls_and_resume_requires_checkpoint() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    for task in ["p", "s", "c", "w", "b"] {
        db.create_task("project-a", task, &clock, &redactor)
            .expect("create");
    }
    db.pause_task("project-a", "p", 1, &clock, &redactor)
        .expect("pause");
    db.stop_task("project-a", "s", 1, &clock, &redactor)
        .expect("stop");
    db.cancel_task("project-a", "c", 1, &clock, &redactor)
        .expect("cancel");
    db.mark_waiting(
        &WaitRequest {
            project_id: "project-a",
            task_id: "w",
            expected_version: 1,
            reason: WaitReason::Input,
            resume_policy: ResumePolicy::Manual,
            next_eligible_at: None,
        },
        &clock,
        &redactor,
    )
    .expect("wait");
    db.block_task("project-a", "b", 1, "grant_revoked", &clock, &redactor)
        .expect("block");
    assert!(
        db.claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
            .expect("claim")
            .is_none()
    );

    // Resume requires retained state; once present it clears blocked/waiting.
    assert!(matches!(
        db.resume_task("project-a", "b", 2, &clock, &redactor),
        Err(StorageError::MissingCheckpoint { .. })
    ));
    db.save_checkpoint(
        "project-a",
        "b",
        1,
        &json!({"goal": "resume blocked"}),
        &clock,
        &redactor,
    )
    .expect("checkpoint blocked");
    let resumed = db
        .resume_task("project-a", "b", 3, &clock, &redactor)
        .expect("resume blocked");
    assert_eq!(resumed.status, TaskStatus::Queued);
    db.save_checkpoint(
        "project-a",
        "w",
        1,
        &json!({"goal": "resume waiting"}),
        &clock,
        &redactor,
    )
    .expect("checkpoint waiting");
    let resumed = db
        .resume_task("project-a", "w", 3, &clock, &redactor)
        .expect("resume waiting");
    assert_eq!(resumed.status, TaskStatus::Queued);
    assert_eq!(resumed.wait_reason, None);

    // Claiming a lease is released when a task is blocked.
    let claim = db
        .claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
        .expect("claim")
        .expect("first queued");
    assert_eq!(claim.task.task_id, "w");
    let version = claim.task.version;
    db.block_task(
        "project-a",
        "w",
        version,
        "approval_expired",
        &clock,
        &redactor,
    )
    .expect("block leased");
    assert!(
        db.get_lease("project-a", "w")
            .expect("lease lookup")
            .is_none()
    );
}

#[test]
fn a_claimed_block_leaves_a_released_task_alone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    db.create_task("project-a", "c", &clock, &redactor)
        .expect("create");
    let claim = db
        .claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
        .expect("claim")
        .expect("queued");
    let epoch = claim.lease.lease_epoch;
    let paused = db
        .pause_task("project-a", "c", claim.task.version, &clock, &redactor)
        .expect("pause");
    let blocked = db
        .block_claimed_task(
            "project-a",
            "c",
            epoch,
            "emergency_stop_active",
            &clock,
            &redactor,
        )
        .expect("block");
    assert_eq!(blocked, None);
    let task = db.get_task("project-a", "c").expect("task");
    assert_eq!(
        (task.status, task.version),
        (TaskStatus::Paused, paused.version)
    );
}

#[test]
fn checkpoint_controls_are_atomic_and_retry_later_enforces_preconditions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();

    db.create_task("project-a", "pc", &clock, &redactor)
        .expect("create pc");
    let (checkpoint, paused) = db
        .pause_task_with_checkpoint(
            "project-a",
            "pc",
            1,
            4,
            &json!({"goal": "paused atomically"}),
            &clock,
            &redactor,
        )
        .expect("pause with checkpoint");
    assert_eq!(checkpoint.version, 1);
    assert_eq!(checkpoint.step, 4);
    assert_eq!(paused.status, TaskStatus::Paused);
    assert_eq!(paused.step, 4);
    assert_eq!(paused.version, 3);
    let persisted = db.get_task("project-a", "pc").expect("persisted pc");
    assert_eq!(persisted.step, 4);
    assert_eq!(persisted.version, 3);
    assert!(matches!(
        db.pause_task_with_checkpoint(
            "project-a",
            "pc",
            1,
            5,
            &json!({"goal": "stale"}),
            &clock,
            &redactor
        ),
        Err(StorageError::VersionConflict { .. })
    ));
    assert_eq!(
        db.list_checkpoint_history("project-a", "pc")
            .expect("history")
            .len(),
        1
    );

    db.create_task("project-a", "sc", &clock, &redactor)
        .expect("create sc");
    let (checkpoint, stopped) = db
        .stop_task_with_checkpoint(
            "project-a",
            "sc",
            1,
            2,
            &json!({"goal": "stopped atomically"}),
            &clock,
            &redactor,
        )
        .expect("stop with checkpoint");
    assert_eq!(checkpoint.version, 1);
    assert_eq!(checkpoint.step, 2);
    assert_eq!(stopped.status, TaskStatus::Stopped);
    assert_eq!(stopped.step, 2);
    assert_eq!(stopped.version, 3);
    assert_eq!(
        db.get_task("project-a", "sc").expect("persisted sc").step,
        2
    );

    // A redactor failure mid-transaction rolls back checkpoint, event and
    // status together.
    db.create_task("project-a", "rb", &clock, &redactor)
        .expect("create rb");
    let events_before = match db.replay("project-a", "rb", None).expect("replay rb") {
        ReplayOutcome::Events(page) => page.events.len(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    assert!(matches!(
        db.pause_task_with_checkpoint(
            "project-a",
            "rb",
            1,
            1,
            &json!({"goal": "rolled back"}),
            &clock,
            &FailingRedactor
        ),
        Err(StorageError::Redaction(_))
    ));
    let rolled_back = db.get_task("project-a", "rb").expect("persisted rb");
    assert_eq!(rolled_back.status, TaskStatus::Queued);
    assert_eq!(rolled_back.step, 0);
    assert_eq!(rolled_back.version, 1);
    assert!(
        db.list_checkpoint_history("project-a", "rb")
            .expect("history rb")
            .is_empty()
    );
    let events_after = match db.replay("project-a", "rb", None).expect("replay rb") {
        ReplayOutcome::Events(page) => page.events.len(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    assert_eq!(events_after, events_before);
    db.cancel_task("project-a", "rb", rolled_back.version, &clock, &redactor)
        .expect("cancel queued rb");

    // retry_later enforces version/status and releases any lease.
    db.create_task("project-a", "rl", &clock, &redactor)
        .expect("create rl");
    let claimed = db
        .claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
        .expect("claim rl")
        .expect("claimed rl");
    assert_eq!(claimed.task.task_id, "rl");
    assert!(matches!(
        db.retry_later("project-a", "rl", 1, Some(NOW + 50), &clock, &redactor),
        Err(StorageError::VersionConflict { .. })
    ));
    let retrying = db
        .retry_later(
            "project-a",
            "rl",
            claimed.task.version,
            Some(NOW + 50),
            &clock,
            &redactor,
        )
        .expect("retry later");
    assert_eq!(retrying.status, TaskStatus::Retrying);
    assert_eq!(retrying.next_eligible_at, Some(NOW + 50));
    assert!(
        db.get_lease("project-a", "rl")
            .expect("lease lookup")
            .is_none()
    );
    db.create_task("project-a", "rl2", &clock, &redactor)
        .expect("create rl2");
    let paused2 = db
        .pause_task("project-a", "rl2", 1, &clock, &redactor)
        .expect("pause rl2");
    assert!(matches!(
        db.retry_later(
            "project-a",
            "rl2",
            paused2.version,
            Some(NOW),
            &clock,
            &redactor
        ),
        Err(StorageError::InvalidTaskTransition { .. })
    ));
}

#[test]
fn claim_skips_tasks_with_uncertain_journal_entries() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    db.create_task("project-a", "task-1", &clock, &redactor)
        .expect("create");
    let payload = json!({"action": "uncertain"});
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
    db.mark_effect_uncertain("idem-1", "read_back_unavailable", &clock, &redactor)
        .expect("uncertain");
    let reconciling = db.get_task("project-a", "task-1").expect("task");
    assert_eq!(reconciling.status, TaskStatus::Reconciling);
    // Even if a stored status were forced back to claimable, the uncertain
    // journal entry keeps the task out of the queue.
    db.transition_task(
        &Transition {
            project_id: "project-a",
            task_id: "task-1",
            expected_version: reconciling.version,
            new_status: TaskStatus::Queued,
            wait_reason: None,
            step: None,
            events: vec![NewEvent::new(
                EventType::TaskStatusChanged,
                json!({"from": "reconciling", "to": "queued"}),
            )],
        },
        &clock,
        &redactor,
    )
    .expect("force queued");
    assert!(
        db.has_uncertain_journal("project-a", "task-1")
            .expect("uncertain lookup")
    );
    assert!(
        db.claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
            .expect("claim")
            .is_none()
    );
}

#[test]
fn steering_is_versioned_validated_and_preserves_unaffected_evidence() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::new(["CANARY_STEER_SECRET"]).expect("redactor");
    db.create_task("project-a", "s", &clock, &redactor)
        .expect("create");
    for step in [1, 3, 5] {
        let state = json!({"goal": "steering", "step": step});
        db.save_checkpoint("project-a", "s", step, &state, &clock, &redactor)
            .expect("checkpoint");
    }
    let before = db.get_task("project-a", "s").expect("task");
    let update = SteerUpdate {
        from_step: 3,
        invalidated_steps: vec![3],
        invalidated_approvals: vec!["approval-000001".to_string()],
        note: Some("refocus CANARY_STEER_SECRET".to_string()),
    };
    let (record, after) = db
        .steer_task("project-a", "s", before.version, &update, &clock, &redactor)
        .expect("steer");
    assert_eq!(record.version, 1);
    assert_eq!(record.from_step, 3);
    assert_eq!(record.invalidated_steps, vec![3]);
    assert_eq!(record.invalidated_approvals, vec!["approval-000001"]);
    assert_eq!(record.note.as_deref(), Some("refocus [REDACTED]"));
    assert_eq!(after.steering_version, 1);
    assert_eq!(after.version, before.version + 1);
    assert_eq!(
        db.list_checkpoint_history("project-a", "s")
            .expect("history")
            .iter()
            .map(|item| item.step)
            .collect::<Vec<_>>(),
        vec![1, 3, 5]
    );
    assert_eq!(
        db.invalidated_approvals("project-a", "s").expect("lookup"),
        vec!["approval-000001"]
    );
    assert_eq!(
        db.latest_steering("project-a", "s")
            .expect("latest")
            .expect("record")
            .version,
        1
    );
    let events = match db.replay("project-a", "s", None).expect("replay") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    let steered = events
        .iter()
        .find(|event| event.event_type == EventType::TaskSteered)
        .expect("steered event");
    assert_eq!(steered.state_version, after.version);
    assert_eq!(steered.payload["note"], "refocus [REDACTED]");
    assert!(!steered.payload.to_string().contains("CANARY_STEER_SECRET"));

    assert!(matches!(
        db.steer_task("project-a", "s", before.version, &update, &clock, &redactor),
        Err(StorageError::VersionConflict { .. })
    ));
    for (bad, label) in [
        (
            SteerUpdate {
                from_step: 4,
                invalidated_steps: vec![3],
                invalidated_approvals: vec![],
                note: Some("x".to_string()),
            },
            "step_before_from_step",
        ),
        (
            SteerUpdate {
                from_step: 3,
                invalidated_steps: vec![3, 3],
                invalidated_approvals: vec![],
                note: Some("x".to_string()),
            },
            "duplicate_step",
        ),
        (
            SteerUpdate {
                from_step: 0,
                invalidated_steps: vec![],
                invalidated_approvals: vec![],
                note: None,
            },
            "empty_steer",
        ),
        (
            SteerUpdate {
                from_step: 0,
                invalidated_steps: vec![],
                invalidated_approvals: vec!["bad id!".to_string()],
                note: Some("x".to_string()),
            },
            "invalid_approval_id",
        ),
        (
            SteerUpdate {
                from_step: 0,
                invalidated_steps: vec![],
                invalidated_approvals: vec![],
                note: Some("line\nbreak".to_string()),
            },
            "note",
        ),
        (
            SteerUpdate {
                from_step: -1,
                invalidated_steps: vec![0],
                invalidated_approvals: vec![],
                note: None,
            },
            "from_step",
        ),
        (
            SteerUpdate {
                from_step: 0,
                invalidated_steps: (0..17).collect(),
                invalidated_approvals: vec![],
                note: None,
            },
            "invalidated_steps",
        ),
        (
            SteerUpdate {
                from_step: 0,
                invalidated_steps: vec![],
                invalidated_approvals: vec![],
                note: Some("x".repeat(257)),
            },
            "note",
        ),
        (
            SteerUpdate {
                from_step: 0,
                invalidated_steps: vec![],
                invalidated_approvals: vec![],
                note: Some(String::new()),
            },
            "note",
        ),
        (
            SteerUpdate {
                from_step: 0,
                invalidated_steps: vec![],
                invalidated_approvals: vec!["a".repeat(65)],
                note: None,
            },
            "invalid_approval_id",
        ),
    ] {
        assert!(matches!(
            db.steer_task("project-a", "s", after.version, &bad, &clock, &redactor),
            Err(StorageError::InvalidSteer(actual)) if actual == label
        ));
    }
    let after_invalid = db.get_task("project-a", "s").expect("task");
    assert_eq!(after_invalid.version, after.version);
    assert_eq!(after_invalid.steering_version, 1);
    assert_eq!(
        db.list_steering("project-a", "s").expect("history").len(),
        1
    );
    let (second, second_task) = db
        .steer_task(
            "project-a",
            "s",
            after_invalid.version,
            &SteerUpdate {
                from_step: 5,
                invalidated_steps: vec![5],
                invalidated_approvals: vec![
                    "approval-000001".to_string(),
                    "approval-000002".to_string(),
                ],
                note: None,
            },
            &clock,
            &redactor,
        )
        .expect("second steer");
    assert_eq!(second.version, 2);
    assert_eq!(second_task.steering_version, 2);
    assert_eq!(
        db.list_steering("project-a", "s")
            .expect("history")
            .iter()
            .map(|item| item.version)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(
        db.invalidated_approvals("project-a", "s").expect("lookup"),
        vec!["approval-000001", "approval-000002"]
    );
    assert_eq!(
        db.latest_steering("project-a", "s")
            .expect("latest")
            .expect("record")
            .version,
        2
    );

    db.create_task("project-a", "done", &clock, &redactor)
        .expect("create done");
    db.cancel_task("project-a", "done", 1, &clock, &redactor)
        .expect("cancel done");
    assert!(matches!(
        db.steer_task(
            "project-a",
            "done",
            2,
            &SteerUpdate {
                from_step: 0,
                invalidated_steps: vec![0],
                invalidated_approvals: vec![],
                note: None,
            },
            &clock,
            &redactor
        ),
        Err(StorageError::InvalidTaskTransition { .. })
    ));
}

#[test]
fn steering_accepts_running_task_with_active_lease() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    db.create_task("project-a", "run", &clock, &redactor)
        .expect("create");
    let claimed = db
        .claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claimed.task.status, TaskStatus::Running);
    let (record, after) = db
        .steer_task(
            "project-a",
            "run",
            claimed.task.version,
            &SteerUpdate {
                from_step: 1,
                invalidated_steps: vec![1, 2],
                invalidated_approvals: vec![],
                note: Some("running steer".to_string()),
            },
            &clock,
            &redactor,
        )
        .expect("steer running");
    assert_eq!(record.version, 1);
    assert_eq!(after.status, TaskStatus::Running);
    assert_eq!(after.steering_version, 1);
    assert!(db.get_lease("project-a", "run").expect("lease").is_some());
}

#[test]
fn requeue_waiting_requires_checkpoint_status_and_current_version() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    db.create_task("project-a", "no-cp", &clock, &redactor)
        .expect("create");
    let waited = db
        .mark_waiting(
            &WaitRequest {
                project_id: "project-a",
                task_id: "no-cp",
                expected_version: 1,
                reason: WaitReason::Input,
                resume_policy: ResumePolicy::Auto,
                next_eligible_at: Some(NOW),
            },
            &clock,
            &redactor,
        )
        .expect("wait");
    assert!(matches!(
        db.requeue_waiting("project-a", "no-cp", waited.version, &clock, &redactor),
        Err(StorageError::MissingCheckpoint { .. })
    ));

    db.create_task("project-a", "w", &clock, &redactor)
        .expect("create w");
    db.save_checkpoint(
        "project-a",
        "w",
        1,
        &json!({"goal": "waiting"}),
        &clock,
        &redactor,
    )
    .expect("checkpoint");
    let before_wait = db.get_task("project-a", "w").expect("task");
    let waiting = db
        .mark_waiting(
            &WaitRequest {
                project_id: "project-a",
                task_id: "w",
                expected_version: before_wait.version,
                reason: WaitReason::Approval,
                resume_policy: ResumePolicy::Auto,
                next_eligible_at: Some(NOW + 10),
            },
            &clock,
            &redactor,
        )
        .expect("wait w");
    assert!(matches!(
        db.requeue_waiting("project-a", "w", before_wait.version, &clock, &redactor),
        Err(StorageError::VersionConflict { .. })
    ));
    let queued = db
        .requeue_waiting("project-a", "w", waiting.version, &clock, &redactor)
        .expect("requeue");
    assert_eq!(queued.status, TaskStatus::Queued);
    assert_eq!(queued.wait_reason, None);
    assert_eq!(queued.next_eligible_at, None);
    assert_eq!(queued.resume_policy, ResumePolicy::Auto);
    assert!(matches!(
        db.requeue_waiting("project-a", "w", queued.version, &clock, &redactor),
        Err(StorageError::InvalidTaskTransition { .. })
    ));
    let events = match db.replay("project-a", "w", None).expect("replay") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    let resumed = events.last().expect("event");
    assert_eq!(resumed.payload["reason"], "waiting_resumed");
    assert_eq!(resumed.state_version, queued.version);
}

#[test]
fn create_task_with_goal_binds_initial_checkpoint_atomically() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, path) = open_db(&dir);
    let redactor = Redactor::empty();
    let goal = "Read the report and cite the failing line.";
    let task = db
        .create_task_with_goal("project-a", "task-goal", goal, &clock, &redactor)
        .expect("create with goal");
    assert_eq!(task.status, TaskStatus::Queued);
    assert_eq!(task.step, 0);
    assert_eq!(task.version, 2);
    let history = db
        .list_checkpoint_history("project-a", "task-goal")
        .expect("history");
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].version, 1);
    assert_eq!(history[0].step, 0);
    assert_eq!(history[0].state["goal"], goal);
    assert_eq!(history[0].state["next_step"], "execute the bound goal");
    assert_eq!(history[0].state["schema_version"], 1);
    let events = match db.replay("project-a", "task-goal", None).expect("replay") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].event_type, EventType::TaskCreated);
    assert_eq!(events[0].state_version, 1);
    assert_eq!(events[1].event_type, EventType::CheckpointSaved);
    assert_eq!(events[1].state_version, 2);
    assert_eq!(
        events[1].payload,
        json!({"step": 0, "checkpoint_version": 1})
    );

    // A duplicate id is refused atomically without a second checkpoint row.
    assert!(matches!(
        db.create_task_with_goal("project-a", "task-goal", goal, &clock, &redactor),
        Err(StorageError::TaskAlreadyExists { .. })
    ));
    assert_eq!(
        db.list_checkpoint_history("project-a", "task-goal")
            .expect("history")
            .len(),
        1
    );
    assert_eq!(
        db.get_task("project-a", "task-goal").expect("task").version,
        2
    );

    // Goal validation and redaction fail closed with no task or checkpoint.
    let max_chars = impkeeper_storage::db::MAX_TASK_GOAL_CHARS;
    let overlong = "x".repeat(max_chars + 1);
    for bad in [String::new(), overlong, "line\nbreak".to_string()] {
        assert!(matches!(
            db.create_task_with_goal("project-a", "task-bad", &bad, &clock, &redactor),
            Err(StorageError::InvalidInput(label)) if label == "goal"
        ));
        assert!(matches!(
            db.get_task("project-a", "task-bad"),
            Err(StorageError::TaskNotFound { .. })
        ));
    }
    let secret_redactor =
        Redactor::new(vec!["CANARY_STORAGE_GOAL_9F2A".to_string()]).expect("redactor");
    assert!(matches!(
        db.create_task_with_goal(
            "project-a",
            "task-secret",
            "read CANARY_STORAGE_GOAL_9F2A",
            &clock,
            &secret_redactor
        ),
        Err(StorageError::InvalidInput(label)) if label == "goal_redaction"
    ));
    assert!(matches!(
        db.get_task("project-a", "task-secret"),
        Err(StorageError::TaskNotFound { .. })
    ));
    let conn = rusqlite::Connection::open(&path).expect("open for count");
    let secret_checkpoints: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM checkpoint_history WHERE task_id = 'task-secret'",
            [],
            |row| row.get(0),
        )
        .expect("checkpoint count");
    assert_eq!(secret_checkpoints, 0);
    let max_goal = "m".repeat(max_chars);
    let max_task = db
        .create_task_with_goal("project-a", "task-max", &max_goal, &clock, &redactor)
        .expect("max goal");
    assert_eq!(max_task.version, 2);
}

#[test]
fn create_task_with_goal_rolls_back_when_redaction_fails_mid_transaction() {
    struct FailSecondCall {
        calls: std::cell::Cell<usize>,
    }
    impl PayloadRedactor for FailSecondCall {
        fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
            let call = self.calls.get() + 1;
            self.calls.set(call);
            if call >= 2 {
                return Err(RedactionError::Failed);
            }
            Ok(value.clone())
        }
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, path) = open_db(&dir);
    let redactor = FailSecondCall {
        calls: std::cell::Cell::new(0),
    };
    let goal = "Read the report and cite the failing line.";
    assert!(matches!(
        db.create_task_with_goal("project-a", "task-mid", goal, &clock, &redactor),
        Err(StorageError::Redaction(_))
    ));
    assert_eq!(
        redactor.calls.get(),
        2,
        "second redaction runs inside the transaction"
    );
    assert!(matches!(
        db.get_task("project-a", "task-mid"),
        Err(StorageError::TaskNotFound { .. })
    ));
    let conn = rusqlite::Connection::open(&path).expect("open for count");
    for table in ["tasks", "checkpoint_history", "events"] {
        let count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("row count");
        assert_eq!(
            count, 0,
            "{table} must be empty after the rolled-back transaction"
        );
    }
}

#[test]
fn emergency_stop_report_scoped_filters_projects_and_truncates() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _path) = open_db(&dir);
    let redactor = Redactor::empty();
    for (project, task, idem, effect) in [
        ("project-a", "task-000", "idem-a", "effect-a"),
        ("project-b", "task-b", "idem-b", "effect-b"),
    ] {
        db.create_task(project, task, &clock, &redactor).unwrap();
        db.prepare_effect(
            &NewEffect {
                project_id: project,
                task_id: task,
                idem_key: idem,
                effect_id: effect,
                payload: &json!({"tool": "report"}),
            },
            &clock,
            &redactor,
        )
        .unwrap();
        db.mark_dispatched(idem, &clock, &redactor).unwrap();
        db.mark_effect_uncertain(idem, "timeout", &clock, &redactor)
            .unwrap();
    }
    for index in 1..=256 {
        db.create_task("project-a", &format!("task-{index:03}"), &clock, &redactor)
            .unwrap();
    }
    for index in 0..=256 {
        let trigger = format!("trigger-{index:03}");
        let created = db
            .create_trigger(
                "project-a",
                &TriggerDraft {
                    trigger_id: &trigger,
                    kind: TriggerKind::Interval,
                    timezone: "UTC",
                    local_date: None,
                    local_time: None,
                    interval_seconds: Some(3600),
                    window_start: None,
                    window_end: None,
                    missed_policy: MissedPolicy::Skip,
                    template: "run the report",
                    budget_tokens: None,
                    tokens_per_firing: None,
                    deadline_seconds: None,
                },
                &clock,
                &redactor,
            )
            .unwrap();
        db.activate_trigger(
            TriggerControl {
                project_id: "project-a",
                trigger_id: &trigger,
                expected_version: created.version,
                actor: "owner",
            },
            &clock,
        )
        .unwrap();
    }
    let created = db
        .create_trigger(
            "project-b",
            &TriggerDraft {
                trigger_id: "trigger-b",
                kind: TriggerKind::Interval,
                timezone: "UTC",
                local_date: None,
                local_time: None,
                interval_seconds: Some(3600),
                window_start: None,
                window_end: None,
                missed_policy: MissedPolicy::Skip,
                template: "run the report",
                budget_tokens: None,
                tokens_per_firing: None,
                deadline_seconds: None,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    db.activate_trigger(
        TriggerControl {
            project_id: "project-b",
            trigger_id: "trigger-b",
            expected_version: created.version,
            actor: "owner",
        },
        &clock,
    )
    .unwrap();
    db.activate_emergency_stop("owner", &clock).unwrap();

    let (report_a, truncated_a) = db
        .emergency_stop_report_scoped(&["project-a".to_string()])
        .unwrap();
    assert!(truncated_a);
    assert_eq!(report_a.interrupted.len(), 256);
    assert!(
        report_a
            .interrupted
            .iter()
            .all(|task| task.project_id == "project-a")
    );
    assert!(
        report_a
            .interrupted
            .iter()
            .any(|task| { task.task_id == "task-000" && task.uncertain_effect && !task.released })
    );
    assert!(
        report_a
            .interrupted
            .iter()
            .all(|task| task.task_id != "task-b")
    );
    assert_eq!(report_a.uncertain_effects.len(), 1);
    assert_eq!(report_a.uncertain_effects[0].idem_key, "idem-a");
    assert_eq!(report_a.halted_triggers.len(), 256);
    assert!(
        report_a
            .halted_triggers
            .iter()
            .all(|trigger| trigger.project_id == "project-a" && trigger.trigger_id != "trigger-b")
    );
    assert!(
        report_a
            .interrupted
            .windows(2)
            .all(|pair| pair[0].task_id < pair[1].task_id)
    );
    assert!(
        report_a
            .halted_triggers
            .windows(2)
            .all(|pair| pair[0].trigger_id < pair[1].trigger_id)
    );
    assert!(report_a.state.active);

    let (report_b, truncated_b) = db
        .emergency_stop_report_scoped(&["project-b".to_string()])
        .unwrap();
    assert!(!truncated_b);
    assert_eq!(report_b.interrupted.len(), 1);
    assert_eq!(report_b.interrupted[0].task_id, "task-b");
    assert!(
        !report_b
            .interrupted
            .iter()
            .any(|task| task.project_id == "project-a")
    );
    assert_eq!(report_b.uncertain_effects.len(), 1);
    assert_eq!(report_b.uncertain_effects[0].idem_key, "idem-b");
    assert_eq!(
        report_b.halted_triggers,
        vec![impkeeper_storage::EmergencyTriggerRef {
            project_id: "project-b".into(),
            trigger_id: "trigger-b".into(),
        }]
    );

    let (report_both, truncated_both) = db
        .emergency_stop_report_scoped(&["project-a".into(), "project-b".into()])
        .unwrap();
    assert!(truncated_both);
    assert_eq!(report_both.interrupted.len(), 256);
    assert!(
        report_both
            .interrupted
            .iter()
            .all(|task| task.project_id == "project-a")
    );
    assert_eq!(report_both.halted_triggers.len(), 256);
    assert!(
        report_both
            .halted_triggers
            .iter()
            .all(|trigger| trigger.project_id == "project-a")
    );
    assert_eq!(report_both.uncertain_effects.len(), 2);

    let (report_none, truncated_none) = db.emergency_stop_report_scoped(&[]).unwrap();
    assert!(!truncated_none);
    assert!(report_none.interrupted.is_empty());
    assert!(report_none.uncertain_effects.is_empty());
    assert!(report_none.halted_triggers.is_empty());
    assert!(report_none.state.active);
}

#[test]
fn list_route_scope_settings_bounded_filters_project_orders_and_truncates() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _path) = open_db(&dir);
    let draft = |project: &str,
                 scope: RouteScopeKind,
                 scope_ref: &str,
                 route_mode: RouteMode,
                 policy: ProjectPolicy| RouteScopeSettingDraft {
        project_id: project.to_string(),
        scope,
        scope_ref: scope_ref.to_string(),
        route_mode,
        policy,
        local_only: false,
        allowed_providers: None,
        pinned_provider: None,
        pinned_model: None,
        paid_fallback_authorized: None,
        pin_change_approved: true,
    };
    db.set_route_scope_setting(
        &draft(
            "project-a",
            RouteScopeKind::Project,
            "project-a",
            RouteMode::Balanced,
            ProjectPolicy::Standard,
        ),
        &clock,
    )
    .unwrap();
    for index in 0..256 {
        let scope_ref = format!("task-{index:03}");
        db.set_route_scope_setting(
            &draft(
                "project-a",
                RouteScopeKind::Task,
                &scope_ref,
                RouteMode::Automatic,
                ProjectPolicy::Standard,
            ),
            &clock,
        )
        .unwrap();
    }
    db.set_route_scope_setting(
        &draft(
            "project-b",
            RouteScopeKind::Project,
            "project-b",
            RouteMode::Economy,
            ProjectPolicy::Restricted,
        ),
        &clock,
    )
    .unwrap();

    let (settings_a, truncated_a) = db.list_route_scope_settings_bounded("project-a").unwrap();
    assert!(truncated_a);
    assert_eq!(settings_a.len(), 256);
    assert!(
        settings_a
            .iter()
            .all(|setting| setting.project_id == "project-a")
    );
    assert_eq!(settings_a[0].scope, RouteScopeKind::Project);
    assert_eq!(settings_a[0].scope_ref, "project-a");
    assert_eq!(settings_a[1].scope, RouteScopeKind::Task);
    assert_eq!(settings_a[1].scope_ref, "task-000");
    assert!(settings_a.windows(2).all(|pair| {
        (pair[0].scope.as_str(), pair[0].scope_ref.as_str())
            < (pair[1].scope.as_str(), pair[1].scope_ref.as_str())
    }));

    let (settings_b, truncated_b) = db.list_route_scope_settings_bounded("project-b").unwrap();
    assert!(!truncated_b);
    assert_eq!(settings_b.len(), 1);
    assert_eq!(settings_b[0].project_id, "project-b");
    assert_eq!(settings_b[0].route_mode, RouteMode::Economy);
    assert_eq!(settings_b[0].policy, ProjectPolicy::Restricted);

    let (settings_empty, truncated_empty) =
        db.list_route_scope_settings_bounded("project-c").unwrap();
    assert!(!truncated_empty);
    assert!(settings_empty.is_empty());

    assert!(matches!(
        db.list_route_scope_settings_bounded(""),
        Err(StorageError::RoutePolicy("route_scope_identity"))
    ));
}

fn approval_label(error: StorageError) -> &'static str {
    match error {
        StorageError::Approval(label) => label,
        other => panic!("unexpected error: {other}"),
    }
}

fn raw_table_count(path: &PathBuf, table: &str) -> i64 {
    let conn = rusqlite::Connection::open(path).expect("raw sqlite");
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .expect("raw count")
}

fn approval_record(id: &str) -> ApprovalRecord {
    ApprovalRecord {
        id: id.to_string(),
        project_id: "project-a".to_string(),
        task_id: "task-1".to_string(),
        tool: "http".to_string(),
        operation: "publish".to_string(),
        target: "api.allowed.test:443".to_string(),
        parameters: json!({"method": "POST", "path": "/v1/post"}),
        credential_scope: vec!["provider-key".to_string()],
        risk: "R2Modify".to_string(),
        scope_hash: "a".repeat(64),
        status: ApprovalRecordStatus::Pending,
        one_time: true,
        created_at: NOW,
        expires_at: None,
    }
}

#[test]
fn durable_approval_store_persists_states_and_validates_records() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db, clock, path) = open_db(&dir);
    assert_eq!(db.schema_version().expect("schema"), 51);
    assert!(db.has_approvals_schema().expect("approvals schema"));
    drop(db);
    let redactor = Redactor::empty();
    let mut store = DurableApprovalStore::open(&path).expect("open durable store");
    let id = store.next_approval_id().expect("next id");
    assert_eq!(id, "approval-000001");
    let mut record = approval_record(&id);
    store.insert(&record, &redactor).expect("insert pending");
    drop(store);

    // Reopening over the same SQLite file preserves the exact pending record.
    let mut store = DurableApprovalStore::open(&path).expect("reopen durable store");
    let loaded = store.get(&id).expect("get").expect("record present");
    assert_eq!(loaded, record);
    assert_eq!(store.list().expect("list"), vec![record.clone()]);
    assert_eq!(
        store.next_approval_id().expect("next id"),
        "approval-000002"
    );

    // Every status keeps its explicit detail fields across reopen.
    record.status = ApprovalRecordStatus::Approved {
        decided_by: "owner".to_string(),
        decided_at: NOW + 1,
        high_assurance: true,
    };
    store
        .update(&ApprovalRecordStatus::Pending, &record, &redactor)
        .expect("approve");
    drop(store);
    let mut store = DurableApprovalStore::open(&path).expect("reopen approved");
    assert_eq!(store.get(&id).expect("get").expect("approved"), record);

    let approved_status = record.status.clone();
    record.status = ApprovalRecordStatus::Consumed { at: NOW + 2 };
    store
        .update(&approved_status, &record, &redactor)
        .expect("consume");
    assert_eq!(
        store.get(&id).expect("get").expect("consumed").status,
        ApprovalRecordStatus::Consumed { at: NOW + 2 }
    );

    let mut denied = store.next_approval_id().expect("next id");
    assert_eq!(denied, "approval-000002");
    let mut denied_record = approval_record(&denied);
    store
        .insert(&denied_record, &redactor)
        .expect("insert denied base");
    denied_record.status = ApprovalRecordStatus::Denied {
        decided_at: NOW + 3,
    };
    store
        .update(&ApprovalRecordStatus::Pending, &denied_record, &redactor)
        .expect("deny");
    assert_eq!(
        store.get(&denied).expect("get").expect("denied").status,
        ApprovalRecordStatus::Denied {
            decided_at: NOW + 3
        }
    );

    denied = store.next_approval_id().expect("next id");
    let mut invalidated = approval_record(&denied);
    invalidated.status = ApprovalRecordStatus::Invalidated {
        at: NOW + 4,
        reason: "material_change".to_string(),
    };
    store
        .insert(&invalidated, &redactor)
        .expect("insert invalidated");
    assert_eq!(
        store
            .get(&denied)
            .expect("get")
            .expect("invalidated")
            .status,
        ApprovalRecordStatus::Invalidated {
            at: NOW + 4,
            reason: "material_change".to_string(),
        }
    );

    denied = store.next_approval_id().expect("next id");
    let mut expired = approval_record(&denied);
    expired.expires_at = Some(NOW - 1);
    expired.status = ApprovalRecordStatus::Expired { at: NOW + 5 };
    store.insert(&expired, &redactor).expect("insert expired");
    assert_eq!(store.list().expect("list").len(), 4);

    // Validation fails closed before any SQL write.
    let mut invalid = approval_record("approval-999999");
    invalid.scope_hash = "A".repeat(64);
    assert_eq!(
        approval_label(store.insert(&invalid, &redactor).unwrap_err()),
        APPROVALS_INVALID_LABEL
    );
    invalid = approval_record("approval-999999");
    invalid.status = ApprovalRecordStatus::Approved {
        decided_by: String::new(),
        decided_at: NOW,
        high_assurance: false,
    };
    assert_eq!(
        approval_label(store.insert(&invalid, &redactor).unwrap_err()),
        APPROVALS_INVALID_LABEL
    );
    invalid = approval_record("approval-999999");
    invalid.parameters = json!({"note": "x".repeat(70_000)});
    assert_eq!(
        approval_label(store.insert(&invalid, &redactor).unwrap_err()),
        APPROVALS_INVALID_LABEL
    );
    assert_eq!(raw_table_count(&path, "approvals"), 4);
    let _ = clock;
}

#[test]
fn durable_approval_store_refuses_secret_shaped_records_and_keeps_wal_clean() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db, _clock, path) = open_db(&dir);
    drop(db);
    let canary = "APPROVAL_SCOPE_CANARY_4f9a2c";
    let redactor = Redactor::new([canary]).expect("redactor");
    let mut store = DurableApprovalStore::open(&path).expect("open durable store");
    let id = store.next_approval_id().expect("next id");
    let mut record = approval_record(&id);
    record.parameters = json!({"note": format!("token={canary}")});
    assert_eq!(
        approval_label(store.insert(&record, &redactor).unwrap_err()),
        APPROVALS_REDACTION_LABEL
    );
    assert_eq!(raw_table_count(&path, "approvals"), 0);

    record.parameters = json!({"note": "clean"});
    store.insert(&record, &redactor).expect("clean insert");
    record.status = ApprovalRecordStatus::Approved {
        decided_by: canary.to_string(),
        decided_at: NOW,
        high_assurance: false,
    };
    assert_eq!(
        approval_label(
            store
                .update(&ApprovalRecordStatus::Pending, &record, &redactor)
                .unwrap_err()
        ),
        APPROVALS_REDACTION_LABEL
    );
    assert_eq!(
        store.get(&id).expect("get").expect("record").status,
        ApprovalRecordStatus::Pending
    );
    drop(store);
    for suffix in ["", "-wal", "-shm"] {
        let candidate: PathBuf = format!("{}{}", path.display(), suffix).into();
        if let Ok(bytes) = fs::read(&candidate) {
            assert!(
                !bytes
                    .windows(canary.len())
                    .any(|window| window == canary.as_bytes()),
                "canary found in approval store file {candidate:?}"
            );
        }
    }
}

#[test]
fn durable_approval_store_refuses_writes_when_redactor_errors() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db, _clock, path) = open_db(&dir);
    drop(db);
    let mut store = DurableApprovalStore::open(&path).expect("open durable store");
    let id = store.next_approval_id().expect("next id");
    let record = approval_record(&id);
    // A failing PayloadRedactor aborts the write fail closed with the fixed
    // redaction label and leaves no row behind.
    assert_eq!(
        approval_label(store.insert(&record, &FailingRedactor).unwrap_err()),
        APPROVALS_REDACTION_LABEL
    );
    assert_eq!(raw_table_count(&path, "approvals"), 0);

    let redactor = Redactor::empty();
    store.insert(&record, &redactor).expect("clean insert");
    let mut approved = record.clone();
    approved.status = ApprovalRecordStatus::Approved {
        decided_by: "owner".to_string(),
        decided_at: NOW,
        high_assurance: false,
    };
    assert_eq!(
        approval_label(
            store
                .update(&ApprovalRecordStatus::Pending, &approved, &FailingRedactor)
                .unwrap_err()
        ),
        APPROVALS_REDACTION_LABEL
    );
    assert_eq!(
        store.get(&id).expect("get").expect("record").status,
        ApprovalRecordStatus::Pending
    );
}

#[test]
fn durable_approval_store_open_does_not_create_or_accept_unmigrated_database() {
    let dir = tempfile::tempdir().expect("tempdir");
    // A missing path fails closed without leaving an empty SQLite file behind.
    let missing = dir.path().join("missing-approvals.sqlite");
    let error = DurableApprovalStore::open(&missing)
        .err()
        .expect("missing path must fail closed");
    assert!(
        matches!(error, StorageError::Sqlite(_)),
        "unexpected missing-path error: {error}"
    );
    assert!(
        !missing.exists(),
        "opening a missing path must not create an empty database file"
    );
    // An existing but unmigrated database fails closed with the schema label.
    let existing = dir.path().join("unmigrated-approvals.sqlite");
    drop(rusqlite::Connection::open(&existing).expect("create empty sqlite file"));
    let error = DurableApprovalStore::open(&existing)
        .err()
        .expect("unmigrated database must fail closed");
    assert_eq!(approval_label(error), APPROVALS_SCHEMA_REASON);
}

#[test]
fn durable_approval_store_cross_connection_cas_fails_closed_on_stale_transition() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db, _clock, path) = open_db(&dir);
    drop(db);
    let redactor = Redactor::empty();
    let mut first = DurableApprovalStore::open(&path).expect("first connection");
    let mut second = DurableApprovalStore::open(&path).expect("second connection");

    let id = first.next_approval_id().expect("next id");
    let pending = approval_record(&id);
    first.insert(&pending, &redactor).expect("insert pending");
    // Both connections read the same pending record before either writes.
    let seen_first = first.get(&id).expect("get").expect("pending record");
    let seen_second = second.get(&id).expect("get").expect("pending record");
    assert_eq!(seen_first, pending);
    assert_eq!(seen_second, pending);

    let approved = ApprovalRecord {
        status: ApprovalRecordStatus::Approved {
            decided_by: "owner".to_string(),
            decided_at: NOW + 1,
            high_assurance: false,
        },
        ..pending.clone()
    };
    first
        .update(&ApprovalRecordStatus::Pending, &approved, &redactor)
        .expect("first decision wins");

    // The second connection's stale read cannot overwrite the recorded
    // decision: its compare-and-set fails closed and changes no row.
    let stale_deny = ApprovalRecord {
        status: ApprovalRecordStatus::Denied {
            decided_at: NOW + 2,
        },
        ..seen_second
    };
    assert_eq!(
        approval_label(
            second
                .update(&ApprovalRecordStatus::Pending, &stale_deny, &redactor)
                .unwrap_err()
        ),
        APPROVALS_CONFLICT_LABEL
    );
    assert_eq!(
        second.get(&id).expect("get").expect("approved record"),
        approved
    );

    // One-time consumption is a compare-and-set from `approved`: both
    // connections read approved, and only the first transition to `consumed`
    // wins; the stale second transition changes nothing.
    let consumed_first = first.get(&id).expect("get").expect("approved record");
    let consumed_second = second.get(&id).expect("get").expect("approved record");
    let consumed = ApprovalRecord {
        status: ApprovalRecordStatus::Consumed { at: NOW + 3 },
        ..consumed_first.clone()
    };
    let expected = consumed_first.status.clone();
    first
        .update(&expected, &consumed, &redactor)
        .expect("first consumption wins");
    let stale_consumed = ApprovalRecord {
        status: ApprovalRecordStatus::Consumed { at: NOW + 4 },
        ..consumed_second.clone()
    };
    assert_eq!(
        approval_label(
            second
                .update(&consumed_second.status, &stale_consumed, &redactor)
                .unwrap_err()
        ),
        APPROVALS_CONFLICT_LABEL
    );
    assert_eq!(
        second.get(&id).expect("get").expect("consumed record"),
        consumed
    );

    // A missing row still fails closed with the validation label.
    assert_eq!(
        approval_label(
            second
                .update(
                    &ApprovalRecordStatus::Pending,
                    &approval_record("approval-999999"),
                    &redactor
                )
                .unwrap_err()
        ),
        APPROVALS_INVALID_LABEL
    );

    // Sequence allocation inside the insert transaction continues from the
    // persisted sequence across connections.
    let second_id = second.next_approval_id().expect("next id");
    assert_eq!(second_id, "approval-000002");
    second
        .insert(&approval_record(&second_id), &redactor)
        .expect("second connection insert");
    assert_eq!(first.list().expect("list").len(), 2);
}

#[test]
fn schema_32_refuses_durable_approvals_and_upgrade_preserves_rows_without_backfill() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("legacy-approvals.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    {
        let raw = rusqlite::Connection::open(&path).expect("raw sqlite");
        raw.execute_batch(
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
        )
        .expect("schema migrations table");
        for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 32) {
            raw.execute_batch(migration.sql).expect("legacy migration");
            raw.execute(
                "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
                rusqlite::params![migration.version, migration.name],
            )
            .expect("record legacy migration");
        }
    }
    {
        let mut db = Database::open(&path).expect("open legacy");
        assert_eq!(db.schema_version().expect("schema"), 32);
        db.create_task("project-a", "kept", &clock, &redactor)
            .expect("kept task");
    }
    let db = Database::open(&path).expect("open legacy");
    assert_eq!(db.schema_version().expect("schema"), 32);
    assert!(!db.has_approvals_schema().expect("legacy schema probe"));
    assert!(
        !db.has_quota_window_label_schema()
            .expect("legacy label probe")
    );
    drop(db);
    let error = DurableApprovalStore::open(&path)
        .err()
        .expect("legacy schema must fail closed");
    assert_eq!(approval_label(error), APPROVALS_SCHEMA_REASON);

    let mut db = Database::open(&path).expect("open upgrade");
    let applied = db.migrate(&clock).expect("upgrade");
    assert_eq!(applied.len(), 19);
    assert_eq!(applied[0].version, 33);
    assert_eq!(applied[0].name, "0033_approval_store");
    assert_eq!(applied[1].version, 34);
    assert_eq!(applied[1].name, "0034_plan_quota_window_label");
    assert_eq!(applied[2].version, 35);
    assert_eq!(applied[2].name, "0035_telemetry_retention");
    assert_eq!(applied[3].version, 36);
    assert_eq!(applied[3].name, "0036_resource_leases");
    assert_eq!(applied[4].version, 37);
    assert_eq!(applied[4].name, "0037_task_impact_budget");
    assert_eq!(applied[5].version, 38);
    assert_eq!(applied[5].name, "0038_task_forks");
    assert_eq!(applied[6].name, "0039_result_conflicts");
    assert_eq!(applied[7].name, "0040_compression_signals");
    assert_eq!(applied[8].name, "0041_task_file_changes");
    assert_eq!(db.schema_version().expect("schema"), 51);
    assert!(db.has_approvals_schema().expect("upgraded schema"));
    assert!(db.has_quota_window_label_schema().expect("upgraded label"));
    // Existing task and its event survive; nothing is backfilled into approvals.
    assert_eq!(
        db.get_task("project-a", "kept").expect("kept").task_id,
        "kept"
    );
    assert_eq!(raw_table_count(&path, "events"), 1);
    assert_eq!(raw_table_count(&path, "approvals"), 0);
    drop(db);
    let store = DurableApprovalStore::open(&path).expect("upgraded store opens");
    assert!(store.list().expect("empty list").is_empty());
    // Partial/drifted schema: current schema without the approvals table fails closed.
    drop(store);
    {
        let conn = rusqlite::Connection::open(&path).expect("raw sqlite");
        conn.execute_batch("DROP TABLE approvals;").expect("drop");
    }
    let error = DurableApprovalStore::open(&path)
        .err()
        .expect("partial schema must fail closed");
    assert_eq!(approval_label(error), APPROVALS_SCHEMA_REASON);
    let db = Database::open(&path).expect("open partial");
    assert_eq!(
        approval_label(db.has_approvals_schema().expect_err("partial schema")),
        APPROVALS_SCHEMA_REASON
    );
    drop(db);
    // Drifted columns on the current version also fail closed.
    {
        let conn = rusqlite::Connection::open(&path).expect("raw sqlite");
        conn.execute_batch("CREATE TABLE approvals (id TEXT PRIMARY KEY);")
            .expect("drifted table");
    }
    let db = Database::open(&path).expect("open drifted");
    assert_eq!(
        approval_label(db.has_approvals_schema().expect_err("drifted schema")),
        APPROVALS_SCHEMA_REASON
    );
    assert_eq!(
        approval_label(
            DurableApprovalStore::open(&path)
                .err()
                .expect("drifted store fails closed")
        ),
        APPROVALS_SCHEMA_REASON
    );
    // The exact 22 columns without the STRICT table flag also fail closed.
    {
        let conn = rusqlite::Connection::open(&path).expect("raw sqlite");
        conn.execute_batch(
            "DROP TABLE approvals;
             CREATE TABLE approvals (
                seq INTEGER PRIMARY KEY,
                id TEXT NOT NULL,
                project_id TEXT NOT NULL,
                task_id TEXT NOT NULL,
                tool TEXT NOT NULL,
                operation TEXT NOT NULL,
                target TEXT NOT NULL,
                parameters_json TEXT NOT NULL,
                credential_scope_json TEXT NOT NULL,
                risk TEXT NOT NULL,
                scope_hash TEXT NOT NULL,
                status TEXT NOT NULL,
                one_time INTEGER NOT NULL,
                created_at INTEGER NOT NULL,
                expires_at INTEGER,
                decided_at INTEGER,
                decided_by TEXT,
                high_assurance INTEGER NOT NULL,
                invalidated_at INTEGER,
                invalidated_reason TEXT,
                consumed_at INTEGER,
                expired_at INTEGER
             );",
        )
        .expect("non-strict table");
    }
    let db = Database::open(&path).expect("open non-strict");
    assert_eq!(
        approval_label(db.has_approvals_schema().expect_err("non-strict schema")),
        APPROVALS_SCHEMA_REASON
    );
    drop(db);
    // A permissive table with the same 22 column names fails closed too.
    {
        let conn = rusqlite::Connection::open(&path).expect("raw sqlite");
        conn.execute_batch(
            "DROP TABLE approvals;
             CREATE TABLE approvals (
                seq INTEGER,
                id TEXT,
                project_id TEXT,
                task_id TEXT,
                tool TEXT,
                operation TEXT,
                target TEXT,
                parameters_json TEXT,
                credential_scope_json TEXT,
                risk TEXT,
                scope_hash TEXT,
                status TEXT,
                one_time TEXT,
                created_at TEXT,
                expires_at TEXT,
                decided_at TEXT,
                decided_by TEXT,
                high_assurance TEXT,
                invalidated_at TEXT,
                invalidated_reason TEXT,
                consumed_at TEXT,
                expired_at TEXT
             );",
        )
        .expect("permissive drifted table");
    }
    let db = Database::open(&path).expect("open permissive drift");
    assert_eq!(
        approval_label(
            db.has_approvals_schema()
                .expect_err("permissive drifted schema")
        ),
        APPROVALS_SCHEMA_REASON
    );
    assert_eq!(
        approval_label(
            DurableApprovalStore::open(&path)
                .err()
                .expect("permissive drifted store fails closed")
        ),
        APPROVALS_SCHEMA_REASON
    );
}

fn quota_error_label(error: StorageError) -> &'static str {
    match error {
        StorageError::Quota(label) => label,
        other => panic!("unexpected storage error: {other}"),
    }
}

#[test]
fn plan_quota_window_label_snapshot_records_and_reads_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _path) = open_db(&dir);
    let recorded = db
        .record_quota_snapshot(
            QuotaSnapshotDraft {
                project_id: "project-a",
                scope: LimitScope::Account,
                scope_ref: "openai:acct-1",
                window: QuotaWindow::Session,
                label: QuotaLabel::Reported,
                limit_value: Some(10_000),
                used_value: Some(300),
                reset_at: Some(NOW + 3600),
                window_label: Some("5h"),
            },
            &clock,
        )
        .expect("record labelled snapshot");
    assert_eq!(recorded.window_label.as_deref(), Some("5h"));
    assert_eq!(recorded.label, QuotaLabel::Reported);
    assert_eq!(recorded.limit_value, Some(10_000));
    assert_eq!(recorded.used_value, Some(300));
    assert_eq!(recorded.reset_at, Some(NOW + 3600));

    let latest = db
        .latest_quota_snapshot(
            "project-a",
            LimitScope::Account,
            "openai:acct-1",
            QuotaWindow::Session,
        )
        .expect("latest snapshot")
        .expect("snapshot present");
    assert_eq!(latest, recorded);
    assert_eq!(
        db.list_quota_snapshots("project-a").expect("list"),
        vec![recorded.clone()]
    );
    let (listed, truncated) = db
        .list_latest_quota_snapshots_bounded("project-a")
        .expect("bounded latest");
    assert_eq!(listed, vec![recorded]);
    assert!(!truncated);

    let unknown = db
        .record_quota_snapshot(
            QuotaSnapshotDraft {
                project_id: "project-a",
                scope: LimitScope::Account,
                scope_ref: "anthropic:acct-2",
                window: QuotaWindow::Weekly,
                label: QuotaLabel::Unknown,
                limit_value: None,
                used_value: None,
                reset_at: None,
                window_label: Some("Weekly"),
            },
            &clock,
        )
        .expect("unknown snapshot");
    assert_eq!(unknown.label, QuotaLabel::Unknown);
    assert_eq!(unknown.limit_value, None);
    assert_eq!(unknown.used_value, None);
    assert_eq!(unknown.reset_at, None);
    assert_eq!(unknown.window_label.as_deref(), Some("Weekly"));

    for bad_label in ["", "5 h", "fivehours!label", "0123456789abcdefg", "5ä"] {
        let error = db
            .record_quota_snapshot(
                QuotaSnapshotDraft {
                    project_id: "project-a",
                    scope: LimitScope::Account,
                    scope_ref: "openai:acct-1",
                    window: QuotaWindow::Session,
                    label: QuotaLabel::Reported,
                    limit_value: Some(10_000),
                    used_value: Some(1),
                    reset_at: None,
                    window_label: Some(bad_label),
                },
                &clock,
            )
            .expect_err("invalid window label must fail closed");
        assert_eq!(quota_error_label(error), "quota_window_label");
    }
    let without_label = db
        .record_quota_snapshot(
            QuotaSnapshotDraft {
                project_id: "project-a",
                scope: LimitScope::Account,
                scope_ref: "openai:acct-1",
                window: QuotaWindow::Session,
                label: QuotaLabel::Reported,
                limit_value: Some(10_000),
                used_value: Some(400),
                reset_at: None,
                window_label: None,
            },
            &clock,
        )
        .expect("snapshot without label");
    assert_eq!(without_label.window_label, None);
}

#[test]
fn latest_quota_snapshots_bounded_orders_truncates_and_isolates_projects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _path) = open_db(&dir);
    let mut record = |project: &str, scope_ref: &str, used: u64| {
        db.record_quota_snapshot(
            QuotaSnapshotDraft {
                project_id: project,
                scope: LimitScope::Account,
                scope_ref,
                window: QuotaWindow::Session,
                label: QuotaLabel::Reported,
                limit_value: Some(10_000),
                used_value: Some(used),
                reset_at: None,
                window_label: Some("5h"),
            },
            &clock,
        )
        .expect("record snapshot");
    };
    record("project-a", "acct-000", 1);
    record("project-a", "acct-000", 2);
    for index in 1..MAX_QUOTA_LIST {
        record("project-a", &format!("acct-{index:03}"), index as u64);
    }
    record("project-a", "acct-256", 256);
    record("project-b", "acct-foreign", 9);

    let (listed, truncated) = db
        .list_latest_quota_snapshots_bounded("project-a")
        .expect("bounded listing");
    assert_eq!(listed.len(), MAX_QUOTA_LIST);
    assert!(truncated);
    assert_eq!(listed[0].scope_ref, "acct-000");
    assert_eq!(listed[0].used_value, Some(2));
    assert_eq!(listed[0].seq, 2);
    assert_eq!(listed[MAX_QUOTA_LIST - 1].scope_ref, "acct-255");
    assert!(listed.iter().all(|row| row.project_id == "project-a"));
    assert!(listed.iter().all(|row| row.scope_ref != "acct-foreign"));
    let (foreign, foreign_truncated) = db
        .list_latest_quota_snapshots_bounded("project-b")
        .expect("foreign listing");
    assert_eq!(foreign.len(), 1);
    assert_eq!(foreign[0].scope_ref, "acct-foreign");
    assert!(!foreign_truncated);
}

#[test]
fn schema_33_quota_snapshots_fail_closed_on_window_label_and_upgrade_preserves_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("legacy-window-label.sqlite");
    let clock = FixedClock::new(NOW);
    {
        let raw = rusqlite::Connection::open(&path).expect("raw sqlite");
        raw.execute_batch(
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
        )
        .expect("schema migrations table");
        for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 33) {
            raw.execute_batch(migration.sql).expect("legacy migration");
            raw.execute(
                "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
                rusqlite::params![migration.version, migration.name],
            )
            .expect("record legacy migration");
        }
        raw.execute_batch(
            "INSERT INTO quota_snapshots
                (project_id, scope, scope_ref, window, seq, label, limit_value, used_value,
                 reset_at, recorded_at)
             VALUES ('project-a', 'account', 'openai:acct-1', 'session', 1, 'reported',
                     10000, 300, NULL, 100);",
        )
        .expect("legacy snapshot row");
    }
    let mut db = Database::open(&path).expect("open schema 33");
    assert_eq!(db.schema_version().expect("schema"), 33);
    assert!(!db.has_quota_window_label_schema().expect("legacy probe"));
    let legacy_latest = db
        .latest_quota_snapshot(
            "project-a",
            LimitScope::Account,
            "openai:acct-1",
            QuotaWindow::Session,
        )
        .expect("legacy latest")
        .expect("legacy row");
    assert_eq!(legacy_latest.window_label, None);
    assert_eq!(legacy_latest.used_value, Some(300));
    assert_eq!(
        quota_error_label(
            db.list_latest_quota_snapshots_bounded("project-a")
                .expect_err("listing must fail closed before migration 34")
        ),
        "quota_window_schema"
    );
    let labelled_error = db
        .record_quota_snapshot(
            QuotaSnapshotDraft {
                project_id: "project-a",
                scope: LimitScope::Account,
                scope_ref: "openai:acct-1",
                window: QuotaWindow::Session,
                label: QuotaLabel::Reported,
                limit_value: Some(10_000),
                used_value: Some(301),
                reset_at: None,
                window_label: Some("5h"),
            },
            &clock,
        )
        .expect_err("labelled snapshot must fail closed before migration 34");
    assert_eq!(quota_error_label(labelled_error), "quota_window_schema");
    // Existing schema-33 snapshot behaviour still works without a label.
    db.record_quota_snapshot(
        QuotaSnapshotDraft {
            project_id: "project-a",
            scope: LimitScope::Account,
            scope_ref: "openai:acct-1",
            window: QuotaWindow::Session,
            label: QuotaLabel::Reported,
            limit_value: Some(10_000),
            used_value: Some(302),
            reset_at: None,
            window_label: None,
        },
        &clock,
    )
    .expect("legacy unlabelled snapshot");
    drop(db);

    let mut db = Database::open(&path).expect("open upgrade");
    let applied = db.migrate(&clock).expect("upgrade");
    assert_eq!(applied.len(), 18);
    assert_eq!(applied[0].version, 34);
    assert_eq!(applied[0].name, "0034_plan_quota_window_label");
    assert_eq!(applied[1].version, 35);
    assert_eq!(applied[1].name, "0035_telemetry_retention");
    assert_eq!(applied[2].version, 36);
    assert_eq!(applied[2].name, "0036_resource_leases");
    assert_eq!(applied[3].version, 37);
    assert_eq!(applied[3].name, "0037_task_impact_budget");
    assert_eq!(applied[4].version, 38);
    assert_eq!(applied[4].name, "0038_task_forks");
    assert_eq!(applied[5].name, "0039_result_conflicts");
    assert_eq!(applied[6].name, "0040_compression_signals");
    assert_eq!(applied[7].name, "0041_task_file_changes");
    assert_eq!(db.schema_version().expect("schema"), 51);
    assert!(db.has_quota_window_label_schema().expect("upgraded probe"));
    let rows = db.list_quota_snapshots("project-a").expect("upgraded rows");
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.window_label.is_none()));
    assert_eq!(rows[0].used_value, Some(300));
    assert_eq!(rows[0].seq, 1);
    let labelled = db
        .record_quota_snapshot(
            QuotaSnapshotDraft {
                project_id: "project-a",
                scope: LimitScope::Account,
                scope_ref: "openai:acct-1",
                window: QuotaWindow::Session,
                label: QuotaLabel::Reported,
                limit_value: Some(10_000),
                used_value: Some(303),
                reset_at: Some(NOW + 60),
                window_label: Some("5h"),
            },
            &clock,
        )
        .expect("labelled snapshot after upgrade");
    assert_eq!(labelled.window_label.as_deref(), Some("5h"));
    let (listed, truncated) = db
        .list_latest_quota_snapshots_bounded("project-a")
        .expect("bounded latest after upgrade");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].used_value, Some(303));
    assert_eq!(listed[0].window_label.as_deref(), Some("5h"));
    assert!(!truncated);
}

#[test]
fn list_extension_overview_bounded_filters_orders_truncates_and_reports_state() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("extensions-overview.sqlite");
    let clock = FixedClock::new(NOW);
    let mut random = DeterministicRandom::new(9);
    drop(Database::open_migrated(&path, &clock, &mut random).expect("migrate"));

    const MANIFEST: &str = include_str!("../../../fixtures/extensions/local_skill/manifest.json");
    let digest = {
        let mut hasher = Sha256::new();
        hasher.update(b"synapbench-extension-permissions-v1\n");
        for line in [
            "credential\0docs-token",
            "permission\0file_read\0reports/test-report.json",
            "tool\0read_test_report",
        ] {
            hasher.update(line.as_bytes());
            hasher.update(b"\n");
        }
        hex::encode(hasher.finalize())
    };
    let integrity = "b".repeat(64);
    let insert_install = |conn: &rusqlite::Connection,
                          scope: &str,
                          project_id: &str,
                          id: &str,
                          version: &str,
                          manifest: &str,
                          body: &str|
     -> i64 {
        conn.execute(
            "INSERT INTO extension_installs
                (install_scope, project_id, extension_id, version, extension_type,
                 integrity_digest, permission_digest, origin_kind, state, manifest_json,
                 instruction_body, file_count, installed_by, installed_at)
             VALUES (?1, ?2, ?3, ?4, 'skill', ?5, ?6, 'local_directory', 'installed_disabled',
                     ?7, ?8, 1, 'operator', ?9)",
            rusqlite::params![
                scope, project_id, id, version, integrity, digest, manifest, body, NOW
            ],
        )
        .expect("insert fixture install");
        conn.last_insert_rowid()
    };

    let project_manifest = MANIFEST.to_string();
    let global_manifest = MANIFEST.replace("\"1.0.0\"", "\"2.0.0\"");
    let restricted_manifest = MANIFEST
        .replace("\"release-notes\"", "\"restricted-skill\"")
        .replace("\"Release notes\"", "\"Restricted skill\"");
    let foreign_manifest = MANIFEST
        .replace("\"release-notes\"", "\"foreign-ext\"")
        .replace("\"Release notes\"", "\"Foreign extension\"");

    let (project_seq, global_seq, restricted_seq, foreign_seq) = {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let project_seq = insert_install(
            &conn,
            "project",
            "project-a",
            "release-notes",
            "1.0.0",
            &project_manifest,
            "PROJECT-A-BODY-CANARY-0001",
        );
        let global_seq = insert_install(
            &conn,
            "global",
            "",
            "release-notes",
            "2.0.0",
            &global_manifest,
            "GLOBAL-BODY-CANARY-0002",
        );
        let restricted_seq = insert_install(
            &conn,
            "project",
            "project-a",
            "restricted-skill",
            "1.0.0",
            &restricted_manifest,
            "RESTRICTED-BODY-CANARY-0003",
        );
        let foreign_seq = insert_install(
            &conn,
            "project",
            "project-b",
            "foreign-ext",
            "1.0.0",
            &foreign_manifest,
            "FOREIGN-BODY-CANARY-0004",
        );
        conn.execute(
            "INSERT INTO extension_reviews
                (project_id, install_seq, permission_digest, approval_ref, reviewed_by, reviewed_at)
             VALUES ('project-a', ?1, ?2, 'approval-overview-1', 'owner', ?3)",
            rusqlite::params![project_seq, digest, NOW],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO extension_reviews
                (project_id, install_seq, permission_digest, approval_ref, reviewed_by, reviewed_at)
             VALUES ('project-a', ?1, ?2, 'approval-overview-2', 'owner', ?3)",
            rusqlite::params![restricted_seq, digest, NOW],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO extension_activations
                (project_id, install_seq, scope_kind, scope_id, state, approval_ref,
                 updated_by, created_at, updated_at)
             VALUES ('project-a', ?1, 'project', 'project-a', 'active', 'approval-overview-1',
                     'owner', ?2, ?2)",
            rusqlite::params![project_seq, NOW],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO extension_activations
                (project_id, install_seq, scope_kind, scope_id, state, approval_ref,
                 updated_by, created_at, updated_at)
             VALUES ('project-a', ?1, 'project', 'project-a', 'revoked', NULL,
                     'owner', ?2, ?2)",
            rusqlite::params![restricted_seq, NOW],
        )
        .unwrap();
        (project_seq, global_seq, restricted_seq, foreign_seq)
    };
    assert!(project_seq > 0 && global_seq > project_seq);
    assert!(restricted_seq > global_seq && foreign_seq > restricted_seq);

    let db = Database::open(&path).expect("open migrated");
    let (rows, truncated) = db
        .list_extension_overview_bounded("project-a")
        .expect("bounded overview");
    assert!(!truncated);
    assert_eq!(rows.len(), 3, "own project installs and the global install");
    let order: Vec<(&str, &str, &str)> = rows
        .iter()
        .map(|row| {
            (
                row.extension_id.as_str(),
                row.version.as_str(),
                row.install_scope.as_str(),
            )
        })
        .collect();
    assert_eq!(
        order,
        vec![
            ("release-notes", "1.0.0", "project"),
            ("release-notes", "2.0.0", "global"),
            ("restricted-skill", "1.0.0", "project"),
        ]
    );
    assert!(
        rows.iter()
            .all(|row| row.install_state.as_str() == "installed_disabled")
    );

    let project = &rows[0];
    assert_eq!(project.name, "Release notes");
    assert_eq!(project.extension_type.as_str(), "skill");
    assert_eq!(project.permission_digest, digest);
    assert_eq!(project.permissions.len(), 1);
    assert_eq!(project.permissions[0].kind.as_str(), "file_read");
    assert_eq!(project.permissions[0].target, "reports/test-report.json");
    assert_eq!(project.credential_names, vec!["docs-token".to_string()]);
    assert!(project.reviewed);
    assert_eq!(project.project_activation.as_str(), "active");

    let global = &rows[1];
    assert!(!global.reviewed, "no review row for the global install");
    assert_eq!(
        global.project_activation.as_str(),
        "inactive",
        "a global install stays metadata-only without this project's activation"
    );

    let restricted = &rows[2];
    assert!(restricted.reviewed);
    assert_eq!(restricted.project_activation.as_str(), "denied");

    let foreign_rows = db
        .list_extension_overview_bounded("project-b")
        .expect("project-b overview");
    assert!(
        foreign_rows
            .0
            .iter()
            .all(|row| row.extension_id != "restricted-skill")
    );
    assert!(
        foreign_rows
            .0
            .iter()
            .any(|row| row.extension_id == "foreign-ext")
    );
    assert!(
        !foreign_rows
            .0
            .iter()
            .any(|row| row.name == "Release notes" && row.install_scope.as_str() == "project")
    );

    // Grow the visible listing to the 256-row bound, then past it.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        for index in 0..253 {
            let id = format!("bulk-{index:03}");
            let manifest = MANIFEST.replace("\"release-notes\"", &format!("\"{id}\""));
            insert_install(
                &conn,
                "project",
                "project-a",
                &id,
                "1.0.0",
                &manifest,
                "BULK-BODY",
            );
        }
    }
    let (capped, truncated) = db
        .list_extension_overview_bounded("project-a")
        .expect("overview at bound");
    assert_eq!(capped.len(), 256);
    assert!(!truncated, "exactly 256 visible rows is not truncated");
    assert_eq!(capped[0].extension_id, "release-notes");
    assert_eq!(capped[255].extension_id, "bulk-252");

    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let manifest = MANIFEST.replace("\"release-notes\"", "\"bulk-253\"");
        insert_install(
            &conn,
            "project",
            "project-a",
            "bulk-253",
            "1.0.0",
            &manifest,
            "BULK-BODY",
        );
    }
    let (truncated_rows, truncated) = db
        .list_extension_overview_bounded("project-a")
        .expect("overview past bound");
    assert_eq!(truncated_rows.len(), 256);
    assert!(truncated, "a 257th visible row sets the truncation flag");
    assert_eq!(truncated_rows[255].extension_id, "bulk-252");
    assert!(
        truncated_rows
            .iter()
            .all(|row| row.extension_id != "bulk-253")
    );
    assert!(
        !truncated_rows
            .iter()
            .any(|row| row.extension_id == "foreign-ext")
    );
}

fn stored_events(conn: &rusqlite::Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
        .expect("event count")
}

#[test]
fn pause_at_retained_checkpoint_guards_and_releases_the_lease() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (mut db, clock, path) = open_db(&dir);
    let redactor = Redactor::empty();
    db.create_task("project-a", "t", &clock, &redactor)
        .expect("create");
    assert!(matches!(
        db.pause_task_at_checkpoint("project-a", "t", 1, &clock, &redactor),
        Err(StorageError::MissingCheckpoint { .. })
    ));
    db.save_checkpoint(
        "project-a",
        "t",
        1,
        &json!({"goal": "g"}),
        &clock,
        &redactor,
    )
    .expect("checkpoint");
    let claimed = db
        .claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
        .expect("claim")
        .expect("task");
    let version = claimed.task.version;
    assert!(matches!(
        db.pause_task_at_checkpoint("project-a", "t", version - 1, &clock, &redactor),
        Err(StorageError::VersionConflict { .. })
    ));
    assert!(matches!(
        db.pause_task_at_checkpoint("project-b", "t", version, &clock, &redactor),
        Err(StorageError::ProjectMismatch { .. } | StorageError::TaskNotFound { .. })
    ));

    // A failing event insert rolls the lease release and status back.
    let raw = rusqlite::Connection::open(&path).expect("raw");
    raw.execute_batch(
        "CREATE TRIGGER fail_pause BEFORE INSERT ON events
         BEGIN SELECT RAISE(ABORT, 'forced'); END;",
    )
    .expect("trigger");
    let events_before = stored_events(&raw);
    assert!(
        db.pause_task_at_checkpoint("project-a", "t", version, &clock, &redactor)
            .is_err()
    );
    let task = db.get_task("project-a", "t").expect("task");
    assert_eq!((task.status, task.version), (TaskStatus::Running, version));
    assert!(db.get_lease("project-a", "t").expect("lease").is_some());
    assert_eq!(stored_events(&raw), events_before);
    raw.execute_batch("DROP TRIGGER fail_pause;").expect("drop");

    let paused = db
        .pause_task_at_checkpoint("project-a", "t", version, &clock, &redactor)
        .expect("pause");
    assert_eq!(paused.status, TaskStatus::Paused);
    assert_eq!(paused.step, 1);
    assert!(db.get_lease("project-a", "t").expect("lease").is_none());
    assert_eq!(
        db.list_checkpoint_history("project-a", "t")
            .expect("history")
            .len(),
        1
    );

    // Every status outside the pausable set is refused without a write.
    for status in [
        "draft",
        "paused",
        "stopped",
        "blocked",
        "reconciling",
        "completed",
        "failed",
        "cancelled",
    ] {
        raw.execute("UPDATE tasks SET status = ?1 WHERE task_id = 't'", [status])
            .expect("status");
        let events_before = stored_events(&raw);
        assert!(
            matches!(
                db.pause_task_at_checkpoint("project-a", "t", paused.version, &clock, &redactor),
                Err(StorageError::InvalidTaskTransition { .. })
            ),
            "{status}"
        );
        assert_eq!(stored_events(&raw), events_before);
    }
}

#[test]
fn pause_at_retained_checkpoint_refuses_a_dispatched_effect() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (mut db, clock, _path) = open_db(&dir);
    let redactor = Redactor::empty();
    db.create_task("project-a", "t", &clock, &redactor)
        .expect("create");
    db.save_checkpoint(
        "project-a",
        "t",
        1,
        &json!({"goal": "g"}),
        &clock,
        &redactor,
    )
    .expect("checkpoint");
    let payload = json!({"report": "r"});
    db.prepare_effect(
        &impkeeper_storage::NewEffect {
            project_id: "project-a",
            task_id: "t",
            idem_key: "idem",
            effect_id: "effect",
            payload: &payload,
        },
        &clock,
        &redactor,
    )
    .expect("prepare");
    db.try_mark_dispatched("idem", &clock, &redactor)
        .expect("dispatch");
    let version = db.get_task("project-a", "t").expect("task").version;
    assert!(matches!(
        db.pause_task_at_checkpoint("project-a", "t", version, &clock, &redactor),
        Err(StorageError::EffectInFlight { .. })
    ));
    db.confirm_effect("idem", &json!({"ok": true}), &clock, &redactor)
        .expect("confirm");
    let version = db.get_task("project-a", "t").expect("task").version;
    db.pause_task_at_checkpoint("project-a", "t", version, &clock, &redactor)
        .expect("pause after the receipt");
}

#[test]
fn pause_and_stop_keep_a_due_time_that_resume_enforces() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (mut db, clock, path) = open_db(&dir);
    let redactor = Redactor::empty();
    let raw = rusqlite::Connection::open(&path).expect("raw");
    for (index, (task, status, control)) in [
        ("q-pause", "waiting_for_quota", "pause"),
        ("q-draft", "waiting_for_quota", "checkpoint"),
        ("q-stop", "waiting_for_quota", "stop"),
        ("q-stop-draft", "waiting_for_quota", "stop_checkpoint"),
        ("r-pause", "retrying", "pause"),
        ("r-stop", "retrying", "stop"),
    ]
    .into_iter()
    .enumerate()
    {
        // The health clock only moves forward, so each wait is due later.
        let due = NOW + 3600 * (index as i64 + 1);
        db.create_task("project-a", task, &clock, &redactor)
            .expect("create");
        db.save_checkpoint(
            "project-a",
            task,
            1,
            &json!({"goal": "g"}),
            &clock,
            &redactor,
        )
        .expect("checkpoint");
        raw.execute(
            "UPDATE tasks SET status = ?1, next_eligible_at = ?2 WHERE task_id = ?3",
            rusqlite::params![status, due, task],
        )
        .expect("wait");
        let version = db.get_task("project-a", task).expect("task").version;
        let state = json!({"goal": "g"});
        let held = match control {
            "pause" => db
                .pause_task_at_checkpoint("project-a", task, version, &clock, &redactor)
                .expect("pause"),
            "checkpoint" => {
                db.pause_task_with_checkpoint(
                    "project-a",
                    task,
                    version,
                    1,
                    &state,
                    &clock,
                    &redactor,
                )
                .expect("pause draft")
                .1
            }
            "stop" => db
                .stop_task("project-a", task, version, &clock, &redactor)
                .expect("stop"),
            _ => {
                db.stop_task_with_checkpoint(
                    "project-a",
                    task,
                    version,
                    1,
                    &state,
                    &clock,
                    &redactor,
                )
                .expect("stop draft")
                .1
            }
        };
        assert_eq!(held.next_eligible_at, Some(due), "{task}");
        let resume = |db: &mut Database, at: i64| {
            db.resume_task(
                "project-a",
                task,
                held.version,
                &FixedClock::new(at),
                &redactor,
            )
        };
        let early = resume(&mut db, due - 1);
        assert!(
            matches!(early, Err(StorageError::Quota("quota_wait_not_due"))),
            "{task}: {early:?}"
        );
        let resumed = resume(&mut db, due).expect("due resume");
        assert_eq!(resumed.status, TaskStatus::Queued, "{task}");
        assert_eq!(resumed.next_eligible_at, None, "{task}");
        db.cancel_task("project-a", task, resumed.version, &clock, &redactor)
            .expect("cancel");
    }
}

#[test]
fn a_guarded_claim_never_takes_the_next_task() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (mut db, clock, _path) = open_db(&dir);
    let redactor = Redactor::empty();
    for task in ["first", "second"] {
        db.create_task("project-a", task, &clock, &redactor)
            .expect("create");
    }
    db.pause_task("project-a", "first", 1, &clock, &redactor)
        .expect("pause");
    assert!(
        db.claim_next_task_if_queued("project-a", "first", "worker", 30, &clock, &redactor)
            .expect("claim")
            .is_none()
    );
    let second = db.get_task("project-a", "second").expect("task");
    assert_eq!((second.status, second.version), (TaskStatus::Queued, 1));
    let claimed = db
        .claim_next_task_if_queued("project-a", "second", "worker", 30, &clock, &redactor)
        .expect("claim")
        .expect("task");
    assert_eq!(claimed.task.task_id, "second");
}

#[test]
fn a_reply_ending_under_an_unseen_emergency_stop_stores_no_proposal() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, clock, _) = open_db(&dir);
    db.create_conversation(&impkeeper_storage::conversations::Conversation {
        conversation_id: "c-1".into(),
        project_id: "p".into(),
        title: "t".into(),
        model: None,
        created_at: NOW,
    })
    .unwrap();
    let (_, reply) = db
        .begin_exchange("p", "c-1", "hi", "m", "1", false, NOW)
        .unwrap();
    db.activate_emergency_stop("owner", &clock).unwrap();
    let turn = db
        .finish_turn(
            "p",
            "c-1",
            reply.turn_no,
            impkeeper_storage::conversations::TurnEnd {
                status: "complete",
                reason: None,
                input_tokens: None,
                output_tokens: None,
                proposal: Some("read the report"),
            },
            NOW,
        )
        .unwrap()
        .unwrap();
    assert_eq!(turn.status, "cancelled");
    assert_eq!(turn.reason.as_deref(), Some("emergency_stop_active"));
    assert!(turn.proposal.is_none());
}
