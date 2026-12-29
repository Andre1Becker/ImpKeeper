use std::path::{Path, PathBuf};

use impkeeper_context::{MAX_FILTER_BYTES, detect_category};
use impkeeper_core::clock::FixedClock;
use impkeeper_core::event::EventType;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_core::task::TaskStatus;
use impkeeper_orchestrator::{
    ActionOutput, ActionOutputDraft, AttemptMode, CheckpointDraft, CompressionRequestDraft,
    CompressionResult, CompressionSignalDraft, ContextEntryDraft, ContextHandoverDraft,
    HOST_AUTHORITY_KINDS, HandoverKind, Orchestrator, OrchestratorError, RotationReason,
    RotationResource, rotation_reason_allowed,
};
use impkeeper_storage::{
    CONTEXT_ENGINE_SCHEMA_REASON, MIGRATIONS, NewEffect, ReplayOutcome, StorageError,
    protected_context_floor,
};
use rusqlite::Connection;
use serde_json::{Value, json};

const PROJECT: &str = "project";
const OTHER: &str = "other-project";
const NOW: i64 = 1_767_225_600;
const CANARY: &str = "fixture-context-continuation-canary-wp07";

fn open_orch(path: &Path, clock: &FixedClock) -> Orchestrator {
    Orchestrator::open(path, clock, &mut DeterministicRandom::new(7)).expect("open orchestrator")
}

fn create_task(orch: &mut Orchestrator, clock: &FixedClock, task: &str) {
    orch.database_mut()
        .create_task(PROJECT, task, clock, &Redactor::empty())
        .expect("create task");
}

fn error_label<T>(result: Result<T, OrchestratorError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected refusal"),
        Err(error) => error.label(),
    }
}

fn storage_label<T>(result: Result<T, StorageError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected storage refusal"),
        Err(StorageError::Context(reason)) => reason,
        Err(StorageError::InvalidInput(_)) => "invalid_input",
        Err(_) => "other",
    }
}

fn storage_reason<T>(result: Result<T, StorageError>) -> String {
    match result {
        Ok(_) => panic!("expected storage refusal"),
        Err(StorageError::Context(reason)) => reason.to_string(),
        Err(StorageError::InvalidInput(reason)) => reason,
        Err(_) => "other".to_string(),
    }
}

fn dump_query(conn: &Connection, sql: &str) -> Vec<String> {
    let mut stmt = conn.prepare(sql).unwrap();
    let rows = stmt.query_map([], |row| row.get::<_, String>(0)).unwrap();
    rows.collect::<Result<Vec<_>, _>>().unwrap()
}

fn db_contains(path: &Path, needle: &str) -> bool {
    for candidate in [
        path.to_path_buf(),
        PathBuf::from(format!("{}-wal", path.display())),
    ] {
        if let Ok(bytes) = std::fs::read(&candidate)
            && bytes
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
        {
            return true;
        }
    }
    false
}

/// Pauses a queued task with a minimal checkpoint and returns
/// `(latest_checkpoint_version, task_version_after_pause)`.
fn pause_with_checkpoint(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    redactor: &dyn PayloadRedactor,
    task: &str,
) -> (u32, u32) {
    let version = orch
        .database()
        .get_task(PROJECT, task)
        .expect("task")
        .version;
    orch.pause(
        PROJECT,
        task,
        version,
        &CheckpointDraft::minimal(1, "context handover goal", "continue on target"),
        clock,
        redactor,
    )
    .expect("pause");
    let checkpoint = orch
        .database()
        .latest_checkpoint_version(PROJECT, task)
        .expect("checkpoint")
        .expect("latest checkpoint");
    let after = orch.database().get_task(PROJECT, task).expect("task");
    (checkpoint.version, after.version)
}

fn replay_len(orch: &Orchestrator, task: &str) -> usize {
    match orch.database().replay(PROJECT, task, None).expect("replay") {
        ReplayOutcome::Events(page) => page.events.len(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

struct EntryFailingRedactor;

impl PayloadRedactor for EntryFailingRedactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        if value
            .as_str()
            .is_some_and(|text| text.contains("semantic probe"))
        {
            return Err(RedactionError::Failed);
        }
        Ok(value.clone())
    }
}

struct KindChangeRedactor;

impl PayloadRedactor for KindChangeRedactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        if value.as_str() == Some("objective") {
            return Ok(Value::String("project_rule".to_string()));
        }
        Ok(value.clone())
    }
}

struct ExpandRedactor;

impl PayloadRedactor for ExpandRedactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        if let Some(text) = value.as_str()
            && text.contains("expand-me")
        {
            return Ok(Value::String(format!("{text}{}", "y".repeat(600))));
        }
        Ok(value.clone())
    }
}

struct TwiceRedactor;

impl PayloadRedactor for TwiceRedactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        if let Some(text) = value.as_str()
            && text.contains("twice-me")
        {
            return Ok(Value::String(format!("{text}!")));
        }
        Ok(value.clone())
    }
}

