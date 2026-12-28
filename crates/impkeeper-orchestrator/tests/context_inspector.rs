use std::path::{Path, PathBuf};

use impkeeper_context::{
    CacheControlKind, CacheMeasurementInput, CacheReuseInput, ContextSection, ContextSectionKind,
    FilterCategory, InspectorSectionKind, MAX_INSPECTOR_SECTIONS, MAX_INSPECTOR_TOKEN_ESTIMATE,
    OrderedContext, ProfileScope, ProviderCacheReport, RotationReason, RotationResource,
    check_cache_reuse, order_context_sections,
};
use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_orchestrator::{
    CacheObservationDraft, CompressionRequestDraft, ContextArtifactDraft, ContextInspectorDraft,
    ContextProfileDraft, InspectorSectionDraft, Orchestrator, OrchestratorError,
};
use impkeeper_storage::{
    CONTEXT_CACHE_SCHEMA_REASON, MIGRATIONS, ReplayOutcome, StorageError,
    context_stable_prefix_sha256,
};
use rusqlite::Connection;
use serde_json::Value;

const PROJECT: &str = "project";
const OTHER: &str = "other-project";
const TASK: &str = "task-1";
const NOW: i64 = 1_767_225_600;
const CANARY: &str = "fixture-context-inspector-canary-wp07";

fn open_orch(path: &Path, clock: &FixedClock) -> Orchestrator {
    Orchestrator::open(path, clock, &mut DeterministicRandom::new(7)).expect("open orchestrator")
}

fn create_task(orch: &mut Orchestrator, clock: &FixedClock, project: &str, task: &str) {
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
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Err(RedactionError::Failed)
    }
}

struct ChangingRedactor;

impl PayloadRedactor for ChangingRedactor {
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Ok(Value::String("changed".to_string()))
    }
}

