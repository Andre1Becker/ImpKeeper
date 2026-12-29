use std::path::{Path, PathBuf};

use impkeeper_core::clock::FixedClock;
use impkeeper_core::event::EventType;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_orchestrator::{
    ArtifactAvailability, CompressionRequestDraft, CompressionResult, ContextArtifactDraft,
    FilterCategory, Orchestrator, OrchestratorError, RotationDraft, RotationReason,
    RotationResource,
};
use impkeeper_storage::{
    CONTEXT_ENGINE_SCHEMA_REASON, MAX_CONTEXT_ARTIFACT_BYTES,
    MAX_CONTEXT_ARTIFACT_RETENTION_SECONDS, MIGRATIONS, StorageError,
};
use rusqlite::Connection;
use serde_json::json;

const PROJECT: &str = "project";
const OTHER: &str = "other-project";
const NOW: i64 = 1_767_225_600;
const CANARY: &str = "fixture-context-engine-canary-wp07";

fn open_orch(path: &Path, clock: &FixedClock) -> Orchestrator {
    Orchestrator::open(path, clock, &mut DeterministicRandom::new(7)).expect("open orchestrator")
}

fn create_task(orch: &mut Orchestrator, project: &str, clock: &FixedClock, task: &str) {
    orch.database_mut()
        .create_task(project, task, clock, &Redactor::empty())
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
        Err(StorageError::TaskNotFound { .. }) => "task_not_found",
        Err(StorageError::ProjectMismatch { .. }) => "project_mismatch",
        Err(StorageError::InvalidInput(_)) => "invalid_input",
        Err(_) => "other",
    }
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

struct FailingRedactor;

impl PayloadRedactor for FailingRedactor {
    fn redact(&self, _value: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        Err(RedactionError::Failed)
    }
}

struct ExtraKeyRedactor;

impl PayloadRedactor for ExtraKeyRedactor {
    fn redact(&self, value: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        let mut clone = value.clone();
        if let Some(object) = clone.as_object_mut() {
            object.insert("extra".to_string(), serde_json::json!("unexpected"));
        }
        Ok(clone)
    }
}

struct CategoryChangeRedactor;

impl PayloadRedactor for CategoryChangeRedactor {
    fn redact(&self, value: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        let mut clone = value.clone();
        if let Some(object) = clone.as_object_mut()
            && object.contains_key("category")
        {
            object.insert("category".to_string(), serde_json::json!("git"));
        }
        Ok(clone)
    }
}

struct NulContentRedactor;

impl PayloadRedactor for NulContentRedactor {
    fn redact(&self, value: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        let mut clone = value.clone();
        if let Some(object) = clone.as_object_mut()
            && object.contains_key("content")
        {
            object.insert("content".to_string(), serde_json::json!("bad\0text"));
        }
        Ok(clone)
    }
}

struct ExpandingRedactor;

impl PayloadRedactor for ExpandingRedactor {
    fn redact(&self, value: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        let mut clone = value.clone();
        if let Some(object) = clone.as_object_mut() {
            for key in ["content", "note"] {
                if let Some(serde_json::Value::String(text)) = object.get_mut(key) {
                    text.push_str(&"y".repeat(300_000));
                }
            }
        }
        Ok(clone)
    }
}

fn compression_draft(task: &str, resource: RotationResource) -> CompressionRequestDraft<'_> {
    CompressionRequestDraft {
        project_id: PROJECT,
        task_id: task,
        model: "fixture-model",
        action: "fixture-action",
        resource,
    }
}

fn log_artifact<'a>(
    task: &'a str,
    artifact_id: &'a str,
    content: &'a str,
    expires_at: i64,
) -> ContextArtifactDraft<'a> {
    ContextArtifactDraft {
        project_id: PROJECT,
        task_id: task,
        artifact_id,
        category: FilterCategory::Logs,
        representation: "text",
        content,
        expires_at,
    }
}

