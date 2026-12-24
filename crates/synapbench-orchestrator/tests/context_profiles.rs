use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::Value;
use synapbench_context::{
    CONTEXT_PROFILE_NAMES, ContextProfileName, ProfileScope, ProfileSettings,
    builtin_profile_settings, profile_settings_for,
};
use synapbench_core::clock::FixedClock;
use synapbench_core::ids::DeterministicRandom;
use synapbench_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use synapbench_orchestrator::{ContextProfileDraft, Orchestrator, OrchestratorError};
use synapbench_storage::{CONTEXT_PROFILE_SCHEMA_REASON, MIGRATIONS, ReplayOutcome, StorageError};

const PROJECT: &str = "project";
const OTHER: &str = "other-project";
const TASK: &str = "task-1";
const AGENT: &str = "agent-1";
const NOW: i64 = 1_767_225_600;
const CANARY: &str = "fixture-context-profiles-canary-wp07";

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

fn make_settings(
    filtering: bool,
    retrieval: bool,
    compression: bool,
    external: bool,
    pressure: u8,
) -> ProfileSettings {
    ProfileSettings {
        deterministic_filtering: filtering,
        selective_retrieval: retrieval,
        semantic_compression: compression,
        allow_external_processing: external,
        max_pressure_percent: pressure,
        preserve_mandatory_context: true,
        preserve_diagnostics_exactly: true,
        require_authority_checks: true,
    }
}

fn set_profile(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    scope: ProfileScope,
    project: &str,
    scope_id: &str,
    profile: ContextProfileName,
    custom: Option<ProfileSettings>,
) -> Result<synapbench_storage::ContextProfileRecord, OrchestratorError> {
    orch.set_context_profile(
        ContextProfileDraft {
            scope,
            project_id: project,
            scope_id,
            profile,
            custom,
        },
        clock,
        &Redactor::empty(),
    )
}

struct FailingRedactor;

impl PayloadRedactor for FailingRedactor {
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Err(RedactionError::Failed)
    }
}