fn replay_len(orch: &Orchestrator, project: &str, task: &str) -> usize {
    match orch.database().replay(project, task, None).expect("replay") {
        ReplayOutcome::Events(page) => page.events.len(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

fn build_legacy_db(path: &Path, up_to: i64) {
    let raw = Connection::open(path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= up_to) {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    raw.execute_batch(
        "INSERT INTO tasks (task_id, project_id, status, step, version, wait_reason, updated_at, resume_policy, attempt, lease_epoch)
         VALUES ('task-1', 'project', 'queued', 0, 1, NULL, 100, 'auto', 1, 0);",
    )
    .unwrap();
}

fn stable_digest() -> String {
    let ordered = order_context_sections(
        &[
            ContextSection {
                kind: ContextSectionKind::Instructions,
                section_id: "instructions-1".to_string(),
                content: "stable system instructions".to_string(),
            },
            ContextSection {
                kind: ContextSectionKind::ToolDefinition,
                section_id: "tool-1".to_string(),
                content: "read-only fixture tool definition".to_string(),
            },
        ],
        true,
    )
    .expect("ordered context");
    context_stable_prefix_sha256(&ordered).expect("stable prefix digest")
}

fn reported_measurement() -> CacheMeasurementInput {
    CacheMeasurementInput {
        reported: Some(ProviderCacheReport {
            cache_read_tokens: 60,
            cache_write_tokens: 20,
            uncached_input_tokens: 20,
        }),
        estimated_input_tokens: None,
    }
}

fn estimated_measurement(tokens: u64) -> CacheMeasurementInput {
    CacheMeasurementInput {
        reported: None,
        estimated_input_tokens: Some(tokens),
    }
}

fn record_observation(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    measurement: CacheMeasurementInput,
    actor: &str,
) -> Result<impkeeper_orchestrator::CacheObservation, OrchestratorError> {
    orch.record_cache_observation(
        CacheObservationDraft {
            project_id: PROJECT,
            task_id: TASK,
            actor,
            prefix_sha256: &stable_digest(),
            measurement,
        },
        clock,
        &Redactor::empty(),
    )
}

#[test]
fn context_cache_schema_fails_closed_on_schema_19_and_upgrades_without_backfill() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("legacy.sqlite");
    build_legacy_db(&db_path, 19);
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "INSERT INTO context_profiles (scope, project_id, scope_id, profile, settings, updated_at)
         VALUES ('global', 'global', 'global', 'local_only', '{\"deterministic_filtering\":true,\"selective_retrieval\":true,\"semantic_compression\":true,\"allow_external_processing\":false,\"max_pressure_percent\":85,\"preserve_mandatory_context\":true,\"preserve_diagnostics_exactly\":true,\"require_authority_checks\":true}', 100);
         INSERT INTO context_rotations (project_id, task_id, rotation_seq, reason, compression_requests, tokens_before, tokens_after, actor, note, created_at)
         VALUES ('project', 'task-1', 1, 'manual', 0, 100, 50, 'owner', NULL, 100);",
    )
    .unwrap();
    drop(raw);

    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let digest = stable_digest();
    let mut orch =
        Orchestrator::from_database(impkeeper_storage::Database::open(&db_path).unwrap());
    assert_eq!(orch.database().schema_version().unwrap(), 19);
    assert!(!orch.database().has_context_cache_schema().unwrap());
    let draft = CacheObservationDraft {
        project_id: PROJECT,
        task_id: "task-1",
        actor: "owner",
        prefix_sha256: &digest,
        measurement: reported_measurement(),
    };
    assert_eq!(
        error_label(orch.record_cache_observation(draft, &clock, &redactor)),
        CONTEXT_CACHE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.list_cache_observations(PROJECT, "task-1")),
        CONTEXT_CACHE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.context_inspector(
            ContextInspectorDraft {
                project_id: PROJECT,
                task_id: "task-1",
                sections: &[],
            },
            &redactor
        )),
        CONTEXT_CACHE_SCHEMA_REASON
    );
    assert_eq!(
        storage_label(
            orch.database_mut()
                .record_cache_observation(draft, &clock, &redactor)
        ),
        CONTEXT_CACHE_SCHEMA_REASON
    );

    let applied = orch.database_mut().migrate(&clock).unwrap();
    assert_eq!(applied.len(), 25);
    assert_eq!(applied[0].name, "0020_context_inspector_cache");
    assert_eq!(applied[1].name, "0021_project_knowledge");
    assert_eq!(applied[2].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[3].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[4].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[5].name, "0025_knowledge_telemetry");
    assert_eq!(applied[6].name, "0026_extensions");
    assert_eq!(applied[8].name, "0028_extension_workers");
    assert_eq!(applied[9].version, 29);
    assert_eq!(applied[9].name, "0029_extension_hooks_workflows");
    assert_eq!(orch.database().schema_version().unwrap(), 44);
    assert!(orch.database().has_context_cache_schema().unwrap());
    let task = orch
        .database()
        .get_task(PROJECT, "task-1")
        .expect("legacy task survives");
    assert_eq!(task.version, 1);
    assert_eq!(
        orch.resolve_context_profile(PROJECT, "task-1", None)
            .expect("profile row preserved")
            .profile,
        impkeeper_context::ContextProfileName::LocalOnly
    );
    assert_eq!(
        orch.list_context_rotations(PROJECT, "task-1")
            .expect("rotation row preserved")
            .len(),
        1
    );
    assert!(
        orch.list_cache_observations(PROJECT, "task-1")
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        orch.compression_request_state(PROJECT, "task-1").unwrap(),
        0
    );

    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch("DROP TABLE context_cache_observations")
        .unwrap();
    drop(conn);
    let mut broken =
        Orchestrator::from_database(impkeeper_storage::Database::open(&db_path).unwrap());
    assert!(!broken.database().has_context_cache_schema().unwrap());
    assert_eq!(
        error_label(broken.record_cache_observation(draft, &clock, &redactor)),
        CONTEXT_CACHE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(broken.list_cache_observations(PROJECT, "task-1")),
        CONTEXT_CACHE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(broken.context_inspector(
            ContextInspectorDraft {
                project_id: PROJECT,
                task_id: "task-1",
                sections: &[],
            },
            &redactor
        )),
        CONTEXT_CACHE_SCHEMA_REASON
    );
    drop(broken);

    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TABLE context_cache_observations (project_id TEXT, task_id TEXT, observation_seq INTEGER)",
    )
    .unwrap();
    drop(raw);
    let mut drifted =
        Orchestrator::from_database(impkeeper_storage::Database::open(&db_path).unwrap());
    assert_eq!(
        storage_label(drifted.database().has_context_cache_schema()),
        CONTEXT_CACHE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drifted.record_cache_observation(draft, &clock, &redactor)),
        CONTEXT_CACHE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drifted.list_cache_observations(PROJECT, "task-1")),
        CONTEXT_CACHE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drifted.context_inspector(
            ContextInspectorDraft {
                project_id: PROJECT,
                task_id: "task-1",
                sections: &[],
            },
            &redactor
        )),
        CONTEXT_CACHE_SCHEMA_REASON
    );
}

#[test]
fn context_inspector_schema_gate_precedence_is_fixed() {
    let dir = tempfile::tempdir().unwrap();
    let redactor = Redactor::empty();
    let draft = ContextInspectorDraft {
        project_id: PROJECT,
        task_id: "task-1",
        sections: &[],
    };

    let schema_17 = dir.path().join("schema17.sqlite");
    build_legacy_db(&schema_17, 17);
    let orch = Orchestrator::from_database(impkeeper_storage::Database::open(&schema_17).unwrap());
    assert_eq!(
        error_label(orch.context_inspector(draft, &redactor)),
        "context_schema"
    );
    assert_eq!(
        error_label(orch.list_cache_observations(PROJECT, "task-1")),
        CONTEXT_CACHE_SCHEMA_REASON
    );

    let schema_18 = dir.path().join("schema18.sqlite");
    build_legacy_db(&schema_18, 18);
    let orch = Orchestrator::from_database(impkeeper_storage::Database::open(&schema_18).unwrap());
    assert_eq!(
        error_label(orch.context_inspector(draft, &redactor)),
        "context_profile_schema"
    );

    let schema_19 = dir.path().join("schema19.sqlite");
    build_legacy_db(&schema_19, 19);
    let orch = Orchestrator::from_database(impkeeper_storage::Database::open(&schema_19).unwrap());
    assert_eq!(
        error_label(orch.context_inspector(draft, &redactor)),
        CONTEXT_CACHE_SCHEMA_REASON
    );
}