#[test]
fn context_schema_fails_closed_on_schema_seventeen_then_upgrades() {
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
    assert!(!legacy.database().has_context_engine_schema().unwrap());
    let expires_at = 100 + 3600;
    let content = "INFO legacy artifact\n";
    assert_eq!(
        error_label(legacy.retain_context_artifact(
            log_artifact("legacy-task", "legacy-artifact", content, expires_at),
            &clock,
            &redactor
        )),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(legacy.context_artifact_metadata(PROJECT, "legacy-artifact")),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(legacy.list_context_artifacts(PROJECT, 8)),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(legacy.retrieve_context_artifact(PROJECT, "legacy-artifact", &clock)),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(legacy.retrieve_context_artifact_range(
            PROJECT,
            "legacy-artifact",
            0,
            4,
            &clock
        )),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(legacy.context_artifact_diagnostics(PROJECT, "legacy-artifact", &clock)),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(legacy.context_artifact_field(PROJECT, "legacy-artifact", "id", &clock)),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(legacy.compare_context_artifacts(PROJECT, "a", "b", &clock)),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(legacy.prune_expired_context_artifacts(PROJECT, &clock)),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(legacy.request_semantic_compression(
            CompressionRequestDraft {
                project_id: PROJECT,
                task_id: "legacy-task",
                model: "fixture-model",
                action: "fixture-action",
                resource: RotationResource {
                    tokens_before: 100,
                    tokens_after: 40,
                },
            },
            &clock,
            &redactor
        )),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(legacy.compression_request_state(PROJECT, "legacy-task")),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(legacy.rotate_context(
            RotationDraft {
                project_id: PROJECT,
                task_id: "legacy-task",
                reason: RotationReason::Manual,
                actor: "owner",
                note: None,
                resource: RotationResource {
                    tokens_before: 100,
                    tokens_after: 40,
                },
            },
            &clock,
            &redactor
        )),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(legacy.list_context_rotations(PROJECT, "legacy-task")),
        CONTEXT_ENGINE_SCHEMA_REASON
    );

    let applied = legacy.database_mut().migrate(&clock).unwrap();
    assert_eq!(applied.len(), 32);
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
    assert_eq!(legacy.database().schema_version().unwrap(), 49);
    assert!(legacy.database().has_context_engine_schema().unwrap());
    assert_eq!(
        legacy
            .database()
            .get_task(PROJECT, "legacy-task")
            .unwrap()
            .status,
        impkeeper_core::task::TaskStatus::Queued
    );
    assert!(
        legacy
            .list_context_artifacts(PROJECT, 8)
            .unwrap()
            .is_empty()
    );
    assert!(
        legacy
            .list_context_rotations(PROJECT, "legacy-task")
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        legacy
            .compression_request_state(PROJECT, "legacy-task")
            .unwrap(),
        0
    );

    // A partial schema fails closed instead of silently continuing.
    let partial_path = dir.path().join("partial.sqlite");
    let mut partial = impkeeper_storage::Database::open_migrated(
        &partial_path,
        &clock,
        &mut DeterministicRandom::new(8),
    )
    .unwrap();
    let raw = Connection::open(&partial_path).unwrap();
    raw.execute_batch("DROP TABLE context_rotations").unwrap();
    drop(raw);
    assert_eq!(
        storage_label(partial.list_context_artifacts(PROJECT, 8)),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        storage_label(partial.has_context_engine_schema()),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        storage_label(partial.retain_context_artifact(
            log_artifact("legacy-task", "partial-artifact", "INFO x", 100 + 3600),
            &clock,
            &redactor
        )),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
    assert_eq!(
        storage_label(partial.list_context_rotations(PROJECT, "legacy-task")),
        CONTEXT_ENGINE_SCHEMA_REASON
    );
}

#[test]
fn retained_artifacts_are_redacted_retrievable_and_project_scoped() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("context.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::new([CANARY]).unwrap();
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, PROJECT, &clock, "context-task");
    create_task(&mut orch, OTHER, &clock, "other-task");

    let content = format!(
        "INFO start\nWARN fixture warning {CANARY}\nINFO repeated line\n\
         error: fixture failed {CANARY}\nFAILED fixture_test\n"
    );
    let artifact = orch
        .retain_context_artifact(
            log_artifact("context-task", "artifact-log", &content, NOW + 3600),
            &clock,
            &redactor,
        )
        .expect("retain log");
    assert_eq!(artifact.category, FilterCategory::Logs);
    assert_eq!(artifact.representation, "text");
    assert_eq!(artifact.availability, ArtifactAvailability::Available);
    assert_eq!(
        artifact.byte_len as usize,
        content.replace(CANARY, "[REDACTED]").len()
    );
    assert!(!artifact.sha256.is_empty());

    let retrieved = orch
        .retrieve_context_artifact(PROJECT, "artifact-log", &clock)
        .expect("retrieve");
    assert_eq!(retrieved.content, content.replace(CANARY, "[REDACTED]"));
    assert!(!retrieved.content.contains(CANARY));
    assert!(retrieved.content.contains("[REDACTED]"));

    let diagnostics = orch
        .context_artifact_diagnostics(PROJECT, "artifact-log", &clock)
        .expect("diagnostics");
    assert_eq!(diagnostics.matched, 3);
    assert_eq!(diagnostics.lines[0], "WARN fixture warning [REDACTED]");
    assert_eq!(diagnostics.lines[1], "error: fixture failed [REDACTED]");
    assert_eq!(diagnostics.lines[2], "FAILED fixture_test");

    let range = orch
        .retrieve_context_artifact_range(PROJECT, "artifact-log", 0, 10, &clock)
        .expect("range");
    assert_eq!(range.content, &retrieved.content[..10]);
    assert_eq!(range.total_bytes, retrieved.content.len());
    assert_eq!(
        error_label(orch.retrieve_context_artifact_range(PROJECT, "artifact-log", 5, 5, &clock)),
        "context_artifact_range"
    );
    assert_eq!(
        error_label(orch.retrieve_context_artifact_range(
            PROJECT,
            "artifact-log",
            retrieved.content.len(),
            retrieved.content.len() + 1,
            &clock
        )),
        "context_artifact_range"
    );

    orch.retain_context_artifact(
        log_artifact("context-task", "artifact-utf8", "a\u{e9}tail", NOW + 3600),
        &clock,
        &redactor,
    )
    .expect("retain utf8");
    assert_eq!(
        error_label(orch.retrieve_context_artifact_range(PROJECT, "artifact-utf8", 2, 4, &clock)),
        "context_artifact_range"
    );
    let utf8_range = orch
        .retrieve_context_artifact_range(PROJECT, "artifact-utf8", 1, 3, &clock)
        .expect("char boundary range");
    assert_eq!(utf8_range.content, "\u{e9}");

    let json_content = format!("{{\"id\":7,\"secret\":\"{CANARY}\",\"nested\":{{\"ok\":true}}}}");
    let json_artifact = orch
        .retain_context_artifact(
            ContextArtifactDraft {
                project_id: PROJECT,
                task_id: "context-task",
                artifact_id: "artifact-json",
                category: FilterCategory::StructuredData,
                representation: "json",
                content: &json_content,
                expires_at: NOW + 3600,
            },
            &clock,
            &redactor,
        )
        .expect("retain json");
    assert_eq!(json_artifact.representation, "json");
    let field = orch
        .context_artifact_field(PROJECT, "artifact-json", "id", &clock)
        .expect("field");
    assert_eq!(field.value, json!(7));
    let secret_field = orch
        .context_artifact_field(PROJECT, "artifact-json", "secret", &clock)
        .expect("secret field");
    assert_eq!(secret_field.value, json!("[REDACTED]"));
    assert_eq!(
        error_label(orch.context_artifact_field(PROJECT, "artifact-json", "missing", &clock)),
        "context_artifact_field"
    );
    assert_eq!(
        error_label(orch.context_artifact_field(PROJECT, "artifact-log", "id", &clock)),
        "context_artifact_field"
    );

    let comparison = orch
        .compare_context_artifacts(PROJECT, "artifact-log", "artifact-log", &clock)
        .expect("self compare");
    assert_eq!(comparison.changed_lines, 0);
    assert_eq!(comparison.first_difference_line, None);
    orch.retain_context_artifact(
        log_artifact(
            "context-task",
            "artifact-log-v2",
            "INFO start\nerror: fixture failed second\n",
            NOW + 3600,
        ),
        &clock,
        &redactor,
    )
    .expect("retain v2");
    let comparison = orch
        .compare_context_artifacts(PROJECT, "artifact-log", "artifact-log-v2", &clock)
        .expect("compare");
    assert!(comparison.changed_lines > 0);
    assert_eq!(comparison.first_difference_line, Some(2));

    let listed = orch.list_context_artifacts(PROJECT, 8).expect("list");
    assert_eq!(listed.len(), 4);
    let listed_ids: Vec<&str> = listed
        .iter()
        .map(|artifact| artifact.artifact_id.as_str())
        .collect();
    assert_eq!(
        listed_ids,
        vec![
            "artifact-json",
            "artifact-log",
            "artifact-log-v2",
            "artifact-utf8"
        ]
    );
    assert!(matches!(
        orch.database().context_artifact_metadata(PROJECT, "bad id"),
        Err(StorageError::Context("context_identity"))
    ));
    assert!(matches!(
        orch.database()
            .context_artifact_field(PROJECT, "artifact-json", "bad field", &clock),
        Err(StorageError::Context("context_artifact_field"))
    ));
    assert_eq!(
        error_label(orch.list_context_artifacts(PROJECT, 0)),
        "context_artifact_limit"
    );
    assert_eq!(
        error_label(orch.list_context_artifacts(PROJECT, 65)),
        "context_artifact_limit"
    );
    assert!(orch.list_context_artifacts(OTHER, 8).unwrap().is_empty());
    assert_eq!(
        error_label(orch.context_artifact_metadata(OTHER, "artifact-log")),
        "context_artifact_missing"
    );
    assert_eq!(
        error_label(orch.retrieve_context_artifact(OTHER, "artifact-log", &clock)),
        "context_artifact_missing"
    );

    let list_json = serde_json::to_string(&listed).unwrap();
    let metadata_json = serde_json::to_string(
        &orch
            .context_artifact_metadata(PROJECT, "artifact-log")
            .unwrap(),
    )
    .unwrap();
    assert!(!list_json.contains(CANARY));
    assert!(!metadata_json.contains(CANARY));
    assert!(!db_contains(&db_path, CANARY));

    // Duplicate identity and validation labels.
    assert_eq!(
        error_label(orch.retain_context_artifact(
            log_artifact("context-task", "artifact-log", "INFO again", NOW + 3600),
            &clock,
            &redactor
        )),
        "context_artifact_exists"
    );
    assert_eq!(
        error_label(orch.retain_context_artifact(
            ContextArtifactDraft {
                project_id: PROJECT,
                task_id: "context-task",
                artifact_id: "bad id",
                category: FilterCategory::Logs,
                representation: "text",
                content: "INFO x",
                expires_at: NOW + 3600,
            },
            &clock,
            &redactor
        )),
        "context_identity"
    );
    assert_eq!(
        error_label(orch.retain_context_artifact(
            log_artifact("missing-task", "artifact-x", "INFO x", NOW + 3600),
            &clock,
            &redactor
        )),
        "task_not_found"
    );
    assert_eq!(
        error_label(orch.retain_context_artifact(
            ContextArtifactDraft {
                project_id: OTHER,
                task_id: "context-task",
                artifact_id: "artifact-x",
                category: FilterCategory::Logs,
                representation: "text",
                content: "INFO x",
                expires_at: NOW + 3600,
            },
            &clock,
            &redactor
        )),
        "project_mismatch"
    );
    assert_eq!(
        error_label(orch.retain_context_artifact(
            log_artifact("context-task", "artifact-x", "", NOW + 3600),
            &clock,
            &redactor
        )),
        "context_artifact_content"
    );
    let oversized = "x".repeat(MAX_CONTEXT_ARTIFACT_BYTES + 1);
    assert_eq!(
        error_label(orch.retain_context_artifact(
            log_artifact("context-task", "artifact-x", &oversized, NOW + 3600),
            &clock,
            &redactor
        )),
        "context_artifact_content"
    );
    assert_eq!(
        error_label(orch.retain_context_artifact(
            log_artifact("context-task", "artifact-x", "INFO x", NOW),
            &clock,
            &redactor
        )),
        "context_artifact_expiry"
    );
    assert_eq!(
        error_label(orch.retain_context_artifact(
            log_artifact(
                "context-task",
                "artifact-x",
                "INFO x",
                NOW + MAX_CONTEXT_ARTIFACT_RETENTION_SECONDS + 1
            ),
            &clock,
            &redactor
        )),
        "context_artifact_expiry"
    );
    assert_eq!(
        error_label(orch.retain_context_artifact(
            ContextArtifactDraft {
                project_id: PROJECT,
                task_id: "context-task",
                artifact_id: "artifact-bad-rep",
                category: FilterCategory::Logs,
                representation: "binary",
                content: "INFO x",
                expires_at: NOW + 3600,
            },
            &clock,
            &redactor
        )),
        "context_artifact"
    );

    // Failing redactor and identity-changing redactor fail closed without rows.
    assert_eq!(
        error_label(orch.retain_context_artifact(
            log_artifact("context-task", "artifact-fail", "INFO x", NOW + 3600),
            &clock,
            &FailingRedactor
        )),
        "context_redaction"
    );
    let identity_redactor = Redactor::new(["artifact-log"]).unwrap();
    assert_eq!(
        error_label(orch.retain_context_artifact(
            log_artifact("context-task", "artifact-log", "INFO x", NOW + 3600),
            &clock,
            &identity_redactor
        )),
        "context_redaction"
    );
    assert_eq!(
        error_label(orch.context_artifact_metadata(PROJECT, "artifact-fail")),
        "context_artifact_missing"
    );
    assert_eq!(
        error_label(orch.retain_context_artifact(
            log_artifact("context-task", "artifact-extra", "INFO x", NOW + 3600),
            &clock,
            &ExtraKeyRedactor
        )),
        "context_redaction"
    );
    assert_eq!(
        error_label(orch.retain_context_artifact(
            log_artifact("context-task", "artifact-cat", "INFO x", NOW + 3600),
            &clock,
            &CategoryChangeRedactor
        )),
        "context_redaction"
    );
    assert_eq!(
        error_label(orch.retain_context_artifact(
            log_artifact("context-task", "artifact-nul", "INFO x", NOW + 3600),
            &clock,
            &NulContentRedactor
        )),
        "context_redaction"
    );
    assert_eq!(
        error_label(orch.retain_context_artifact(
            log_artifact("context-task", "artifact-expand", "INFO x", NOW + 3600),
            &clock,
            &ExpandingRedactor
        )),
        "context_redaction"
    );
    assert_eq!(
        error_label(orch.context_artifact_metadata(PROJECT, "artifact-extra")),
        "context_artifact_missing"
    );

    // Tampered content fails integrity verification.
    let raw = Connection::open(&db_path).unwrap();
    raw.execute(
        "UPDATE context_artifacts SET content = 'tampered' WHERE artifact_id = 'artifact-json'",
        [],
    )
    .unwrap();
    drop(raw);
    assert_eq!(
        error_label(orch.retrieve_context_artifact(PROJECT, "artifact-json", &clock)),
        "context_artifact_corrupt"
    );
}