fn replay_len(orch: &Orchestrator, task: &str) -> usize {
    match orch.database().replay(PROJECT, task, None).expect("replay") {
        ReplayOutcome::Events(page) => page.events.len(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

#[test]
fn context_profile_schema_fails_closed_on_schema_18_and_upgrades_without_backfill() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("legacy.sqlite");
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 18) {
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
    drop(raw);

    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut orch =
        Orchestrator::from_database(synapbench_storage::Database::open(&db_path).unwrap());
    assert_eq!(orch.database().schema_version().unwrap(), 18);
    assert!(orch.database().has_context_engine_schema().unwrap());
    assert!(!orch.database().has_context_profile_schema().unwrap());
    let draft = ContextProfileDraft {
        scope: ProfileScope::Global,
        project_id: "global",
        scope_id: "global",
        profile: ContextProfileName::LocalOnly,
        custom: None,
    };
    assert_eq!(
        error_label(orch.set_context_profile(draft, &clock, &redactor)),
        CONTEXT_PROFILE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.resolve_context_profile(PROJECT, "task-1", None)),
        CONTEXT_PROFILE_SCHEMA_REASON
    );
    assert_eq!(
        storage_label(
            orch.database_mut()
                .set_context_profile(draft, &clock, &redactor)
        ),
        CONTEXT_PROFILE_SCHEMA_REASON
    );

    let applied = orch.database_mut().migrate(&clock).unwrap();
    assert_eq!(applied.len(), 17);
    assert_eq!(applied[0].name, "0019_context_profiles");
    assert_eq!(applied[1].name, "0020_context_inspector_cache");
    assert_eq!(applied[2].name, "0021_project_knowledge");
    assert_eq!(applied[3].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[4].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[5].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[6].name, "0025_knowledge_telemetry");
    assert_eq!(applied[7].name, "0026_extensions");
    assert_eq!(applied[9].name, "0028_extension_workers");
    assert_eq!(applied[10].version, 29);
    assert_eq!(applied[10].name, "0029_extension_hooks_workflows");
    assert_eq!(orch.database().schema_version().unwrap(), 35);
    assert!(orch.database().has_context_engine_schema().unwrap());
    assert!(orch.database().has_context_profile_schema().unwrap());
    let task = orch
        .database()
        .get_task(PROJECT, "task-1")
        .expect("legacy task survives");
    assert_eq!(task.version, 1);
    let resolved = orch
        .resolve_context_profile(PROJECT, "task-1", None)
        .expect("resolve after upgrade");
    assert_eq!(resolved.profile, ContextProfileName::Automatic);
    assert!(resolved.sources.is_empty());
    assert_eq!(resolved.settings, ProfileSettings::baseline());
    // Existing context-engine tables keep working on schema 19.
    assert_eq!(
        orch.compression_request_state(PROJECT, "task-1")
            .expect("existing context gate"),
        0
    );

    // A missing table also fails closed instead of reading or writing.
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch("DROP TABLE context_profiles").unwrap();
    drop(conn);
    let mut broken =
        Orchestrator::from_database(synapbench_storage::Database::open(&db_path).unwrap());
    assert!(!broken.database().has_context_profile_schema().unwrap());
    assert_eq!(
        error_label(broken.set_context_profile(draft, &clock, &redactor)),
        CONTEXT_PROFILE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(broken.resolve_context_profile(PROJECT, "task-1", None)),
        CONTEXT_PROFILE_SCHEMA_REASON
    );
    drop(broken);

    // A column-drifted `context_profiles` table also fails closed instead of
    // leaking a raw SQLite error.
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch("CREATE TABLE context_profiles (scope TEXT, project_id TEXT)")
        .unwrap();
    drop(raw);
    let mut drifted =
        Orchestrator::from_database(synapbench_storage::Database::open(&db_path).unwrap());
    assert_eq!(
        storage_label(drifted.database().has_context_profile_schema()),
        CONTEXT_PROFILE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drifted.set_context_profile(draft, &clock, &redactor)),
        CONTEXT_PROFILE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drifted.resolve_context_profile(PROJECT, "task-1", None)),
        CONTEXT_PROFILE_SCHEMA_REASON
    );
}

#[test]
fn all_ten_profiles_are_storable_and_custom_requires_settings() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("profiles.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, &clock, PROJECT, TASK);

    for name in CONTEXT_PROFILE_NAMES {
        let custom = if name == ContextProfileName::Custom {
            Some(make_settings(true, false, true, false, 55))
        } else {
            None
        };
        let record = set_profile(
            &mut orch,
            &clock,
            ProfileScope::Global,
            "global",
            "global",
            name,
            custom,
        )
        .expect("set profile");
        assert_eq!(record.profile, name);
        let resolved = orch.resolve_context_profile(PROJECT, TASK, None).unwrap();
        assert_eq!(resolved.profile, name);
        assert_eq!(resolved.sources, vec![ProfileScope::Global]);
        if name == ContextProfileName::Custom {
            assert_eq!(
                resolved.settings,
                make_settings(true, false, true, false, 55)
            );
        } else {
            assert_eq!(resolved.settings, builtin_profile_settings(name).unwrap());
        }
    }
    assert_eq!(
        error_label(set_profile(
            &mut orch,
            &clock,
            ProfileScope::Global,
            "global",
            "global",
            ContextProfileName::Custom,
            None,
        )),
        "context_profile_settings"
    );
    assert_eq!(
        error_label(set_profile(
            &mut orch,
            &clock,
            ProfileScope::Global,
            "global",
            "global",
            ContextProfileName::Balanced,
            Some(make_settings(true, true, true, true, 60)),
        )),
        "context_profile_settings"
    );
    assert_eq!(
        error_label(set_profile(
            &mut orch,
            &clock,
            ProfileScope::Global,
            "global",
            "global",
            ContextProfileName::Custom,
            Some(make_settings(true, true, true, true, 0)),
        )),
        "context_profile_settings"
    );
    let mut weak = make_settings(true, false, true, false, 55);
    weak.require_authority_checks = false;
    assert_eq!(
        error_label(set_profile(
            &mut orch,
            &clock,
            ProfileScope::Global,
            "global",
            "global",
            ContextProfileName::Custom,
            Some(weak),
        )),
        "context_profile_weakening"
    );
}