#[test]
fn cache_observation_records_labels_bounds_redaction_and_bounded_listing() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("cache.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, &clock, PROJECT, TASK);
    let digest = stable_digest();
    let task_before = orch.database().get_task(PROJECT, TASK).unwrap();
    let event_count_before = replay_len(&orch, PROJECT, TASK);

    assert_eq!(stable_digest().len(), 64);
    let reported = record_observation(&mut orch, &clock, reported_measurement(), "owner")
        .expect("reported observation");
    assert_eq!(reported.observation_seq, 1);
    assert_eq!(
        reported.label,
        impkeeper_context::CacheMeasurementLabel::ProviderReported
    );
    assert_eq!(reported.cache_read_tokens, Some(60));
    assert_eq!(reported.cache_write_tokens, Some(20));
    assert_eq!(reported.uncached_input_tokens, Some(20));
    assert_eq!(reported.estimated_input_tokens, None);
    assert_eq!(reported.cache_hit_rate_percent, Some(60));
    let estimated = record_observation(&mut orch, &clock, estimated_measurement(400), "owner")
        .expect("estimated observation");
    assert_eq!(estimated.observation_seq, 2);
    assert_eq!(
        estimated.label,
        impkeeper_context::CacheMeasurementLabel::Estimated
    );
    assert_eq!(estimated.cache_read_tokens, None);
    assert_eq!(estimated.cache_write_tokens, None);
    assert_eq!(estimated.uncached_input_tokens, None);
    assert_eq!(estimated.estimated_input_tokens, Some(400));
    assert_eq!(estimated.cache_hit_rate_percent, None);

    for (measurement, actor, expected) in [
        (
            CacheMeasurementInput {
                reported: Some(ProviderCacheReport {
                    cache_read_tokens: 0,
                    cache_write_tokens: 0,
                    uncached_input_tokens: 0,
                }),
                estimated_input_tokens: None,
            },
            "owner",
            "context_cache_input",
        ),
        (
            CacheMeasurementInput {
                reported: None,
                estimated_input_tokens: None,
            },
            "owner",
            "context_cache_input",
        ),
        (
            CacheMeasurementInput {
                reported: Some(ProviderCacheReport {
                    cache_read_tokens: 1,
                    cache_write_tokens: 1,
                    uncached_input_tokens: 1,
                }),
                estimated_input_tokens: Some(3),
            },
            "owner",
            "context_cache_input",
        ),
        (estimated_measurement(0), "owner", "context_cache_input"),
        (reported_measurement(), "bad actor", "context_identity"),
    ] {
        assert_eq!(
            error_label(record_observation(&mut orch, &clock, measurement, actor)),
            expected
        );
    }
    let bad_digest = CacheObservationDraft {
        project_id: PROJECT,
        task_id: TASK,
        actor: "owner",
        prefix_sha256: "not-hex",
        measurement: reported_measurement(),
    };
    assert_eq!(
        error_label(orch.record_cache_observation(bad_digest, &clock, &Redactor::empty())),
        "context_cache_input"
    );
    let missing = CacheObservationDraft {
        project_id: PROJECT,
        task_id: "missing-task",
        actor: "owner",
        prefix_sha256: &digest,
        measurement: reported_measurement(),
    };
    assert_eq!(
        error_label(orch.record_cache_observation(missing, &clock, &Redactor::empty())),
        "task_not_found"
    );
    let mismatch = CacheObservationDraft {
        project_id: OTHER,
        task_id: TASK,
        actor: "owner",
        prefix_sha256: &digest,
        measurement: reported_measurement(),
    };
    assert_eq!(
        error_label(orch.record_cache_observation(mismatch, &clock, &Redactor::empty())),
        "project_mismatch"
    );

    // A canary-shaped actor is refused before any write and never reaches the
    // database or WAL bytes.
    let canary_redactor = Redactor::new([CANARY]).unwrap();
    let canary_draft = CacheObservationDraft {
        project_id: PROJECT,
        task_id: TASK,
        actor: CANARY,
        prefix_sha256: &digest,
        measurement: reported_measurement(),
    };
    assert_eq!(
        error_label(orch.record_cache_observation(canary_draft, &clock, &canary_redactor)),
        "context_cache_redaction"
    );
    let failing_draft = CacheObservationDraft {
        project_id: PROJECT,
        task_id: TASK,
        actor: "owner",
        prefix_sha256: &digest,
        measurement: reported_measurement(),
    };
    assert_eq!(
        error_label(orch.record_cache_observation(failing_draft, &clock, &FailingRedactor)),
        "context_cache_redaction"
    );
    assert_eq!(
        error_label(orch.record_cache_observation(failing_draft, &clock, &ChangingRedactor)),
        "context_cache_redaction"
    );
    assert!(!db_contains(&db_path, CANARY));
    assert_eq!(
        orch.list_cache_observations(PROJECT, TASK).unwrap().len(),
        2
    );

    // Identity and prefix fields are also part of the fail-closed redaction
    // payload: a canary-shaped project, task or valid-hex prefix is refused.
    create_task(&mut orch, &clock, CANARY, "canary-project-task");
    create_task(&mut orch, &clock, PROJECT, CANARY);
    let canary_project_draft = CacheObservationDraft {
        project_id: CANARY,
        task_id: "canary-project-task",
        actor: "owner",
        prefix_sha256: &digest,
        measurement: reported_measurement(),
    };
    assert_eq!(
        error_label(orch.record_cache_observation(canary_project_draft, &clock, &canary_redactor)),
        "context_cache_redaction"
    );
    let canary_task_draft = CacheObservationDraft {
        project_id: PROJECT,
        task_id: CANARY,
        actor: "owner",
        prefix_sha256: &digest,
        measurement: reported_measurement(),
    };
    assert_eq!(
        error_label(orch.record_cache_observation(canary_task_draft, &clock, &canary_redactor)),
        "context_cache_redaction"
    );
    let hex_canary = "a".repeat(64);
    let hex_redactor = Redactor::new([hex_canary.as_str()]).unwrap();
    let canary_prefix_draft = CacheObservationDraft {
        project_id: PROJECT,
        task_id: TASK,
        actor: "owner",
        prefix_sha256: &hex_canary,
        measurement: reported_measurement(),
    };
    assert_eq!(
        error_label(orch.record_cache_observation(canary_prefix_draft, &clock, &hex_redactor)),
        "context_cache_redaction"
    );
    assert_eq!(
        orch.list_cache_observations(PROJECT, TASK).unwrap().len(),
        2
    );
    let raw = Connection::open(&db_path).unwrap();
    let canary_observations: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM context_cache_observations
             WHERE project_id = ?1 OR task_id = ?1 OR actor = ?1 OR prefix_sha256 = ?1",
            rusqlite::params![CANARY],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(canary_observations, 0);

    // Listing is bounded to the latest 64 observations in ascending order
    // while every row remains visible to the inspector aggregate.
    for _ in 0..64 {
        record_observation(&mut orch, &clock, estimated_measurement(10), "owner")
            .expect("bulk observation");
    }
    let listed = orch.list_cache_observations(PROJECT, TASK).unwrap();
    assert_eq!(listed.len(), 64);
    assert_eq!(listed.first().unwrap().observation_seq, 3);
    assert_eq!(listed.last().unwrap().observation_seq, 66);
    assert!(
        listed
            .windows(2)
            .all(|pair| pair[0].observation_seq < pair[1].observation_seq)
    );
    let inspector = orch
        .context_inspector(
            ContextInspectorDraft {
                project_id: PROJECT,
                task_id: TASK,
                sections: &[],
            },
            &Redactor::empty(),
        )
        .expect("inspector aggregate");
    assert_eq!(inspector.cache.observation_count, 66);
    assert_eq!(inspector.cache.provider_reported_count, 1);
    assert_eq!(inspector.cache.estimated_count, 65);

    let task_after = orch.database().get_task(PROJECT, TASK).unwrap();
    assert_eq!(task_after.status, task_before.status);
    assert_eq!(task_after.version, task_before.version);
    assert_eq!(replay_len(&orch, PROJECT, TASK), event_count_before);
}