#[test]
fn artifact_expiry_is_reported_honestly_and_prune_keeps_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("context.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, PROJECT, &clock, "context-task");
    orch.retain_context_artifact(
        log_artifact("context-task", "short-lived", "INFO x\n", NOW + 10),
        &clock,
        &redactor,
    )
    .unwrap();
    clock.advance(10);
    assert_eq!(
        error_label(orch.retrieve_context_artifact(PROJECT, "short-lived", &clock)),
        "context_artifact_expired"
    );
    assert_eq!(
        error_label(orch.retrieve_context_artifact_range(PROJECT, "short-lived", 0, 1, &clock)),
        "context_artifact_expired"
    );
    assert_eq!(
        error_label(orch.context_artifact_diagnostics(PROJECT, "short-lived", &clock)),
        "context_artifact_expired"
    );
    assert_eq!(
        error_label(orch.context_artifact_field(PROJECT, "short-lived", "id", &clock)),
        "context_artifact_expired"
    );
    assert_eq!(
        error_label(orch.compare_context_artifacts(PROJECT, "short-lived", "short-lived", &clock)),
        "context_artifact_expired"
    );
    let before = orch
        .context_artifact_metadata(PROJECT, "short-lived")
        .unwrap();
    assert_eq!(before.availability, ArtifactAvailability::Available);
    assert_eq!(
        orch.prune_expired_context_artifacts(PROJECT, &clock)
            .unwrap(),
        1
    );
    assert_eq!(
        orch.prune_expired_context_artifacts(PROJECT, &clock)
            .unwrap(),
        0
    );
    let after = orch
        .context_artifact_metadata(PROJECT, "short-lived")
        .unwrap();
    assert_eq!(after.availability, ArtifactAvailability::Expired);
    assert_eq!(after.sha256, before.sha256);
    assert_eq!(after.byte_len, before.byte_len);
    assert_eq!(after.category, before.category);
    assert_eq!(
        error_label(orch.retrieve_context_artifact(PROJECT, "short-lived", &clock)),
        "context_artifact_expired"
    );
}