#[test]
fn profiles_apply_at_four_scopes_with_narrowing_and_strictest_intersection() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("scopes.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, &clock, PROJECT, TASK);
    let task_before = orch.database().get_task(PROJECT, TASK).unwrap();
    let events_before = replay_len(&orch, TASK);

    set_profile(
        &mut orch,
        &clock,
        ProfileScope::Global,
        "global",
        "global",
        ContextProfileName::Automatic,
        None,
    )
    .unwrap();
    set_profile(
        &mut orch,
        &clock,
        ProfileScope::Project,
        PROJECT,
        PROJECT,
        ContextProfileName::Balanced,
        None,
    )
    .unwrap();
    set_profile(
        &mut orch,
        &clock,
        ProfileScope::Agent,
        PROJECT,
        AGENT,
        ContextProfileName::Balanced,
        None,
    )
    .unwrap();
    let task_settings = make_settings(true, true, true, true, 80);
    set_profile(
        &mut orch,
        &clock,
        ProfileScope::Task,
        PROJECT,
        TASK,
        ContextProfileName::Custom,
        Some(task_settings),
    )
    .unwrap();
    let resolved = orch
        .resolve_context_profile(PROJECT, TASK, Some(AGENT))
        .unwrap();
    assert_eq!(
        resolved.sources,
        vec![
            ProfileScope::Global,
            ProfileScope::Project,
            ProfileScope::Agent,
            ProfileScope::Task
        ]
    );
    assert_eq!(resolved.profile, ContextProfileName::Custom);
    assert_eq!(resolved.settings, task_settings);

    // Without the optional agent id the agent row does not contribute.
    let without_agent = orch.resolve_context_profile(PROJECT, TASK, None).unwrap();
    assert_eq!(
        without_agent.sources,
        vec![
            ProfileScope::Global,
            ProfileScope::Project,
            ProfileScope::Task
        ]
    );

    // Narrowing a broader scope after narrower rows exist still yields the
    // strictest intersection at read time: the project LocalOnly row blocks
    // external processing for agent/task rows that were stored earlier.
    set_profile(
        &mut orch,
        &clock,
        ProfileScope::Project,
        PROJECT,
        PROJECT,
        ContextProfileName::LocalOnly,
        None,
    )
    .unwrap();
    let narrowed = orch
        .resolve_context_profile(PROJECT, TASK, Some(AGENT))
        .unwrap();
    assert!(!narrowed.settings.allow_external_processing);
    assert_eq!(narrowed.settings.max_pressure_percent, 80);

    // A project row that tries to re-enable what the global row disabled is
    // refused before any write.
    set_profile(
        &mut orch,
        &clock,
        ProfileScope::Global,
        "global",
        "global",
        ContextProfileName::LocalOnly,
        None,
    )
    .unwrap();
    assert_eq!(
        error_label(set_profile(
            &mut orch,
            &clock,
            ProfileScope::Project,
            PROJECT,
            PROJECT,
            ContextProfileName::Balanced,
            None,
        )),
        "context_profile_weakening"
    );
    // The stored project row is unchanged (still LocalOnly).
    let stored_after_refusal = orch.resolve_context_profile(PROJECT, TASK, None).unwrap();
    assert!(!stored_after_refusal.settings.allow_external_processing);

    // Pressure ceiling and invariant weakening are refused too.
    let tight = make_settings(true, true, true, false, 70);
    set_profile(
        &mut orch,
        &clock,
        ProfileScope::Project,
        PROJECT,
        PROJECT,
        ContextProfileName::Custom,
        Some(tight),
    )
    .unwrap();
    assert_eq!(
        error_label(set_profile(
            &mut orch,
            &clock,
            ProfileScope::Project,
            PROJECT,
            PROJECT,
            ContextProfileName::Balanced,
            None,
        )),
        "context_profile_weakening"
    );
    let mut weak = tight;
    weak.preserve_diagnostics_exactly = false;
    assert_eq!(
        error_label(set_profile(
            &mut orch,
            &clock,
            ProfileScope::Project,
            PROJECT,
            PROJECT,
            ContextProfileName::Custom,
            Some(weak),
        )),
        "context_profile_weakening"
    );
    // A narrower scope cannot raise the pressure ceiling above the current
    // intersection (project tight sets 70).
    let looser = make_settings(true, false, false, false, 71);
    assert_eq!(
        error_label(set_profile(
            &mut orch,
            &clock,
            ProfileScope::Agent,
            PROJECT,
            AGENT,
            ContextProfileName::Custom,
            Some(looser),
        )),
        "context_profile_weakening"
    );

    // Scope/key validation and task existence.
    assert_eq!(
        error_label(set_profile(
            &mut orch,
            &clock,
            ProfileScope::Project,
            PROJECT,
            OTHER,
            ContextProfileName::LocalOnly,
            None,
        )),
        "context_profile_scope"
    );
    assert_eq!(
        error_label(set_profile(
            &mut orch,
            &clock,
            ProfileScope::Global,
            PROJECT,
            "global",
            ContextProfileName::LocalOnly,
            None,
        )),
        "context_profile_scope"
    );
    assert_eq!(
        error_label(set_profile(
            &mut orch,
            &clock,
            ProfileScope::Task,
            PROJECT,
            "missing-task",
            ContextProfileName::LocalOnly,
            None,
        )),
        "task_not_found"
    );
    assert_eq!(
        error_label(set_profile(
            &mut orch,
            &clock,
            ProfileScope::Agent,
            PROJECT,
            "bad id",
            ContextProfileName::LocalOnly,
            None,
        )),
        "context_identity"
    );
    assert_eq!(
        error_label(orch.resolve_context_profile(OTHER, TASK, None)),
        "project_mismatch"
    );
    assert_eq!(
        error_label(orch.resolve_context_profile(PROJECT, TASK, Some("bad id"))),
        "context_identity"
    );

    let task_after = orch.database().get_task(PROJECT, TASK).unwrap();
    assert_eq!(task_before, task_after);
    assert_eq!(replay_len(&orch, TASK), events_before);
}