#[test]
fn context_inspector_returns_composition_cache_usage_savings_and_manual_rotation_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("inspector.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, &clock, PROJECT, TASK);
    let empty = Redactor::empty();

    orch.set_context_profile(
        ContextProfileDraft {
            scope: ProfileScope::Project,
            project_id: PROJECT,
            scope_id: PROJECT,
            profile: impkeeper_context::ContextProfileName::Coding,
            custom: None,
        },
        &clock,
        &empty,
    )
    .expect("set coding profile");
    let artifact_content = "INFO fixture tool output line retained for diagnostics\n";
    orch.retain_context_artifact(
        ContextArtifactDraft {
            project_id: PROJECT,
            task_id: TASK,
            artifact_id: "artifact-1",
            category: FilterCategory::Logs,
            representation: "text",
            content: artifact_content,
            expires_at: NOW + 1_000,
        },
        &clock,
        &empty,
    )
    .expect("retain artifact");
    record_observation(&mut orch, &clock, reported_measurement(), "owner").unwrap();
    record_observation(&mut orch, &clock, estimated_measurement(400), "owner").unwrap();
    let manual = orch
        .rotate_context(
            impkeeper_orchestrator::RotationDraft {
                project_id: PROJECT,
                task_id: TASK,
                reason: RotationReason::Manual,
                actor: "owner",
                note: Some("manual rotation requested"),
                resource: RotationResource {
                    tokens_before: 1_000,
                    tokens_after: 400,
                },
            },
            &clock,
            &empty,
        )
        .expect("manual rotation");
    assert_eq!(manual.rotation_seq, 1);
    for _ in 0..2 {
        orch.request_semantic_compression(
            CompressionRequestDraft {
                project_id: PROJECT,
                task_id: TASK,
                model: "fixture-model",
                action: "fixture-action",
                resource: RotationResource {
                    tokens_before: 500,
                    tokens_after: 300,
                },
            },
            &clock,
            &empty,
        )
        .expect("compression request");
    }

    let sections = vec![
        InspectorSectionDraft {
            kind: InspectorSectionKind::Rules,
            name: "rules-1",
            detail: "active project rules summary",
            token_estimate: Some(100),
        },
        InspectorSectionDraft {
            kind: InspectorSectionKind::Skills,
            name: "skills-1",
            detail: "loaded skills summary",
            token_estimate: Some(50),
        },
        InspectorSectionDraft {
            kind: InspectorSectionKind::Tools,
            name: "tools-1",
            detail: "authorized tool definitions summary",
            token_estimate: Some(200),
        },
        InspectorSectionDraft {
            kind: InspectorSectionKind::Deduplication,
            name: "dedup-1",
            detail: "duplicate lines folded",
            token_estimate: Some(10),
        },
        InspectorSectionDraft {
            kind: InspectorSectionKind::Retrieval,
            name: "retrieval-1",
            detail: "retrieved indexed section",
            token_estimate: Some(20),
        },
        InspectorSectionDraft {
            kind: InspectorSectionKind::Compression,
            name: "compression-1",
            detail: "deterministic compression pass",
            token_estimate: Some(30),
        },
        InspectorSectionDraft {
            kind: InspectorSectionKind::Usage,
            name: "usage-1",
            detail: "usage estimate versus provider report",
            token_estimate: Some(40),
        },
        InspectorSectionDraft {
            kind: InspectorSectionKind::Cache,
            name: "cache-1",
            detail: "prefix cache observations",
            token_estimate: Some(60),
        },
        InspectorSectionDraft {
            kind: InspectorSectionKind::Savings,
            name: "savings-1",
            detail: "fixture estimate of deducted tokens",
            token_estimate: Some(70),
        },
        InspectorSectionDraft {
            kind: InspectorSectionKind::Rotation,
            name: "rotation-1",
            detail: "manual rotation visible",
            token_estimate: Some(15),
        },
    ];
    let task_before = orch.database().get_task(PROJECT, TASK).unwrap();
    let events_before = replay_len(&orch, PROJECT, TASK);
    let rotations_before = orch.list_context_rotations(PROJECT, TASK).unwrap().len();
    let observations_before = orch.list_cache_observations(PROJECT, TASK).unwrap().len();

    let inspector = orch
        .context_inspector(
            ContextInspectorDraft {
                project_id: PROJECT,
                task_id: TASK,
                sections: &sections,
            },
            &empty,
        )
        .expect("inspector");
    let mut reversed = sections.clone();
    reversed.reverse();
    let inspector_reversed = orch
        .context_inspector(
            ContextInspectorDraft {
                project_id: PROJECT,
                task_id: TASK,
                sections: &reversed,
            },
            &empty,
        )
        .expect("inspector reversed");
    assert_eq!(inspector, inspector_reversed);

    let artifact_tokens = (artifact_content.len() as u64).div_ceil(4);
    let layers: Vec<(String, u64)> = inspector
        .composition
        .iter()
        .map(|entry| (entry.layer.clone(), entry.token_estimate))
        .collect();
    assert_eq!(
        layers,
        vec![
            ("rules".to_string(), 100),
            ("skills".to_string(), 50),
            ("tools".to_string(), 200),
            ("deduplication".to_string(), 10),
            ("retrieval".to_string(), 20),
            ("compression".to_string(), 30),
            ("usage".to_string(), 40),
            ("cache".to_string(), 60),
            ("savings".to_string(), 70),
            ("rotation".to_string(), 15),
            ("retained_artifacts".to_string(), artifact_tokens),
        ]
    );
    assert!(
        inspector
            .composition
            .iter()
            .all(|entry| entry.label == "estimate")
    );
    assert_eq!(inspector.sections.len(), 10);
    assert!(
        inspector
            .sections
            .iter()
            .all(|section| section.label == "estimate")
    );
    assert_eq!(
        inspector
            .sections
            .iter()
            .map(|section| section.kind)
            .collect::<Vec<_>>(),
        impkeeper_context::INSPECTOR_SECTION_KINDS
    );
    assert_eq!(
        inspector.profile,
        impkeeper_context::ContextProfileName::Coding
    );
    assert_eq!(
        inspector.profile_settings,
        impkeeper_context::builtin_profile_settings(impkeeper_context::ContextProfileName::Coding)
            .unwrap()
    );
    assert_eq!(inspector.compression_requests_used, 2);
    assert_eq!(inspector.rotation_reasons.len(), 1);
    assert_eq!(inspector.rotation_reasons[0].rotation_seq, 1);
    assert_eq!(inspector.rotation_reasons[0].reason, RotationReason::Manual);
    assert_eq!(inspector.rotation_reasons[0].actor, "owner");
    assert_eq!(inspector.rotation_reasons[0].tokens_before, 1_000);
    assert_eq!(inspector.rotation_reasons[0].tokens_after, 400);
    assert_eq!(
        inspector.usage.estimated_input_tokens,
        Some(595 + artifact_tokens)
    );
    assert_eq!(inspector.usage.estimate_label, "estimate");
    assert_eq!(inspector.usage.provider_reported_input_tokens, Some(100));
    assert_eq!(inspector.usage.provider_reported_count, 1);
    assert_eq!(inspector.usage.report_label, "provider_reported");
    assert_eq!(inspector.cache.observation_count, 2);
    assert_eq!(inspector.cache.provider_reported_count, 1);
    assert_eq!(inspector.cache.estimated_count, 1);
    assert_eq!(inspector.cache.cache_read_tokens, Some(60));
    assert_eq!(inspector.cache.cache_write_tokens, Some(20));
    assert_eq!(inspector.cache.uncached_input_tokens, Some(20));
    assert_eq!(inspector.cache.estimated_input_tokens, Some(400));
    assert_eq!(inspector.cache.cache_hit_rate_percent, Some(60));
    assert_eq!(inspector.estimated_savings.estimated_tokens_saved, Some(70));
    assert_eq!(inspector.estimated_savings.label, "fixture_estimate");
    assert!(inspector.estimated_savings.fixture_only);
    assert!(!inspector.estimated_savings.production_savings_claim);
    assert!(inspector.manual_rotation_supported);
    assert_eq!(
        inspector.contract_version,
        impkeeper_core::CONTEXT_ENGINE_CONTRACT_VERSION
    );

    let value = serde_json::to_value(&inspector).unwrap();
    let object = value.as_object().unwrap();
    let keys: Vec<&str> = object.keys().map(String::as_str).collect();
    for expected in [
        "project_id",
        "task_id",
        "contract_version",
        "composition",
        "sections",
        "profile",
        "profile_settings",
        "compression_requests_used",
        "rotation_reasons",
        "usage",
        "cache",
        "estimated_savings",
        "manual_rotation_supported",
        "compression_signals",
        "compression_saturations",
    ] {
        assert!(keys.contains(&expected), "missing {expected}");
    }
    assert_eq!(keys.len(), 15);
    let serialized = serde_json::to_string(&inspector).unwrap();
    for forbidden in [
        "hidden_reasoning",
        "chain_of_thought",
        "reasoning_handle",
        "provider_session_id",
        "cache_key",
        "internal_prompt",
    ] {
        assert!(!serialized.contains(forbidden), "contains {forbidden}");
    }

    // The complete inspector payload is redaction-checked: a secret matching a
    // stored rotation actor, resolved profile name, section name or section
    // detail refuses the inspector instead of returning it.
    let inspector_draft = ContextInspectorDraft {
        project_id: PROJECT,
        task_id: TASK,
        sections: &sections,
    };
    for secret in ["owner", "coding", "rules-1", "active project rules summary"] {
        let secret_redactor = Redactor::new([secret]).unwrap();
        assert_eq!(
            error_label(orch.context_inspector(inspector_draft, &secret_redactor)),
            "context_inspector_redaction",
            "stored/section field {secret} must be redaction-checked"
        );
    }
    let mut inspector_value = serde_json::to_value(&inspector).unwrap();
    inspector_value
        .as_object_mut()
        .unwrap()
        .insert("unexpected_field".to_string(), Value::Bool(true));
    assert!(
        serde_json::from_value::<impkeeper_orchestrator::ContextInspector>(inspector_value)
            .is_err()
    );
    let mut section_value = serde_json::to_value(&inspector.sections[0]).unwrap();
    section_value
        .as_object_mut()
        .unwrap()
        .insert("unexpected_field".to_string(), Value::Bool(true));
    assert!(
        serde_json::from_value::<impkeeper_orchestrator::InspectorSection>(section_value).is_err()
    );

    // Inspection changes nothing: task, events, rotations and observations
    // stay identical.
    let task_after = orch.database().get_task(PROJECT, TASK).unwrap();
    assert_eq!(task_after.status, task_before.status);
    assert_eq!(task_after.version, task_before.version);
    assert_eq!(replay_len(&orch, PROJECT, TASK), events_before);
    assert_eq!(
        orch.list_context_rotations(PROJECT, TASK).unwrap().len(),
        rotations_before
    );
    assert_eq!(
        orch.list_cache_observations(PROJECT, TASK).unwrap().len(),
        observations_before
    );
}