#[test]
fn compression_counter_rotates_on_fourth_request_and_persists() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("context.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::new([CANARY]).unwrap();
    let mut orch = open_orch(&db_path, &clock);
    let resource = RotationResource {
        tokens_before: 900,
        tokens_after: 300,
    };
    let simple_id = "context-task";
    create_task(&mut orch, PROJECT, &clock, simple_id);
    let before = orch.database().get_task(PROJECT, simple_id).unwrap();
    for (used, remaining) in [(1, 2), (2, 1), (3, 0)] {
        let decision = orch
            .request_semantic_compression(compression_draft(simple_id, resource), &clock, &redactor)
            .expect("compression request");
        assert_eq!(
            decision,
            CompressionResult::Allowed {
                requests_used: used,
                remaining_before_rotation: remaining
            }
        );
        assert_eq!(
            orch.compression_request_state(PROJECT, simple_id).unwrap(),
            used
        );
    }
    let fourth = orch
        .request_semantic_compression(compression_draft(simple_id, resource), &clock, &redactor)
        .expect("fourth request rotates");
    let CompressionResult::RotationRequired { rotation } = fourth else {
        panic!("expected rotation");
    };
    assert_eq!(rotation.rotation_seq, 1);
    assert_eq!(rotation.reason, RotationReason::FourthCompressionRequest);
    assert_eq!(rotation.compression_requests, 4);
    assert_eq!(rotation.actor, "context_engine");
    assert_eq!(rotation.tokens_before, 900);
    assert_eq!(rotation.tokens_after, 300);
    assert_eq!(rotation.note, None);
    assert_eq!(rotation.created_at, NOW);
    assert_eq!(
        orch.compression_request_state(PROJECT, simple_id).unwrap(),
        0
    );
    let after = orch.database().get_task(PROJECT, simple_id).unwrap();
    assert_eq!(after.status, before.status);
    assert_eq!(after.version, before.version);
    assert_eq!(after.updated_at, before.updated_at);
    assert!(!db_contains(&db_path, CANARY));
    assert!(
        !serde_json::to_string(&orch.list_context_rotations(PROJECT, simple_id).unwrap())
            .unwrap()
            .contains(CANARY)
    );

    // Reopen and verify persistence plus the recorded event replay round-trip.
    drop(orch);
    let reopened = open_orch(&db_path, &clock);
    let rotations = reopened.list_context_rotations(PROJECT, simple_id).unwrap();
    assert_eq!(rotations.len(), 1);
    assert_eq!(
        rotations[0].reason,
        RotationReason::FourthCompressionRequest
    );
    let events = reopened
        .database()
        .replay(PROJECT, simple_id, None)
        .unwrap();
    let impkeeper_storage::ReplayOutcome::Events(page) = events else {
        panic!("expected events");
    };
    let rotated: Vec<_> = page
        .events
        .iter()
        .filter(|event| event.event_type == EventType::ContextRotated)
        .collect();
    assert_eq!(rotated.len(), 1);
    assert_eq!(rotated[0].payload["rotation_seq"], 1);
    assert_eq!(rotated[0].payload["reason"], "fourth_compression_request");
    assert_eq!(rotated[0].payload["compression_requests"], 4);
    assert_eq!(rotated[0].payload["actor"], "context_engine");
    assert_eq!(
        EventType::ContextRotated
            .as_str()
            .parse::<EventType>()
            .unwrap(),
        EventType::ContextRotated
    );
}