#[test]
fn context_handover_schema_fails_closed_on_legacy_and_partial_schemas() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("legacy.sqlite");
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 17) {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    raw.execute_batch(
        "INSERT INTO tasks (task_id, project_id, status, step, version, wait_reason, updated_at, resume_policy, attempt, lease_epoch)
         VALUES ('legacy-task', 'project', 'queued', 0, 1, NULL, 100, 'auto', 1, 0);",
    )
    .unwrap();
    drop(raw);

    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut legacy =
        Orchestrator::from_database(impkeeper_storage::Database::open(&db_path).unwrap());
    assert_eq!(legacy.database().schema_version().unwrap(), 17);
    let empty_entries: [ContextEntryDraft<'_>; 0] = [];
    let legacy_draft = ContextHandoverDraft {
        project_id: PROJECT,
        task_id: "legacy-task",
        expected_task_version: 1,
        kind: "provider_change",
        source_provider: "openai",
        source_model: "source-model",
        target_provider: "anthropic",
        target_model: "target-model",
        source_session: "session-a",
        target_session: "session-a",
        checkpoint_version: 1,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: "switch provider",
        rotation_reason: RotationReason::ProviderChange,
        resource: RotationResource {
            tokens_before: 100,
            tokens_after: 40,
        },
        authority_entries: &empty_entries,
        semantic_entries: &empty_entries,
        loss_notes: &[],
    };
    assert_eq!(
        error_label(legacy.context_handover_task(legacy_draft, &clock, &redactor)),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(legacy.context_continuation(
            PROJECT,
            "legacy-task",
            "anthropic",
            "target-model",
            Some(100_000)
        )),
        CONTEXT_ENGINE_SCHEMA_REASON
    );

    let applied = legacy.database_mut().migrate(&clock).unwrap();
    assert_eq!(applied.len(), 33);
    assert_eq!(applied[0].name, "0018_context_engine");
    assert_eq!(applied[1].name, "0019_context_profiles");
    assert_eq!(applied[2].name, "0020_context_inspector_cache");
    assert_eq!(applied[3].name, "0021_project_knowledge");
    assert_eq!(applied[4].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[5].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[6].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[7].name, "0025_knowledge_telemetry");
    assert_eq!(applied[8].name, "0026_extensions");
    assert_eq!(applied[10].name, "0028_extension_workers");
    assert_eq!(applied[11].version, 29);
    assert_eq!(applied[11].name, "0029_extension_hooks_workflows");
    assert_eq!(legacy.database().schema_version().unwrap(), 50);
    assert_eq!(
        legacy
            .database()
            .get_task(PROJECT, "legacy-task")
            .unwrap()
            .status,
        TaskStatus::Queued
    );
    assert!(
        legacy
            .list_context_rotations(PROJECT, "legacy-task")
            .unwrap()
            .is_empty()
    );
    assert!(
        legacy
            .list_handovers(PROJECT, "legacy-task")
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        legacy.context_snapshot(PROJECT, "legacy-task", 1).unwrap(),
        None
    );
    assert_eq!(
        error_label(legacy.context_continuation(
            PROJECT,
            "legacy-task",
            "anthropic",
            "target-model",
            Some(100_000)
        )),
        "context_continuation_missing"
    );

    // A partially present context schema fails closed as well.
    let partial_path = dir.path().join("partial.sqlite");
    let partial = impkeeper_storage::Database::open_migrated(
        &partial_path,
        &clock,
        &mut DeterministicRandom::new(8),
    )
    .unwrap();
    let raw = Connection::open(&partial_path).unwrap();
    raw.execute_batch("DROP TABLE context_rotations").unwrap();
    drop(raw);
    assert_eq!(
        storage_label(partial.context_continuation(
            PROJECT,
            "legacy-task",
            "anthropic",
            "target-model",
            Some(100_000)
        )),
        CONTEXT_ENGINE_SCHEMA_REASON
    );

    // Missing handover tables fail closed with session_handover_schema before
    // the context schema is consulted.
    let handover_partial_path = dir.path().join("handover-partial.sqlite");
    let mut handover_partial = impkeeper_storage::Database::open_migrated(
        &handover_partial_path,
        &clock,
        &mut DeterministicRandom::new(9),
    )
    .unwrap();
    let raw = Connection::open(&handover_partial_path).unwrap();
    raw.execute_batch("DROP TABLE task_handovers").unwrap();
    drop(raw);
    assert_eq!(
        storage_reason(handover_partial.context_continuation(
            PROJECT,
            "legacy-task",
            "anthropic",
            "target-model",
            Some(100_000)
        )),
        "session_handover_schema"
    );
    assert_eq!(
        storage_reason(handover_partial.context_handover_task(
            ContextHandoverDraft {
                project_id: PROJECT,
                task_id: "legacy-task",
                expected_task_version: 1,
                ..legacy_draft
            },
            &clock,
            &redactor
        )),
        "session_handover_schema"
    );

    // A schema-12 database lacks both schemas; the handover schema error has
    // precedence over the context schema error for both new calls.
    let schema12_path = dir.path().join("schema12.sqlite");
    let raw = Connection::open(&schema12_path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 12) {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    drop(raw);
    let schema12 = impkeeper_storage::Database::open(&schema12_path).unwrap();
    assert_eq!(schema12.schema_version().unwrap(), 12);
    assert_eq!(
        storage_reason(schema12.context_continuation(
            PROJECT,
            "legacy-task",
            "anthropic",
            "target-model",
            Some(100_000)
        )),
        "session_handover_schema"
    );
    let mut schema12_orch = Orchestrator::from_database(schema12);
    assert_eq!(
        error_label(schema12_orch.context_handover_task(
            ContextHandoverDraft {
                project_id: PROJECT,
                task_id: "legacy-task",
                expected_task_version: 1,
                ..legacy_draft
            },
            &clock,
            &redactor
        )),
        "invalid_input"
    );
}

#[test]
fn context_handover_builds_authoritative_snapshot_and_refuses_authority_override() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("continuation.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::new([CANARY]).unwrap();
    let empty = Redactor::empty();
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, &clock, "task-a");

    let payload = json!({"action": "fixture-effect"});
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "task-a",
                idem_key: "idem-a",
                effect_id: "effect-a",
                payload: &payload,
            },
            &clock,
            &empty,
        )
        .unwrap();
    orch.database_mut()
        .mark_dispatched("idem-a", &clock, &empty)
        .unwrap();
    let (checkpoint_version, task_version) =
        pause_with_checkpoint(&mut orch, &clock, &empty, "task-a");
    let raw = Connection::open(&db_path).unwrap();
    raw.execute(
        "INSERT INTO loop_stops (project_id, task_id, attempt, ordinal, trigger, created_at)
         VALUES (?1, ?2, 1, 1, 'repeated_failure', ?3)",
        rusqlite::params![PROJECT, "task-a", NOW],
    )
    .unwrap();
    drop(raw);

    let objective_content = format!("finish fixture safely {CANARY}");
    let authority_entries = [ContextEntryDraft {
        kind: "objective",
        content: &objective_content,
    }];
    let semantic_entries = [ContextEntryDraft {
        kind: "semantic.summary",
        content: "semantic summary",
    }];
    let loss_note = format!("lossy-provider-chunk {CANARY}");
    let loss_notes = [loss_note.as_str()];
    let note = format!("provider switch {CANARY}");
    let resource = RotationResource {
        tokens_before: 900,
        tokens_after: 300,
    };
    let draft = ContextHandoverDraft {
        project_id: PROJECT,
        task_id: "task-a",
        expected_task_version: task_version,
        kind: "provider_change",
        source_provider: "openai",
        source_model: "source-model",
        target_provider: "anthropic",
        target_model: "target-model",
        source_session: "session-a",
        target_session: "session-a",
        checkpoint_version,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: &note,
        rotation_reason: RotationReason::ProviderChange,
        resource,
        authority_entries: &authority_entries,
        semantic_entries: &semantic_entries,
        loss_notes: &loss_notes,
    };

    let bad_semantic = [ContextEntryDraft {
        kind: "objective",
        content: "model authority claim",
    }];
    let bad_authority = [ContextEntryDraft {
        kind: "task_status",
        content: "forged state",
    }];
    let duplicate_semantic = [
        ContextEntryDraft {
            kind: "semantic.summary",
            content: "first",
        },
        ContextEntryDraft {
            kind: "semantic.summary",
            content: "second",
        },
    ];
    let refused = [
        error_label(orch.context_handover_task(
            ContextHandoverDraft {
                semantic_entries: &bad_semantic,
                ..draft
            },
            &clock,
            &redactor,
        )),
        error_label(orch.context_handover_task(
            ContextHandoverDraft {
                authority_entries: &bad_authority,
                ..draft
            },
            &clock,
            &redactor,
        )),
        error_label(orch.context_handover_task(
            ContextHandoverDraft {
                semantic_entries: &duplicate_semantic,
                ..draft
            },
            &clock,
            &redactor,
        )),
    ];
    assert_eq!(
        refused,
        [
            "context_handover_authority",
            "context_handover_authority",
            "context_handover_authority"
        ]
    );

    // 2 builder entries + 15 semantic entries exceed the 16-entry bound.
    let overflow_entries: Vec<ContextEntryDraft<'_>> = (0..15)
        .map(|index| {
            let kind: &'static str = Box::leak(format!("semantic.item{index:02}").into_boxed_str());
            ContextEntryDraft { kind, content: "x" }
        })
        .collect();
    assert_eq!(
        error_label(orch.context_handover_task(
            ContextHandoverDraft {
                semantic_entries: &overflow_entries,
                ..draft
            },
            &clock,
            &redactor,
        )),
        "handover_context"
    );
    let task_after_refusals = orch.database().get_task(PROJECT, "task-a").unwrap();
    assert_eq!(task_after_refusals.version, task_version);
    assert_eq!(task_after_refusals.status, TaskStatus::Paused);
    assert_eq!(orch.context_snapshot(PROJECT, "task-a", 1).unwrap(), None);
    assert!(
        orch.list_context_rotations(PROJECT, "task-a")
            .unwrap()
            .is_empty()
    );
    assert!(orch.list_handovers(PROJECT, "task-a").unwrap().is_empty());
    assert_eq!(
        orch.database()
            .list_attempts(PROJECT, "task-a")
            .unwrap()
            .len(),
        1
    );

    let outcome = orch
        .context_handover_task(draft, &clock, &redactor)
        .unwrap();
    let kinds: Vec<&str> = outcome
        .snapshot
        .entries
        .iter()
        .map(|entry| entry.kind.as_str())
        .collect();
    assert_eq!(
        kinds,
        [
            "task_status",
            "checkpoint",
            "objective",
            "uncertain_effect",
            "loop_stop",
            "semantic.summary"
        ]
    );
    assert_eq!(
        outcome.snapshot.entries[0].content,
        format!("status=paused;attempt=1;step=1;version={task_version}")
    );
    assert_eq!(
        outcome.snapshot.entries[1].content,
        format!("version={checkpoint_version};step=1")
    );
    assert!(outcome.snapshot.entries[2].content.contains("[REDACTED]"));
    assert!(!outcome.snapshot.entries[2].content.contains(CANARY));
    assert_eq!(
        outcome.snapshot.entries[3].content,
        "idem=idem-a;effect=effect-a;state=dispatched"
    );
    assert_eq!(
        outcome.snapshot.entries[4].content,
        "ordinal=1;attempt=1;trigger=repeated_failure"
    );
    assert_eq!(outcome.snapshot.version, 1);
    assert_eq!(outcome.rotation.rotation_seq, 1);
    assert_eq!(outcome.rotation.reason, RotationReason::ProviderChange);
    assert_eq!(outcome.rotation.compression_requests, 0);
    assert_eq!(outcome.handover.context_version, 1);
    assert_eq!(outcome.handover.checkpoint_version, checkpoint_version);
    assert_eq!(outcome.handover.kind, HandoverKind::ProviderChange);
    assert_eq!(outcome.task.status, TaskStatus::Queued);
    assert_eq!(outcome.task.version, task_version + 1);
    assert_eq!(outcome.attempt.mode, AttemptMode::Handover);
    let settings = outcome.attempt.settings.as_object().unwrap();
    assert_eq!(settings.len(), 3);
    assert_eq!(settings["handover_seq"], json!(1));
    assert_eq!(settings["checkpoint_version"], json!(checkpoint_version));
    assert_eq!(settings["context_version"], json!(1));
    assert_eq!(
        outcome.protected_context_floor,
        protected_context_floor(&outcome.snapshot.entries)
    );
    assert_eq!(
        orch.context_snapshot(PROJECT, "task-a", 1).unwrap(),
        Some(outcome.snapshot.clone())
    );
    assert!(outcome.snapshot.loss_notes[0].contains("[REDACTED]"));
    assert!(!outcome.snapshot.loss_notes[0].contains(CANARY));
    assert_eq!(
        orch.compression_request_state(PROJECT, "task-a").unwrap(),
        0
    );

    let page = match orch.database().replay(PROJECT, "task-a", None).unwrap() {
        ReplayOutcome::Events(page) => page,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    let tail = &page.events[page.events.len() - 3..];
    assert_eq!(tail[0].event_type, EventType::ContextRotated);
    assert_eq!(tail[1].event_type, EventType::TaskHandoverRecorded);
    assert_eq!(tail[2].event_type, EventType::TaskStatusChanged);
    assert!(
        tail.iter()
            .all(|event| event.state_version == task_version + 1)
    );
    assert_eq!(tail[0].payload["reason"], "provider_change");
    assert_eq!(tail[1].payload["attempt"], 2);
    assert_eq!(tail[2].payload["reason"], "handover_scheduled");
    assert_eq!(tail[2].payload["from"], "paused");

    let serialized = serde_json::to_string(&outcome).unwrap();
    assert!(!serialized.contains(CANARY));
    assert!(!db_contains(&db_path, CANARY));
}