#[test]
fn context_inspector_rejects_invalid_sections_and_canary_content_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("inspector-refusal.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, &clock, PROJECT, TASK);
    let empty = Redactor::empty();

    let bad_shape = [
        (
            InspectorSectionDraft {
                kind: InspectorSectionKind::Rules,
                name: "bad name",
                detail: "detail",
                token_estimate: None,
            },
            "context_inspector_input",
        ),
        (
            InspectorSectionDraft {
                kind: InspectorSectionKind::Rules,
                name: "rules-1",
                detail: "",
                token_estimate: None,
            },
            "context_inspector_input",
        ),
        (
            InspectorSectionDraft {
                kind: InspectorSectionKind::Rules,
                name: "rules-1",
                detail: "line\nbreak",
                token_estimate: None,
            },
            "context_inspector_input",
        ),
        (
            InspectorSectionDraft {
                kind: InspectorSectionKind::Rules,
                name: "rules-1",
                detail: "detail",
                token_estimate: Some(MAX_INSPECTOR_TOKEN_ESTIMATE + 1),
            },
            "context_inspector_input",
        ),
    ];
    for (section, expected) in bad_shape {
        assert_eq!(
            error_label(orch.context_inspector(
                ContextInspectorDraft {
                    project_id: PROJECT,
                    task_id: TASK,
                    sections: &[section],
                },
                &empty
            )),
            expected
        );
    }
    let duplicate = [
        InspectorSectionDraft {
            kind: InspectorSectionKind::Rules,
            name: "same",
            detail: "one",
            token_estimate: None,
        },
        InspectorSectionDraft {
            kind: InspectorSectionKind::Rules,
            name: "same",
            detail: "two",
            token_estimate: None,
        },
    ];
    assert_eq!(
        error_label(orch.context_inspector(
            ContextInspectorDraft {
                project_id: PROJECT,
                task_id: TASK,
                sections: &duplicate,
            },
            &empty
        )),
        "context_inspector_input"
    );
    let many: Vec<(String, String)> = (0..=MAX_INSPECTOR_SECTIONS)
        .map(|index| (format!("name-{index}"), format!("detail {index}")))
        .collect();
    let many_sections: Vec<InspectorSectionDraft<'_>> = many
        .iter()
        .map(|(name, detail)| InspectorSectionDraft {
            kind: InspectorSectionKind::Tools,
            name: name.as_str(),
            detail: detail.as_str(),
            token_estimate: Some(1),
        })
        .collect();
    assert_eq!(
        error_label(orch.context_inspector(
            ContextInspectorDraft {
                project_id: PROJECT,
                task_id: TASK,
                sections: &many_sections,
            },
            &empty
        )),
        "context_inspector_input"
    );
    assert_eq!(
        error_label(orch.context_inspector(
            ContextInspectorDraft {
                project_id: PROJECT,
                task_id: "missing-task",
                sections: &[],
            },
            &empty
        )),
        "task_not_found"
    );
    assert_eq!(
        error_label(orch.context_inspector(
            ContextInspectorDraft {
                project_id: OTHER,
                task_id: TASK,
                sections: &[],
            },
            &empty
        )),
        "project_mismatch"
    );
    assert_eq!(
        error_label(orch.context_inspector(
            ContextInspectorDraft {
                project_id: "bad project",
                task_id: TASK,
                sections: &[],
            },
            &empty
        )),
        "context_identity"
    );

    let canary_section = [InspectorSectionDraft {
        kind: InspectorSectionKind::Rules,
        name: "rules-canary",
        detail: CANARY,
        token_estimate: Some(1),
    }];
    let canary_redactor = Redactor::new([CANARY]).unwrap();
    let canary_draft = ContextInspectorDraft {
        project_id: PROJECT,
        task_id: TASK,
        sections: &canary_section,
    };
    assert_eq!(
        error_label(orch.context_inspector(canary_draft, &canary_redactor)),
        "context_inspector_redaction"
    );
    assert_eq!(
        error_label(orch.context_inspector(canary_draft, &FailingRedactor)),
        "context_inspector_redaction"
    );
    assert_eq!(
        error_label(orch.context_inspector(canary_draft, &ChangingRedactor)),
        "context_inspector_redaction"
    );
    assert!(!db_contains(&db_path, CANARY));
    // Valid content with a non-matching redactor still succeeds and changes
    // nothing in storage.
    let valid = [InspectorSectionDraft {
        kind: InspectorSectionKind::Rules,
        name: "rules-1",
        detail: "active rules summary",
        token_estimate: Some(5),
    }];
    assert!(
        orch.context_inspector(
            ContextInspectorDraft {
                project_id: PROJECT,
                task_id: TASK,
                sections: &valid,
            },
            &canary_redactor
        )
        .is_ok()
    );
}