#[test]
fn profile_redaction_fails_closed_without_rows_wal_or_output_traces() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("redaction.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, &clock, PROJECT, TASK);
    let canary_redactor = Redactor::new([CANARY]).unwrap();
    let settings_redactor = Redactor::new(["60"]).unwrap();

    let canary_draft = ContextProfileDraft {
        scope: ProfileScope::Project,
        project_id: CANARY,
        scope_id: CANARY,
        profile: ContextProfileName::LocalOnly,
        custom: None,
    };
    assert_eq!(
        error_label(orch.set_context_profile(canary_draft, &clock, &canary_redactor)),
        "context_profile_redaction"
    );
    assert!(!db_contains(&db_path, CANARY));

    let agent_draft = ContextProfileDraft {
        scope: ProfileScope::Agent,
        project_id: PROJECT,
        scope_id: AGENT,
        profile: ContextProfileName::LocalOnly,
        custom: None,
    };
    let identity_redactor = Redactor::new([AGENT]).unwrap();
    assert_eq!(
        error_label(orch.set_context_profile(agent_draft, &clock, &identity_redactor)),
        "context_profile_redaction"
    );
    let failing_draft = ContextProfileDraft {
        scope: ProfileScope::Global,
        project_id: "global",
        scope_id: "global",
        profile: ContextProfileName::Automatic,
        custom: None,
    };
    assert_eq!(
        error_label(orch.set_context_profile(failing_draft, &clock, &FailingRedactor)),
        "context_profile_redaction"
    );
    let settings_draft = ContextProfileDraft {
        scope: ProfileScope::Task,
        project_id: PROJECT,
        scope_id: TASK,
        profile: ContextProfileName::Custom,
        custom: Some(make_settings(true, true, true, false, 60)),
    };
    assert_eq!(
        error_label(orch.set_context_profile(settings_draft, &clock, &settings_redactor)),
        "context_profile_redaction"
    );
    let resolved = orch
        .resolve_context_profile(PROJECT, TASK, Some(AGENT))
        .unwrap();
    assert!(resolved.sources.is_empty());
    assert_eq!(resolved.settings, ProfileSettings::baseline());
    let serialized = serde_json::to_string(&resolved).unwrap();
    assert!(!serialized.contains(CANARY));
    assert!(!db_contains(&db_path, CANARY));

    // A successful write still never persists the raw canary-shaped input.
    let record = set_profile(
        &mut orch,
        &clock,
        ProfileScope::Task,
        PROJECT,
        TASK,
        ContextProfileName::LocalOnly,
        None,
    )
    .unwrap();
    let record_json = serde_json::to_string(&record).unwrap();
    assert!(!record_json.contains(CANARY));
    assert!(!db_contains(&db_path, CANARY));
    assert_eq!(
        record.settings,
        profile_settings_for(ContextProfileName::LocalOnly, None).unwrap()
    );
}