#[test]
fn context_handover_kinds_reasons_and_atomic_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("rollback.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&db_path, &clock);
    let empty_entries: [ContextEntryDraft<'_>; 0] = [];

    create_task(&mut orch, &clock, "task-session");
    let (session_checkpoint, session_version) =
        pause_with_checkpoint(&mut orch, &clock, &redactor, "task-session");
    let session_draft = ContextHandoverDraft {
        project_id: PROJECT,
        task_id: "task-session",
        expected_task_version: session_version,
        kind: "session_rotation",
        source_provider: "openai",
        source_model: "model-a",
        target_provider: "openai",
        target_model: "model-a",
        source_session: "session-a",
        target_session: "session-b",
        checkpoint_version: session_checkpoint,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: "rotate view",
        rotation_reason: RotationReason::ShiftInWork,
        resource: RotationResource {
            tokens_before: 700,
            tokens_after: 200,
        },
        authority_entries: &empty_entries,
        semantic_entries: &empty_entries,
        loss_notes: &[],
    };
    assert_eq!(
        error_label(orch.context_handover_task(
            ContextHandoverDraft {
                rotation_reason: RotationReason::ProviderChange,
                ..session_draft
            },
            &clock,
            &redactor,
        )),
        "context_handover_rotation"
    );
    let session_outcome = orch
        .context_handover_task(session_draft, &clock, &redactor)
        .unwrap();
    assert_eq!(session_outcome.handover.kind, HandoverKind::SessionRotation);
    assert_eq!(session_outcome.rotation.reason, RotationReason::ShiftInWork);

    create_task(&mut orch, &clock, "task-failover");
    let (failover_checkpoint, failover_version) =
        pause_with_checkpoint(&mut orch, &clock, &redactor, "task-failover");
    let failover_draft = ContextHandoverDraft {
        project_id: PROJECT,
        task_id: "task-failover",
        expected_task_version: failover_version,
        kind: "failover",
        source_provider: "openai",
        source_model: "model-a",
        target_provider: "deepseek",
        target_model: "model-b",
        source_session: "session-a",
        target_session: "session-a",
        checkpoint_version: failover_checkpoint,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: "failover route",
        rotation_reason: RotationReason::Manual,
        resource: RotationResource {
            tokens_before: 500,
            tokens_after: 250,
        },
        authority_entries: &empty_entries,
        semantic_entries: &empty_entries,
        loss_notes: &[],
    };
    assert_eq!(
        error_label(orch.context_handover_task(failover_draft, &clock, &redactor)),
        "context_handover_rotation"
    );
    let failover_outcome = orch
        .context_handover_task(
            ContextHandoverDraft {
                rotation_reason: RotationReason::ProviderChange,
                ..failover_draft
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(failover_outcome.handover.kind, HandoverKind::Failover);
    assert_eq!(
        failover_outcome.rotation.reason,
        RotationReason::ProviderChange
    );

    // Late SQLite failure rolls back snapshot, rotation, counter, attempt,
    // task transition and events written before the failing handover insert.
    create_task(&mut orch, &clock, "task-rollback");
    let (rollback_checkpoint, rollback_version) =
        pause_with_checkpoint(&mut orch, &clock, &redactor, "task-rollback");
    for _ in 0..2 {
        let _ = orch
            .request_semantic_compression(
                impkeeper_orchestrator::CompressionRequestDraft {
                    project_id: PROJECT,
                    task_id: "task-rollback",
                    model: "fixture-model",
                    action: "fixture-action",
                    resource: RotationResource {
                        tokens_before: 500,
                        tokens_after: 400,
                    },
                },
                &clock,
                &redactor,
            )
            .unwrap();
    }
    assert_eq!(
        orch.compression_request_state(PROJECT, "task-rollback")
            .unwrap(),
        2
    );
    let task_before = orch.database().get_task(PROJECT, "task-rollback").unwrap();
    let attempts_before = orch
        .database()
        .list_attempts(PROJECT, "task-rollback")
        .unwrap();
    let events_before = replay_len(&orch, "task-rollback");
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER fail_handover BEFORE INSERT ON task_handovers
         BEGIN SELECT RAISE(ABORT, 'late_failure'); END;",
    )
    .unwrap();
    drop(raw);
    let rollback_draft = ContextHandoverDraft {
        project_id: PROJECT,
        task_id: "task-rollback",
        expected_task_version: rollback_version,
        kind: "provider_change",
        source_provider: "openai",
        source_model: "model-a",
        target_provider: "anthropic",
        target_model: "model-b",
        source_session: "session-a",
        target_session: "session-a",
        checkpoint_version: rollback_checkpoint,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: "must roll back",
        rotation_reason: RotationReason::ProviderChange,
        resource: RotationResource {
            tokens_before: 600,
            tokens_after: 300,
        },
        authority_entries: &empty_entries,
        semantic_entries: &empty_entries,
        loss_notes: &[],
    };
    assert!(
        orch.context_handover_task(rollback_draft, &clock, &redactor)
            .is_err()
    );
    let task_after = orch.database().get_task(PROJECT, "task-rollback").unwrap();
    assert_eq!(task_after.version, task_before.version);
    assert_eq!(task_after.status, TaskStatus::Paused);
    assert_eq!(
        orch.context_snapshot(PROJECT, "task-rollback", 1).unwrap(),
        None
    );
    assert!(
        orch.list_context_rotations(PROJECT, "task-rollback")
            .unwrap()
            .is_empty()
    );
    assert!(
        orch.list_handovers(PROJECT, "task-rollback")
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        orch.compression_request_state(PROJECT, "task-rollback")
            .unwrap(),
        2
    );
    assert_eq!(
        orch.database()
            .list_attempts(PROJECT, "task-rollback")
            .unwrap(),
        attempts_before
    );
    assert_eq!(replay_len(&orch, "task-rollback"), events_before);

    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch("DROP TRIGGER fail_handover").unwrap();
    drop(raw);
    let outcome = orch
        .context_handover_task(rollback_draft, &clock, &redactor)
        .unwrap();
    assert_eq!(outcome.snapshot.version, 1);
    assert_eq!(outcome.rotation.compression_requests, 2);
    assert_eq!(
        orch.compression_request_state(PROJECT, "task-rollback")
            .unwrap(),
        0
    );
    assert_eq!(replay_len(&orch, "task-rollback"), events_before + 3);
}

#[test]
fn context_handover_preserves_records_and_stores_only_references() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("preserve.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, &clock, "task-p");

    let payload = json!({"action": "fixture-effect"});
    for (idem, mark) in [("idem-prepared", false), ("idem-dispatched", true)] {
        orch.database_mut()
            .prepare_effect(
                &NewEffect {
                    project_id: PROJECT,
                    task_id: "task-p",
                    idem_key: idem,
                    effect_id: format!("effect-{idem}").as_str(),
                    payload: &payload,
                },
                &clock,
                &redactor,
            )
            .unwrap();
        if mark {
            orch.database_mut()
                .mark_dispatched(idem, &clock, &redactor)
                .unwrap();
        }
    }
    let (checkpoint_version, task_version) =
        pause_with_checkpoint(&mut orch, &clock, &redactor, "task-p");
    let checkpoints_before = orch
        .database()
        .list_checkpoint_history(PROJECT, "task-p")
        .unwrap();
    let prepared_before = orch.database().get_journal("idem-prepared").unwrap();
    let dispatched_before = orch.database().get_journal("idem-dispatched").unwrap();
    let events_before = replay_len(&orch, "task-p");
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(&format!(
        "INSERT INTO task_delegations
            (task_id, slot, project_id, attempt, task_version, lease_epoch, lease_owner,
             required, state, started_at, finished_at)
         VALUES ('task-p', 'slot-1', 'project', 1, {task_version}, 0, 'worker', 1, 'verified', {NOW}, {NOW});
         INSERT INTO delegation_receipts (project_id, task_id, slot, criterion_index, evidence_id)
         VALUES ('project', 'task-p', 'slot-1', 0, 7);
         INSERT INTO checkpoint_delegation_links (project_id, task_id, checkpoint_version, slot)
         VALUES ('project', 'task-p', {checkpoint_version}, 'slot-1');
         INSERT INTO write_candidates
            (project_id, task_id, attempt, candidate, write_target, base_revision, writer_id,
             intended_scope, artifact_reference, integrity, evidence_id, verified, merge_ready, created_at)
         VALUES ('project', 'task-p', 1, 'cand-a', 'src/lib.rs', 'base-1', 'writer-1', 'scope',
                 'artifact-1', 'sha256-1', 7, 1, 1, {NOW});
         INSERT INTO write_conflicts
            (project_id, task_id, attempt, write_target, base_revision, state, created_at)
         VALUES ('project', 'task-p', 1, 'src/lib.rs', 'base-1', 'open', {NOW});
         INSERT INTO step_outcomes
            (project_id, task_id, attempt, seq, kind, fingerprint, step, recorded_at)
         VALUES ('project', 'task-p', 1, 1, 'failure', 'fingerprint-1', 1, {NOW});
         INSERT INTO loop_stops (project_id, task_id, attempt, ordinal, trigger, created_at)
         VALUES ('project', 'task-p', 1, 1, 'repeated_failure', {NOW});
         INSERT INTO loop_strategy_changes
            (project_id, task_id, attempt, version, strategy, note, recorded_at)
         VALUES ('project', 'task-p', 1, 1, 'strategy-v2', 'recorded note', {NOW});"
    ))
    .unwrap();
    let queries = [
        "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
        "SELECT task_id || '|' || slot || '|' || project_id || '|' || attempt || '|' || task_version || '|' || lease_epoch || '|' || lease_owner || '|' || required || '|' || state || '|' || started_at || '|' || IFNULL(finished_at, 'NULL') FROM task_delegations ORDER BY task_id, slot",
        "SELECT project_id || '|' || task_id || '|' || slot || '|' || criterion_index || '|' || evidence_id FROM delegation_receipts ORDER BY project_id, task_id, slot, criterion_index",
        "SELECT project_id || '|' || task_id || '|' || checkpoint_version || '|' || slot FROM checkpoint_delegation_links ORDER BY project_id, task_id, checkpoint_version, slot",
        "SELECT project_id || '|' || task_id || '|' || candidate || '|' || write_target || '|' || integrity || '|' || verified FROM write_candidates ORDER BY project_id, task_id, candidate",
        "SELECT project_id || '|' || task_id || '|' || write_target || '|' || base_revision || '|' || state || '|' || IFNULL(resolved_by, 'NULL') FROM write_conflicts ORDER BY project_id, task_id, write_target, base_revision",
        "SELECT project_id || '|' || task_id || '|' || attempt || '|' || seq || '|' || kind || '|' || fingerprint || '|' || step FROM step_outcomes ORDER BY project_id, task_id, seq",
        "SELECT project_id || '|' || task_id || '|' || attempt || '|' || ordinal || '|' || trigger FROM loop_stops ORDER BY project_id, task_id, ordinal",
        "SELECT project_id || '|' || task_id || '|' || attempt || '|' || version || '|' || strategy || '|' || note FROM loop_strategy_changes ORDER BY project_id, task_id, attempt, version",
    ];
    let dumps_before: Vec<Vec<String>> = queries
        .iter()
        .map(|query| dump_query(&raw, query))
        .collect();
    assert_eq!(dumps_before.len(), queries.len());
    assert!(!dumps_before[1].is_empty());
    assert!(!dumps_before[2].is_empty());
    assert!(!dumps_before[3].is_empty());
    assert!(!dumps_before[4].is_empty());
    assert!(!dumps_before[5].is_empty());
    assert!(!dumps_before[6].is_empty());
    assert!(!dumps_before[7].is_empty());
    assert!(!dumps_before[8].is_empty());
    drop(raw);
    let empty_entries: [ContextEntryDraft<'_>; 0] = [];
    let outcome = orch
        .context_handover_task(
            ContextHandoverDraft {
                project_id: PROJECT,
                task_id: "task-p",
                expected_task_version: task_version,
                kind: "provider_change",
                source_provider: "openai",
                source_model: "model-a",
                target_provider: "anthropic",
                target_model: "model-b",
                source_session: "host-session-a",
                target_session: "host-session-a",
                checkpoint_version,
                target_context_tokens: Some(100_000),
                actor: "owner",
                note: "switch provider",
                rotation_reason: RotationReason::ProviderChange,
                resource: RotationResource {
                    tokens_before: 400,
                    tokens_after: 200,
                },
                authority_entries: &empty_entries,
                semantic_entries: &empty_entries,
                loss_notes: &[],
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(
        orch.database()
            .list_checkpoint_history(PROJECT, "task-p")
            .unwrap(),
        checkpoints_before
    );
    assert_eq!(
        orch.database().get_journal("idem-prepared").unwrap(),
        prepared_before
    );
    assert_eq!(
        orch.database().get_journal("idem-dispatched").unwrap(),
        dispatched_before
    );
    assert_eq!(replay_len(&orch, "task-p"), events_before + 3);
    let raw = Connection::open(&db_path).unwrap();
    let dumps_after: Vec<Vec<String>> = queries
        .iter()
        .map(|query| dump_query(&raw, query))
        .collect();
    assert_eq!(dumps_after, dumps_before);
    drop(raw);
    assert_eq!(outcome.task.task_id, "task-p");
    assert_eq!(outcome.task.project_id, PROJECT);
    let settings = outcome.attempt.settings.as_object().unwrap();
    assert_eq!(
        settings.keys().map(String::as_str).collect::<Vec<_>>(),
        ["checkpoint_version", "context_version", "handover_seq"]
    );
    let serialized = serde_json::to_string(&outcome).unwrap();
    for forbidden in [
        "session_id",
        "cache_key",
        "reasoning_handle",
        "provider_cache",
    ] {
        assert!(!serialized.contains(forbidden), "{forbidden}");
    }
    let stored = orch
        .context_snapshot(PROJECT, "task-p", outcome.snapshot.version)
        .unwrap()
        .unwrap();
    assert_eq!(stored, outcome.snapshot);
    assert_eq!(
        orch.context_continuation(OTHER, "task-p", "anthropic", "model-b", Some(100_000))
            .unwrap_err()
            .label(),
        "project_mismatch"
    );
}

#[test]
fn context_continuation_labels_floor_loss_notes_and_tamper() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("continuation-read.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::new([CANARY]).unwrap();
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, &clock, "task-c");

    let initial = orch
        .context_continuation(
            PROJECT,
            "task-c",
            "anthropic",
            "target-model",
            Some(100_000),
        )
        .unwrap_err();
    assert_eq!(initial.label(), "context_continuation_missing");

    let (checkpoint_version, task_version) =
        pause_with_checkpoint(&mut orch, &clock, &Redactor::empty(), "task-c");
    let objective_content = format!("objective {CANARY}");
    let authority_entries = [ContextEntryDraft {
        kind: "objective",
        content: &objective_content,
    }];
    let semantic_entries = [ContextEntryDraft {
        kind: "semantic.plan",
        content: "semantic plan",
    }];
    let loss_note = format!("lossy-provider-chunk {CANARY}");
    let loss_notes = [loss_note.as_str()];
    let note = format!("switch note {CANARY}");
    let draft = ContextHandoverDraft {
        project_id: PROJECT,
        task_id: "task-c",
        expected_task_version: task_version,
        kind: "provider_change",
        source_provider: "openai",
        source_model: "source-model",
        target_provider: "anthropic",
        target_model: "target-model",
        source_session: "session-a",
        target_session: "session-a",
        checkpoint_version,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: &note,
        rotation_reason: RotationReason::ProviderChange,
        resource: RotationResource {
            tokens_before: 800,
            tokens_after: 350,
        },
        authority_entries: &authority_entries,
        semantic_entries: &semantic_entries,
        loss_notes: &loss_notes,
    };
    let outcome = orch
        .context_handover_task(draft, &clock, &redactor)
        .unwrap();
    let floor = outcome.protected_context_floor;
    let task_after_handover = orch.database().get_task(PROJECT, "task-c").unwrap();
    let events_before_continuation = replay_len(&orch, "task-c");
    let rotations_before_continuation = orch.list_context_rotations(PROJECT, "task-c").unwrap();
    let handovers_before_continuation = orch.list_handovers(PROJECT, "task-c").unwrap();
    let attempts_before_continuation = orch.database().list_attempts(PROJECT, "task-c").unwrap();

    let continuation = orch
        .context_continuation(PROJECT, "task-c", "anthropic", "target-model", Some(floor))
        .unwrap();
    assert_eq!(continuation.handover_seq, outcome.handover.handover_seq);
    assert_eq!(continuation.kind, HandoverKind::ProviderChange);
    assert_eq!(continuation.target_provider, "anthropic");
    assert_eq!(continuation.target_model, "target-model");
    assert_eq!(continuation.checkpoint_version, checkpoint_version);
    assert_eq!(continuation.context_version, 1);
    assert_eq!(continuation.protected_context_floor, floor);
    assert_eq!(continuation.entries, outcome.snapshot.entries);
    assert_eq!(continuation.loss_notes, outcome.snapshot.loss_notes);
    assert_eq!(continuation.loss_notes.len(), 1);
    assert!(continuation.loss_notes[0].contains("lossy-provider-chunk"));
    assert!(continuation.loss_notes[0].contains("[REDACTED]"));
    assert!(!continuation.loss_notes[0].contains(CANARY));
    assert!(
        continuation
            .entries
            .iter()
            .all(|entry| !entry.content.contains("lossy-provider-chunk"))
    );

    assert_eq!(
        error_label(orch.context_continuation(
            PROJECT,
            "task-c",
            "anthropic",
            "target-model",
            Some(floor - 1)
        )),
        "handover_context_too_small"
    );
    assert_eq!(
        error_label(orch.context_continuation(
            PROJECT,
            "task-c",
            "anthropic",
            "target-model",
            None
        )),
        "handover_context_too_small"
    );
    assert_eq!(
        error_label(orch.context_continuation(
            PROJECT,
            "task-c",
            "openai",
            "source-model",
            Some(floor)
        )),
        "context_continuation_route"
    );
    assert_eq!(
        error_label(orch.context_continuation(
            PROJECT,
            "task-c",
            "bad route",
            "target-model",
            Some(floor)
        )),
        "context_continuation_route"
    );
    assert_eq!(
        orch.database().get_task(PROJECT, "task-c").unwrap(),
        task_after_handover
    );
    assert_eq!(replay_len(&orch, "task-c"), events_before_continuation);
    assert_eq!(
        orch.list_context_rotations(PROJECT, "task-c").unwrap(),
        rotations_before_continuation
    );
    assert_eq!(
        orch.list_handovers(PROJECT, "task-c").unwrap(),
        handovers_before_continuation
    );
    assert_eq!(
        orch.database().list_attempts(PROJECT, "task-c").unwrap(),
        attempts_before_continuation
    );

    // Tampered attempt references fail closed until restored.
    let original_settings = serde_json::to_string(&outcome.attempt.settings).unwrap();
    let raw = Connection::open(&db_path).unwrap();
    raw.execute(
        "UPDATE task_attempts SET settings_json = '{}' WHERE task_id = ?1 AND attempt_number = 2",
        rusqlite::params!["task-c"],
    )
    .unwrap();
    drop(raw);
    assert_eq!(
        error_label(orch.context_continuation(
            PROJECT,
            "task-c",
            "anthropic",
            "target-model",
            Some(floor)
        )),
        "context_continuation_attempt"
    );
    let raw = Connection::open(&db_path).unwrap();
    raw.execute(
        "UPDATE task_attempts SET settings_json = ?1 WHERE task_id = ?2 AND attempt_number = 2",
        rusqlite::params![original_settings, "task-c"],
    )
    .unwrap();
    raw.execute(
        "UPDATE task_attempts SET mode = 'initial', handover_seq = NULL WHERE task_id = ?1 AND attempt_number = 2",
        rusqlite::params!["task-c"],
    )
    .unwrap();
    drop(raw);
    assert_eq!(
        error_label(orch.context_continuation(
            PROJECT,
            "task-c",
            "anthropic",
            "target-model",
            Some(floor)
        )),
        "context_continuation_attempt"
    );

    // A failing entry redactor fails closed before any write.
    create_task(&mut orch, &clock, "task-fail");
    let (fail_checkpoint, fail_version) =
        pause_with_checkpoint(&mut orch, &clock, &Redactor::empty(), "task-fail");
    let probe_entries = [ContextEntryDraft {
        kind: "semantic.probe",
        content: "semantic probe content",
    }];
    let empty_entries: [ContextEntryDraft<'_>; 0] = [];
    let fail_draft = ContextHandoverDraft {
        project_id: PROJECT,
        task_id: "task-fail",
        expected_task_version: fail_version,
        kind: "provider_change",
        source_provider: "openai",
        source_model: "model-a",
        target_provider: "anthropic",
        target_model: "model-b",
        source_session: "session-a",
        target_session: "session-a",
        checkpoint_version: fail_checkpoint,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: "must fail redaction",
        rotation_reason: RotationReason::ProviderChange,
        resource: RotationResource {
            tokens_before: 300,
            tokens_after: 100,
        },
        authority_entries: &empty_entries,
        semantic_entries: &probe_entries,
        loss_notes: &[],
    };
    assert_eq!(
        error_label(orch.context_handover_task(fail_draft, &clock, &EntryFailingRedactor)),
        "handover_redaction"
    );
    assert_eq!(
        orch.context_snapshot(PROJECT, "task-fail", 1).unwrap(),
        None
    );
    assert!(
        orch.list_context_rotations(PROJECT, "task-fail")
            .unwrap()
            .is_empty()
    );
    assert!(
        orch.list_handovers(PROJECT, "task-fail")
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        orch.database()
            .get_task(PROJECT, "task-fail")
            .unwrap()
            .version,
        fail_version
    );

    // A missing stored snapshot fails closed for continuation.
    create_task(&mut orch, &clock, "task-nosnap");
    let (nosnap_checkpoint, nosnap_version) =
        pause_with_checkpoint(&mut orch, &clock, &Redactor::empty(), "task-nosnap");
    let nosnap_outcome = orch
        .context_handover_task(
            ContextHandoverDraft {
                project_id: PROJECT,
                task_id: "task-nosnap",
                expected_task_version: nosnap_version,
                kind: "provider_change",
                source_provider: "openai",
                source_model: "model-a",
                target_provider: "anthropic",
                target_model: "model-b",
                source_session: "session-a",
                target_session: "session-a",
                checkpoint_version: nosnap_checkpoint,
                target_context_tokens: Some(100_000),
                actor: "owner",
                note: "snapshot removed later",
                rotation_reason: RotationReason::ProviderChange,
                resource: RotationResource {
                    tokens_before: 200,
                    tokens_after: 100,
                },
                authority_entries: &empty_entries,
                semantic_entries: &empty_entries,
                loss_notes: &[],
            },
            &clock,
            &Redactor::empty(),
        )
        .unwrap();
    let raw = Connection::open(&db_path).unwrap();
    raw.execute(
        "DELETE FROM task_context_snapshots WHERE project_id = ?1 AND task_id = 'task-nosnap' AND version = ?2",
        rusqlite::params![PROJECT, nosnap_outcome.snapshot.version],
    )
    .unwrap();
    drop(raw);
    assert_eq!(
        error_label(orch.context_continuation(
            PROJECT,
            "task-nosnap",
            "anthropic",
            "model-b",
            Some(100_000)
        )),
        "handover_context_missing"
    );
    assert!(!db_contains(&db_path, CANARY));
}

#[test]
fn rotation_reason_matrix_matches_contract() {
    let reasons = [
        RotationReason::FourthCompressionRequest,
        RotationReason::PersistentPressure,
        RotationReason::MissedInstructions,
        RotationReason::Rediscovery,
        RotationReason::QualityLoss,
        RotationReason::UnsuitableModel,
        RotationReason::ProviderChange,
        RotationReason::ShiftInWork,
        RotationReason::Manual,
    ];
    for kind in [
        HandoverKind::SessionRotation,
        HandoverKind::ProviderChange,
        HandoverKind::Failover,
    ] {
        for reason in reasons {
            let expected = matches!(
                (kind, reason),
                (
                    HandoverKind::SessionRotation,
                    RotationReason::Manual | RotationReason::ShiftInWork
                ) | (
                    HandoverKind::ProviderChange,
                    RotationReason::ProviderChange | RotationReason::UnsuitableModel
                ) | (HandoverKind::Failover, RotationReason::ProviderChange)
            );
            assert_eq!(
                rotation_reason_allowed(kind, reason),
                expected,
                "{kind:?} {reason:?}"
            );
        }
    }
}

#[test]
fn context_handover_refuses_invalid_shapes_notes_and_redactors() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("labels.sqlite");
    let clock = FixedClock::new(NOW);
    let empty = Redactor::empty();
    let mut orch = open_orch(&db_path, &clock);
    let empty_entries: [ContextEntryDraft<'_>; 0] = [];

    create_task(&mut orch, &clock, "task-refuse");
    let (checkpoint_version, task_version) =
        pause_with_checkpoint(&mut orch, &clock, &empty, "task-refuse");
    let long_note = "n".repeat(257);
    let control_note = "bad\u{0007}note".to_string();
    let long_loss = "l".repeat(257);
    let control_loss = "bad\u{0007}loss".to_string();
    let long_content = "c".repeat(513);
    let many_loss_notes = vec!["loss note"; 17];
    let duplicate_authority = [
        ContextEntryDraft {
            kind: "objective",
            content: "first",
        },
        ContextEntryDraft {
            kind: "objective",
            content: "second",
        },
    ];
    let long_semantic = [ContextEntryDraft {
        kind: "semantic.long",
        content: &long_content,
    }];
    let expand_semantic = [ContextEntryDraft {
        kind: "semantic.expand",
        content: "expand-me content",
    }];
    let twice_semantic = [ContextEntryDraft {
        kind: "semantic.twice",
        content: "twice-me content",
    }];
    let objective_entry = [ContextEntryDraft {
        kind: "objective",
        content: "finish safely",
    }];
    let base = ContextHandoverDraft {
        project_id: PROJECT,
        task_id: "task-refuse",
        expected_task_version: task_version,
        kind: "provider_change",
        source_provider: "openai",
        source_model: "model-a",
        target_provider: "anthropic",
        target_model: "model-b",
        source_session: "session-a",
        target_session: "session-a",
        checkpoint_version,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: "valid note",
        rotation_reason: RotationReason::ProviderChange,
        resource: RotationResource {
            tokens_before: 300,
            tokens_after: 100,
        },
        authority_entries: &empty_entries,
        semantic_entries: &empty_entries,
        loss_notes: &[],
    };
    let refusals = [
        (
            "handover_note",
            error_label(orch.context_handover_task(
                ContextHandoverDraft { note: "", ..base },
                &clock,
                &empty,
            )),
        ),
        (
            "handover_note",
            error_label(orch.context_handover_task(
                ContextHandoverDraft {
                    note: &long_note,
                    ..base
                },
                &clock,
                &empty,
            )),
        ),
        (
            "handover_note",
            error_label(orch.context_handover_task(
                ContextHandoverDraft {
                    note: &control_note,
                    ..base
                },
                &clock,
                &empty,
            )),
        ),
        (
            "handover_context",
            error_label(orch.context_handover_task(
                ContextHandoverDraft {
                    loss_notes: &[long_loss.as_str()],
                    ..base
                },
                &clock,
                &empty,
            )),
        ),
        (
            "handover_context",
            error_label(orch.context_handover_task(
                ContextHandoverDraft {
                    loss_notes: &[control_loss.as_str()],
                    ..base
                },
                &clock,
                &empty,
            )),
        ),
        (
            "handover_context",
            error_label(orch.context_handover_task(
                ContextHandoverDraft {
                    loss_notes: &[""],
                    ..base
                },
                &clock,
                &empty,
            )),
        ),
        (
            "handover_context",
            error_label(orch.context_handover_task(
                ContextHandoverDraft {
                    loss_notes: &many_loss_notes,
                    ..base
                },
                &clock,
                &empty,
            )),
        ),
        (
            "handover_context",
            error_label(orch.context_handover_task(
                ContextHandoverDraft {
                    semantic_entries: &long_semantic,
                    ..base
                },
                &clock,
                &empty,
            )),
        ),
        (
            "context_handover_authority",
            error_label(orch.context_handover_task(
                ContextHandoverDraft {
                    authority_entries: &duplicate_authority,
                    ..base
                },
                &clock,
                &empty,
            )),
        ),
        (
            "handover_redaction",
            error_label(orch.context_handover_task(
                ContextHandoverDraft {
                    authority_entries: &objective_entry,
                    ..base
                },
                &clock,
                &KindChangeRedactor,
            )),
        ),
        (
            "handover_redaction",
            error_label(orch.context_handover_task(
                ContextHandoverDraft {
                    semantic_entries: &expand_semantic,
                    ..base
                },
                &clock,
                &ExpandRedactor,
            )),
        ),
        (
            "handover_redaction",
            error_label(orch.context_handover_task(
                ContextHandoverDraft {
                    note: "expand-me note",
                    ..base
                },
                &clock,
                &ExpandRedactor,
            )),
        ),
        (
            "handover_redaction",
            error_label(orch.context_handover_task(
                ContextHandoverDraft {
                    semantic_entries: &twice_semantic,
                    ..base
                },
                &clock,
                &TwiceRedactor,
            )),
        ),
    ];
    for (expected, actual) in refusals {
        assert_eq!(actual, expected);
    }
    assert_eq!(
        orch.database()
            .get_task(PROJECT, "task-refuse")
            .unwrap()
            .version,
        task_version
    );
    assert_eq!(
        orch.context_snapshot(PROJECT, "task-refuse", 1).unwrap(),
        None
    );
    assert!(
        orch.list_context_rotations(PROJECT, "task-refuse")
            .unwrap()
            .is_empty()
    );
    assert!(
        orch.list_handovers(PROJECT, "task-refuse")
            .unwrap()
            .is_empty()
    );

    // Exact boundaries are accepted: 16 entries, 512-char entry content,
    // 256-char loss note and all five host authority kinds in fixed order.
    create_task(&mut orch, &clock, "task-boundary");
    let (boundary_checkpoint, boundary_version) =
        pause_with_checkpoint(&mut orch, &clock, &empty, "task-boundary");
    let boundary_contents = [
        "objective body",
        "acceptance body",
        "rule body",
        "decision body",
        "approval body",
    ];
    let authority_entries: Vec<ContextEntryDraft<'_>> = HOST_AUTHORITY_KINDS
        .iter()
        .zip(boundary_contents)
        .map(|(kind, content)| ContextEntryDraft { kind, content })
        .collect();
    let max_content = "s".repeat(512);
    let semantic_kinds: Vec<&'static str> = (0..9)
        .map(|index| &*Box::leak(format!("semantic.e{index:02}").into_boxed_str()))
        .collect();
    let semantic_entries: Vec<ContextEntryDraft<'_>> = semantic_kinds
        .iter()
        .enumerate()
        .map(|(index, kind)| ContextEntryDraft {
            kind,
            content: if index == 0 { &max_content } else { "x" },
        })
        .collect();
    let max_loss_note = "l".repeat(256);
    let outcome = orch
        .context_handover_task(
            ContextHandoverDraft {
                project_id: PROJECT,
                task_id: "task-boundary",
                expected_task_version: boundary_version,
                kind: "provider_change",
                source_provider: "openai",
                source_model: "model-a",
                target_provider: "anthropic",
                target_model: "model-b",
                source_session: "session-a",
                target_session: "session-a",
                checkpoint_version: boundary_checkpoint,
                target_context_tokens: Some(100_000),
                actor: "owner",
                note: "boundary note",
                rotation_reason: RotationReason::ProviderChange,
                resource: RotationResource {
                    tokens_before: 400,
                    tokens_after: 200,
                },
                authority_entries: &authority_entries,
                semantic_entries: &semantic_entries,
                loss_notes: &[max_loss_note.as_str()],
            },
            &clock,
            &empty,
        )
        .unwrap();
    assert_eq!(outcome.snapshot.entries.len(), 16);
    let kinds: Vec<&str> = outcome
        .snapshot
        .entries
        .iter()
        .map(|entry| entry.kind.as_str())
        .collect();
    assert_eq!(kinds[0], "task_status");
    assert_eq!(kinds[1], "checkpoint");
    assert_eq!(&kinds[2..7], &HOST_AUTHORITY_KINDS[..]);
    assert_eq!(kinds[7], "semantic.e00");
    assert_eq!(kinds[15], "semantic.e08");
    assert_eq!(outcome.snapshot.entries[7].content.chars().count(), 512);
    assert_eq!(outcome.snapshot.loss_notes[0].chars().count(), 256);

    // One entry beyond the bound fails closed.
    create_task(&mut orch, &clock, "task-over");
    let (over_checkpoint, over_version) =
        pause_with_checkpoint(&mut orch, &clock, &empty, "task-over");
    let extra_kinds: Vec<&'static str> = (0..15)
        .map(|index| &*Box::leak(format!("semantic.f{index:02}").into_boxed_str()))
        .collect();
    let extra_entries: Vec<ContextEntryDraft<'_>> = extra_kinds
        .iter()
        .map(|kind| ContextEntryDraft { kind, content: "x" })
        .collect();
    assert_eq!(
        error_label(orch.context_handover_task(
            ContextHandoverDraft {
                project_id: PROJECT,
                task_id: "task-over",
                expected_task_version: over_version,
                kind: "provider_change",
                source_provider: "openai",
                source_model: "model-a",
                target_provider: "anthropic",
                target_model: "model-b",
                source_session: "session-a",
                target_session: "session-a",
                checkpoint_version: over_checkpoint,
                target_context_tokens: Some(100_000),
                actor: "owner",
                note: "over bound",
                rotation_reason: RotationReason::ProviderChange,
                resource: RotationResource {
                    tokens_before: 400,
                    tokens_after: 200,
                },
                authority_entries: &empty_entries,
                semantic_entries: &extra_entries,
                loss_notes: &[],
            },
            &clock,
            &empty,
        )),
        "handover_context"
    );
}

#[test]
fn active_compression_signal_preserves_protected_context_across_rotation_and_handover() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&dir.path().join("db.sqlite"), &clock);
    create_task(&mut orch, &clock, "task-1");
    let (checkpoint_version, task_version) =
        pause_with_checkpoint(&mut orch, &clock, &redactor, "task-1");

    // The target model reported the handover context unusable when compressed.
    orch.report_compression_incompatibility(
        CompressionSignalDraft {
            project_id: PROJECT,
            task_id: "task-1",
            model: "target-model",
            action: "handover_context",
            actor: "owner",
        },
        &clock,
        &redactor,
    )
    .expect("signal");

    let authority = [ContextEntryDraft {
        kind: "objective",
        content: "keep the protected context",
    }];
    let semantic: [ContextEntryDraft<'_>; 0] = [];
    let outcome = orch
        .context_handover_task(
            ContextHandoverDraft {
                project_id: PROJECT,
                task_id: "task-1",
                expected_task_version: task_version,
                kind: "provider_change",
                source_provider: "anthropic",
                source_model: "source-model",
                target_provider: "anthropic",
                target_model: "target-model",
                source_session: "session-a",
                target_session: "session-b",
                checkpoint_version,
                target_context_tokens: Some(100_000),
                actor: "owner",
                note: "provider change",
                rotation_reason: RotationReason::ProviderChange,
                resource: RotationResource {
                    tokens_before: 400,
                    tokens_after: 200,
                },
                authority_entries: &authority,
                semantic_entries: &semantic,
                loss_notes: &[],
            },
            &clock,
            &redactor,
        )
        .expect("rotation and handover");
    let floor = protected_context_floor(&outcome.snapshot.entries);
    assert_eq!(outcome.protected_context_floor, floor);
    assert_eq!(
        orch.list_context_rotations(PROJECT, "task-1")
            .expect("rotations")
            .len(),
        1
    );
    let continuation = orch
        .context_continuation(PROJECT, "task-1", "anthropic", "target-model", Some(floor))
        .expect("continuation");
    assert_eq!(continuation.entries, outcome.snapshot.entries);
    assert_eq!(continuation.protected_context_floor, floor);
    assert!(continuation.entries.iter().any(|entry| {
        entry.kind == "objective" && entry.content == "keep the protected context"
    }));
    let rendered = continuation
        .entries
        .iter()
        .map(|entry| format!("{}: {}", entry.kind, entry.content))
        .collect::<Vec<_>>()
        .join("\n");

    // With the signal the gate delivers the rendered context unchanged.
    let suppressed = orch
        .compress_action_output(ActionOutputDraft {
            project_id: PROJECT,
            task_id: "task-1",
            model: "target-model",
            action: "handover_context",
            category: detect_category(&rendered),
            content: &rendered,
            max_bytes: MAX_FILTER_BYTES,
        })
        .expect("action output");
    assert_eq!(
        suppressed,
        ActionOutput::Uncompressed {
            content: rendered.clone()
        }
    );
    // The semantic gate is suppressed too: no counter, no new rotation.
    assert_eq!(
        orch.request_semantic_compression(
            CompressionRequestDraft {
                project_id: PROJECT,
                task_id: "task-1",
                model: "target-model",
                action: "handover_context",
                resource: RotationResource {
                    tokens_before: 900,
                    tokens_after: 300,
                },
            },
            &clock,
            &redactor,
        )
        .expect("semantic request"),
        CompressionResult::Suppressed
    );
    assert_eq!(
        orch.compression_request_state(PROJECT, "task-1")
            .expect("state"),
        0
    );
    assert_eq!(
        orch.list_context_rotations(PROJECT, "task-1")
            .expect("rotations")
            .len(),
        1
    );

    // Positive control: a model without a signal still gets the deterministic filter.
    let compressed = orch
        .compress_action_output(ActionOutputDraft {
            project_id: PROJECT,
            task_id: "task-1",
            model: "other-model",
            action: "handover_context",
            category: detect_category(&rendered),
            content: &rendered,
            max_bytes: MAX_FILTER_BYTES,
        })
        .expect("action output");
    match compressed {
        ActionOutput::Compressed { filtered } => {
            assert!(filtered.text.contains("keep the protected context"));
        }
        other => panic!("expected compressed output, got {other:?}"),
    }
}