#[test]
fn cache_reuse_decision_refuses_authority_changes_before_matching_prefix() {
    let digest = |seed: char| std::iter::repeat_n(seed, 64).collect::<String>();
    let base = CacheReuseInput {
        cached_prefix_sha256: digest('a'),
        current_prefix_sha256: digest('a'),
        cached_instructions_sha256: digest('b'),
        current_instructions_sha256: digest('b'),
        cached_rules_sha256: digest('c'),
        current_rules_sha256: digest('c'),
        cached_permissions_sha256: digest('d'),
        current_permissions_sha256: digest('d'),
    };
    assert_eq!(
        check_cache_reuse(&base).unwrap().label,
        "cache_reuse_allowed"
    );
    let mut changed = base.clone();
    changed.current_permissions_sha256 = digest('e');
    changed.current_rules_sha256 = digest('e');
    changed.current_instructions_sha256 = digest('e');
    assert_eq!(
        check_cache_reuse(&changed).unwrap().label,
        "cache_instructions_changed"
    );
    changed.current_instructions_sha256 = digest('b');
    assert_eq!(
        check_cache_reuse(&changed).unwrap().label,
        "cache_rules_changed"
    );
    changed.current_rules_sha256 = digest('c');
    assert_eq!(
        check_cache_reuse(&changed).unwrap().label,
        "cache_permissions_changed"
    );
    changed.current_permissions_sha256 = digest('d');
    changed.current_prefix_sha256 = digest('f');
    let decision = check_cache_reuse(&changed).unwrap();
    assert_eq!(decision.label, "cache_prefix_changed");
    assert!(!decision.reusable);
}