#[test]
fn compression_labels_are_reachable_in_order_through_the_orchestrator_boundary() {
    use synapbench_context::{
        COMPRESSION_CANDIDATE_ORDER, CompressionCandidate, CompressionCandidateKind,
        CompressionEvaluationInput, CompressionSensitivity, evaluate_compression,
    };

    let candidates = |latency: u64, cost: u64, loss: u8| -> Vec<CompressionCandidate> {
        COMPRESSION_CANDIDATE_ORDER
            .into_iter()
            .map(|kind| CompressionCandidate {
                kind,
                latency_ms: latency,
                cost_micros: cost,
                loss_risk_percent: loss,
            })
            .collect()
    };
    let base = || CompressionEvaluationInput {
        local_only_project: false,
        profile_allow_external_processing: true,
        cloud_route_authorized: true,
        sensitivity: CompressionSensitivity::Internal,
        density_percent: 80,
        reuse_percent: 10,
        latency_budget_ms: 1_000,
        cost_budget_micros: 1_000,
        candidates: candidates(10, 5, 5),
    };
    let reason = |input: &CompressionEvaluationInput, kind: CompressionCandidateKind| {
        evaluate_compression(input)
            .expect("evaluate")
            .assessments
            .into_iter()
            .find(|assessment| assessment.kind == kind)
            .and_then(|assessment| assessment.skip_reason)
            .unwrap_or_default()
    };

    let evaluation = evaluate_compression(&base()).expect("base");
    assert_eq!(evaluation.applied_count, 5);
    assert_eq!(evaluation.external_requests_issued, 0);

    let mut local_only = base();
    local_only.local_only_project = true;
    assert_eq!(
        reason(
            &local_only,
            CompressionCandidateKind::InexpensiveAuthorizedCloud
        ),
        "local_only_external_blocked"
    );
    assert_eq!(
        reason(&local_only, CompressionCandidateKind::CurrentTaskModel),
        "local_only_external_blocked"
    );
    assert_eq!(
        reason(&local_only, CompressionCandidateKind::Extractive),
        ""
    );

    let mut profile_blocked = base();
    profile_blocked.profile_allow_external_processing = false;
    assert_eq!(
        reason(&profile_blocked, CompressionCandidateKind::CurrentTaskModel),
        "profile_external_processing_blocked"
    );

    let mut unauthorized = base();
    unauthorized.cloud_route_authorized = false;
    assert_eq!(
        reason(
            &unauthorized,
            CompressionCandidateKind::InexpensiveAuthorizedCloud
        ),
        "compression_route_unauthorized"
    );

    let mut confidential = base();
    confidential.sensitivity = CompressionSensitivity::Confidential;
    assert_eq!(
        reason(&confidential, CompressionCandidateKind::CurrentTaskModel),
        "compression_sensitivity_blocked"
    );

    let mut low_density = base();
    low_density.density_percent = 39;
    assert_eq!(
        reason(&low_density, CompressionCandidateKind::Extractive),
        "compression_insufficient_benefit"
    );

    let mut slow = base();
    slow.latency_budget_ms = 5;
    assert_eq!(
        reason(&slow, CompressionCandidateKind::Extractive),
        "compression_latency_exceeded"
    );

    let mut costly = base();
    costly.cost_budget_micros = 4;
    assert_eq!(
        reason(&costly, CompressionCandidateKind::Extractive),
        "compression_cost_exceeded"
    );

    let mut risky = base();
    risky.candidates = candidates(10, 5, 31);
    assert_eq!(
        reason(&risky, CompressionCandidateKind::Extractive),
        "compression_loss_risk_too_high"
    );

    let mut reused = base();
    reused.reuse_percent = 70;
    reused.candidates = candidates(10, 5, 11);
    assert_eq!(
        reason(&reused, CompressionCandidateKind::Extractive),
        "compression_loss_risk_too_high"
    );
}