#[test]
fn manual_rotations_validate_redact_bound_and_roll_back_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("context.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::new([CANARY]).unwrap();
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, PROJECT, &clock, "context-task");
    let before = orch.database().get_task(PROJECT, "context-task").unwrap();
    let resource = RotationResource {
        tokens_before: 600,
        tokens_after: 250,
    };
    // The fourth-request reason is reserved for the counter path.
    assert_eq!(
        error_label(orch.rotate_context(
            RotationDraft {
                project_id: PROJECT,
                task_id: "context-task",
                reason: RotationReason::FourthCompressionRequest,
                actor: "owner",
                note: None,
                resource,
            },
            &clock,
            &redactor
        )),
        "context_rotation_reason"
    );
    // Invalid inputs fail without rows.
    assert_eq!(
        error_label(orch.rotate_context(
            RotationDraft {
                project_id: PROJECT,
                task_id: "context-task",
                reason: RotationReason::Manual,
                actor: "owner",
                note: Some(&"x".repeat(257)),
                resource,
            },
            &clock,
            &redactor
        )),
        "context_rotation_note"
    );
    for bad_note in ["", "line\nbreak"] {
        assert_eq!(
            error_label(orch.rotate_context(
                RotationDraft {
                    project_id: PROJECT,
                    task_id: "context-task",
                    reason: RotationReason::Manual,
                    actor: "owner",
                    note: Some(bad_note),
                    resource,
                },
                &clock,
                &redactor
            )),
            "context_rotation_note"
        );
    }
    for failing in [&FailingRedactor as &dyn PayloadRedactor, &ExtraKeyRedactor] {
        assert_eq!(
            error_label(orch.rotate_context(
                RotationDraft {
                    project_id: PROJECT,
                    task_id: "context-task",
                    reason: RotationReason::Manual,
                    actor: "owner",
                    note: Some("ok note"),
                    resource,
                },
                &clock,
                failing
            )),
            "context_redaction"
        );
    }
    assert_eq!(
        error_label(orch.rotate_context(
            RotationDraft {
                project_id: PROJECT,
                task_id: "context-task",
                reason: RotationReason::Manual,
                actor: "owner",
                note: Some("ok note"),
                resource,
            },
            &clock,
            &ExpandingRedactor
        )),
        "context_redaction"
    );
    assert_eq!(
        error_label(orch.rotate_context(
            RotationDraft {
                project_id: PROJECT,
                task_id: "context-task",
                reason: RotationReason::Manual,
                actor: "owner",
                note: Some("ok"),
                resource: RotationResource {
                    tokens_before: 1_000_000_000_001,
                    tokens_after: 0,
                },
            },
            &clock,
            &redactor
        )),
        "context_rotation"
    );

    let note = format!("manual rotation note {CANARY}");
    let rotation = orch
        .rotate_context(
            RotationDraft {
                project_id: PROJECT,
                task_id: "context-task",
                reason: RotationReason::PersistentPressure,
                actor: "owner",
                note: Some(&note),
                resource,
            },
            &clock,
            &redactor,
        )
        .expect("manual rotation");
    assert_eq!(rotation.rotation_seq, 1);
    assert_eq!(rotation.reason, RotationReason::PersistentPressure);
    assert_eq!(rotation.compression_requests, 0);
    assert_eq!(rotation.actor, "owner");
    assert_eq!(
        rotation.note.as_deref(),
        Some("manual rotation note [REDACTED]")
    );
    let after = orch.database().get_task(PROJECT, "context-task").unwrap();
    assert_eq!(after.status, before.status);
    assert_eq!(after.version, before.version);
    assert!(!db_contains(&db_path, CANARY));
    let events = orch
        .database()
        .replay(PROJECT, "context-task", None)
        .unwrap();
    let impkeeper_storage::ReplayOutcome::Events(page) = events else {
        panic!("events");
    };
    let payload = page
        .events
        .iter()
        .find(|event| event.event_type == EventType::ContextRotated)
        .unwrap()
        .payload
        .clone();
    assert_eq!(payload["reason"], "persistent_pressure");
    assert_eq!(payload["actor"], "owner");
    assert_eq!(payload["note"], "manual rotation note [REDACTED]");
    assert!(!payload.to_string().contains(CANARY));

    // Late SQLite failure rolls the rotation, counter reset and event back.
    orch.request_semantic_compression(
        CompressionRequestDraft {
            project_id: PROJECT,
            task_id: "context-task",
            model: "fixture-model",
            action: "fixture-action",
            resource,
        },
        &clock,
        &redactor,
    )
    .unwrap();
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER fail_context_event BEFORE INSERT ON events
         WHEN NEW.type = 'context_rotated'
         BEGIN SELECT RAISE(ABORT, 'fixture-context-rollback'); END;",
    )
    .unwrap();
    drop(raw);
    assert!(
        orch.rotate_context(
            RotationDraft {
                project_id: PROJECT,
                task_id: "context-task",
                reason: RotationReason::Manual,
                actor: "owner",
                note: None,
                resource,
            },
            &clock,
            &redactor
        )
        .is_err()
    );
    assert_eq!(
        orch.compression_request_state(PROJECT, "context-task")
            .unwrap(),
        1
    );
    assert_eq!(
        orch.list_context_rotations(PROJECT, "context-task")
            .unwrap()
            .len(),
        1
    );
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch("DROP TRIGGER fail_context_event")
        .unwrap();
    drop(raw);
    let rotation = orch
        .rotate_context(
            RotationDraft {
                project_id: PROJECT,
                task_id: "context-task",
                reason: RotationReason::Manual,
                actor: "owner",
                note: None,
                resource,
            },
            &clock,
            &redactor,
        )
        .expect("retry after rollback");
    assert_eq!(rotation.rotation_seq, 2);
    assert_eq!(rotation.compression_requests, 1);
    assert_eq!(
        orch.compression_request_state(PROJECT, "context-task")
            .unwrap(),
        0
    );
    assert_eq!(
        orch.list_context_rotations(PROJECT, "context-task")
            .unwrap()
            .len(),
        2
    );

    // Listing keeps the latest 64 rotations in ascending order.
    for _ in 0..70 {
        orch.rotate_context(
            RotationDraft {
                project_id: PROJECT,
                task_id: "context-task",
                reason: RotationReason::Manual,
                actor: "owner",
                note: None,
                resource,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    }
    let listed = orch
        .list_context_rotations(PROJECT, "context-task")
        .unwrap();
    assert_eq!(listed.len(), 64);
    assert_eq!(listed.first().unwrap().rotation_seq, 9);
    assert_eq!(listed.last().unwrap().rotation_seq, 72);
    assert!(
        listed
            .windows(2)
            .all(|pair| pair[0].rotation_seq < pair[1].rotation_seq)
    );

    // Identity-changing redactor fails closed for rotation calls too.
    let identity_redactor = Redactor::new(["context-task"]).unwrap();
    assert_eq!(
        error_label(orch.rotate_context(
            RotationDraft {
                project_id: PROJECT,
                task_id: "context-task",
                reason: RotationReason::Manual,
                actor: "owner",
                note: None,
                resource,
            },
            &clock,
            &identity_redactor
        )),
        "context_redaction"
    );
}

#[test]
fn context_modules_use_no_sleep_or_ambient_clock() {
    for (name, source) in [
        (
            "context-engine-storage",
            include_str!("../../../crates/impkeeper-storage/src/context_engine.rs"),
        ),
        (
            "compression-signals",
            include_str!("../../../crates/impkeeper-storage/src/compression_signals.rs"),
        ),
        (
            "context-engine-crate",
            include_str!("../../../crates/impkeeper-context/src/lib.rs"),
        ),
        (
            "context-filter",
            include_str!("../../../crates/impkeeper-context/src/filter.rs"),
        ),
        (
            "context-pressure",
            include_str!("../../../crates/impkeeper-context/src/pressure.rs"),
        ),
        (
            "context-benchmark",
            include_str!("../../../crates/impkeeper-context/src/benchmark.rs"),
        ),
        (
            "context-benchmark-suite",
            include_str!("../../../crates/impkeeper-context/src/benchmark_suite.rs"),
        ),
        (
            "context-compression",
            include_str!("../../../crates/impkeeper-context/src/compression.rs"),
        ),
        (
            "context-profiles",
            include_str!("../../../crates/impkeeper-context/src/profiles.rs"),
        ),
        (
            "context-handover-storage",
            include_str!("../../../crates/impkeeper-storage/src/context_handover.rs"),
        ),
        (
            "failover-storage",
            include_str!("../../../crates/impkeeper-storage/src/failover.rs"),
        ),
        (
            "failover-orchestrator",
            include_str!("../../../crates/impkeeper-orchestrator/src/failover.rs"),
        ),
        (
            "context-profiles-storage",
            include_str!("../../../crates/impkeeper-storage/src/context_profiles.rs"),
        ),
        (
            "context-inspector-storage",
            include_str!("../../../crates/impkeeper-storage/src/context_inspector.rs"),
        ),
        (
            "context-cache-module",
            include_str!("../../../crates/impkeeper-context/src/cache.rs"),
        ),
        (
            "context-inspector-module",
            include_str!("../../../crates/impkeeper-context/src/inspector.rs"),
        ),
        (
            "context-orchestrator",
            include_str!("../../../crates/impkeeper-orchestrator/src/context.rs"),
        ),
        (
            "knowledge-model",
            include_str!("../../../crates/impkeeper-knowledge/src/model.rs"),
        ),
        (
            "knowledge-index",
            include_str!("../../../crates/impkeeper-knowledge/src/index.rs"),
        ),
        (
            "knowledge-retrieval",
            include_str!("../../../crates/impkeeper-knowledge/src/retrieval.rs"),
        ),
        (
            "knowledge-boundary-module",
            include_str!("../../../crates/impkeeper-knowledge/src/boundary.rs"),
        ),
        (
            "knowledge-telemetry-module",
            include_str!("../../../crates/impkeeper-knowledge/src/telemetry.rs"),
        ),
        (
            "knowledge-storage",
            include_str!("../../../crates/impkeeper-storage/src/knowledge.rs"),
        ),
        (
            "knowledge-boundary-storage",
            include_str!("../../../crates/impkeeper-storage/src/knowledge_boundary.rs"),
        ),
        (
            "knowledge-telemetry-storage",
            include_str!("../../../crates/impkeeper-storage/src/knowledge_telemetry.rs"),
        ),
        (
            "knowledge-orchestrator",
            include_str!("../../../crates/impkeeper-orchestrator/src/knowledge.rs"),
        ),
    ] {
        for banned in [
            "std::thread::sleep",
            "SystemTime::now",
            "SystemClock",
            "Instant::now",
            "TcpStream",
            "UdpSocket",
            "std::net",
            "reqwest",
        ] {
            assert!(
                !source.contains(banned),
                "{name} contains banned `{banned}`"
            );
        }
    }
}