#[test]
fn context_inspector_keeps_null_provider_values_and_floors_aggregate_hit_rate() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("inspector-null.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, &clock, PROJECT, TASK);
    let empty = Redactor::empty();
    let digest = stable_digest();

    let empty_inspector = orch
        .context_inspector(
            ContextInspectorDraft {
                project_id: PROJECT,
                task_id: TASK,
                sections: &[],
            },
            &empty,
        )
        .expect("empty inspector");
    assert_eq!(empty_inspector.composition, vec![]);
    assert_eq!(empty_inspector.sections, vec![]);
    assert_eq!(empty_inspector.usage.estimated_input_tokens, None);
    assert_eq!(empty_inspector.usage.provider_reported_input_tokens, None);
    assert_eq!(empty_inspector.usage.provider_reported_count, 0);
    assert_eq!(empty_inspector.cache.observation_count, 0);
    assert_eq!(empty_inspector.cache.provider_reported_count, 0);
    assert_eq!(empty_inspector.cache.estimated_count, 0);
    assert_eq!(empty_inspector.cache.cache_read_tokens, None);
    assert_eq!(empty_inspector.cache.cache_write_tokens, None);
    assert_eq!(empty_inspector.cache.uncached_input_tokens, None);
    assert_eq!(empty_inspector.cache.estimated_input_tokens, None);
    assert_eq!(empty_inspector.cache.cache_hit_rate_percent, None);
    assert_eq!(
        empty_inspector.estimated_savings.estimated_tokens_saved,
        None
    );

    record_observation(&mut orch, &clock, estimated_measurement(400), "owner")
        .expect("estimated only");
    let estimated_inspector = orch
        .context_inspector(
            ContextInspectorDraft {
                project_id: PROJECT,
                task_id: TASK,
                sections: &[],
            },
            &empty,
        )
        .expect("estimated inspector");
    assert_eq!(
        estimated_inspector.usage.provider_reported_input_tokens,
        None
    );
    assert_eq!(estimated_inspector.usage.provider_reported_count, 0);
    assert_eq!(estimated_inspector.cache.cache_read_tokens, None);
    assert_eq!(estimated_inspector.cache.cache_write_tokens, None);
    assert_eq!(estimated_inspector.cache.uncached_input_tokens, None);
    assert_eq!(estimated_inspector.cache.estimated_input_tokens, Some(400));
    assert_eq!(estimated_inspector.cache.cache_hit_rate_percent, None);
    assert_eq!(estimated_inspector.cache.estimated_count, 1);

    let zero_read = orch
        .record_cache_observation(
            CacheObservationDraft {
                project_id: PROJECT,
                task_id: TASK,
                actor: "owner",
                prefix_sha256: &digest,
                measurement: CacheMeasurementInput {
                    reported: Some(ProviderCacheReport {
                        cache_read_tokens: 0,
                        cache_write_tokens: 5,
                        uncached_input_tokens: 5,
                    }),
                    estimated_input_tokens: None,
                },
            },
            &clock,
            &empty,
        )
        .expect("zero-read report");
    assert_eq!(zero_read.cache_read_tokens, Some(0));
    assert_eq!(zero_read.cache_hit_rate_percent, Some(0));
    let zero_read_inspector = orch
        .context_inspector(
            ContextInspectorDraft {
                project_id: PROJECT,
                task_id: TASK,
                sections: &[],
            },
            &empty,
        )
        .expect("zero-read inspector");
    assert_eq!(
        zero_read_inspector.usage.provider_reported_input_tokens,
        Some(10)
    );
    assert_eq!(zero_read_inspector.usage.provider_reported_count, 1);
    assert_eq!(zero_read_inspector.cache.cache_read_tokens, Some(0));
    assert_eq!(zero_read_inspector.cache.cache_write_tokens, Some(5));
    assert_eq!(zero_read_inspector.cache.uncached_input_tokens, Some(5));
    assert_eq!(zero_read_inspector.cache.estimated_input_tokens, Some(400));
    assert_eq!(zero_read_inspector.cache.cache_hit_rate_percent, Some(0));

    orch.record_cache_observation(
        CacheObservationDraft {
            project_id: PROJECT,
            task_id: TASK,
            actor: "owner",
            prefix_sha256: &digest,
            measurement: CacheMeasurementInput {
                reported: Some(ProviderCacheReport {
                    cache_read_tokens: 1,
                    cache_write_tokens: 2,
                    uncached_input_tokens: 3,
                }),
                estimated_input_tokens: None,
            },
        },
        &clock,
        &empty,
    )
    .expect("second report");
    let aggregate_inspector = orch
        .context_inspector(
            ContextInspectorDraft {
                project_id: PROJECT,
                task_id: TASK,
                sections: &[],
            },
            &empty,
        )
        .expect("aggregate inspector");
    // Aggregate totals: read 1, write 7, uncached 8 -> 16 reported input
    // tokens; hit rate floor(1 * 100 / 16) = 6.
    assert_eq!(
        aggregate_inspector.usage.provider_reported_input_tokens,
        Some(16)
    );
    assert_eq!(aggregate_inspector.usage.provider_reported_count, 2);
    assert_eq!(aggregate_inspector.cache.cache_read_tokens, Some(1));
    assert_eq!(aggregate_inspector.cache.cache_write_tokens, Some(7));
    assert_eq!(aggregate_inspector.cache.uncached_input_tokens, Some(8));
    assert_eq!(aggregate_inspector.cache.cache_hit_rate_percent, Some(6));
    let listed = orch.list_cache_observations(PROJECT, TASK).unwrap();
    assert_eq!(listed.len(), 3);
    assert_eq!(listed[1].observation_seq, 2);
    assert_eq!(listed[1].cache_read_tokens, Some(0));
    assert_eq!(listed[1].cache_hit_rate_percent, Some(0));
}

#[test]
fn stable_prefix_digest_rejects_out_of_bounds_serialized_context() {
    let ordered = OrderedContext {
        order: vec![],
        serialized: "short".to_string(),
        stable_prefix_bytes: 6,
        cache_control: CacheControlKind::ExplicitPrefix,
    };
    assert_eq!(
        storage_label(impkeeper_orchestrator::context_stable_prefix_sha256(
            &ordered
        )),
        "context_cache_input"
    );
}