#[test]
fn same_scope_replacement_redaction_rollback_and_task_project_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("replacement.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, &clock, PROJECT, TASK);

    set_profile(
        &mut orch,
        &clock,
        ProfileScope::Global,
        "global",
        "global",
        ContextProfileName::Automatic,
        None,
    )
    .unwrap();
    let tight = make_settings(true, false, true, false, 80);
    set_profile(
        &mut orch,
        &clock,
        ProfileScope::Project,
        PROJECT,
        PROJECT,
        ContextProfileName::Custom,
        Some(tight),
    )
    .unwrap();
    // Replacing the same scope is checked against broader rows only, so a
    // wider same-scope row is accepted while the global row permits it.
    let wider = make_settings(true, true, true, true, 85);
    set_profile(
        &mut orch,
        &clock,
        ProfileScope::Project,
        PROJECT,
        PROJECT,
        ContextProfileName::Custom,
        Some(wider),
    )
    .unwrap();
    let resolved = orch.resolve_context_profile(PROJECT, TASK, None).unwrap();
    assert_eq!(resolved.settings, wider);

    // A redaction failure leaves the existing same-scope row intact.
    let project_redactor = Redactor::new([PROJECT]).unwrap();
    let replaced = ContextProfileDraft {
        scope: ProfileScope::Project,
        project_id: PROJECT,
        scope_id: PROJECT,
        profile: ContextProfileName::LocalOnly,
        custom: None,
    };
    assert_eq!(
        error_label(orch.set_context_profile(replaced, &clock, &project_redactor)),
        "context_profile_redaction"
    );
    let after_redaction = orch.resolve_context_profile(PROJECT, TASK, None).unwrap();
    assert_eq!(after_redaction.settings, wider);

    // Task scope validates task existence and project ownership before any
    // write.
    let mismatch = ContextProfileDraft {
        scope: ProfileScope::Task,
        project_id: OTHER,
        scope_id: TASK,
        profile: ContextProfileName::LocalOnly,
        custom: None,
    };
    assert_eq!(
        error_label(orch.set_context_profile(mismatch, &clock, &Redactor::empty())),
        "project_mismatch"
    );
    let missing = ContextProfileDraft {
        scope: ProfileScope::Task,
        project_id: PROJECT,
        scope_id: "missing-task",
        profile: ContextProfileName::LocalOnly,
        custom: None,
    };
    assert_eq!(
        error_label(orch.set_context_profile(missing, &clock, &Redactor::empty())),
        "task_not_found"
    );
}
