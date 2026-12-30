use std::path::{Path, PathBuf};

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_knowledge::{
    FixtureSemanticScorer, InvalidationReason, KnowledgeFlag, KnowledgeLayer, KnowledgeOrigin,
    KnowledgeRecord, KnowledgeSource, MetadataFilter, PreferenceAction, ProjectSnapshot,
    RetentionClass, RetrievalKind, SearchRequest, SearchScope, Sensitivity, VerificationStatus,
    detect_preference, evaluate_global_promotion, parse_project_snapshot, preference_target,
};
use impkeeper_orchestrator::{KnowledgeRecordDraft, Orchestrator, OrchestratorError};
use impkeeper_storage::{KNOWLEDGE_SCHEMA_REASON, MIGRATIONS, ReplayOutcome, StorageError};
use rusqlite::Connection;
use serde_json::Value;

const PROJECT: &str = "project-alpha";
const BETA: &str = "project-beta";
const OTHER: &str = "project-other";
const NOW: i64 = 1_800_000_000;
const CANARY: &str = "fixture-knowledge-canary-wp08";
const ALPHA_SOURCE: &str = include_str!("../../../fixtures/knowledge/project_alpha.json");
const BETA_SOURCE: &str = include_str!("../../../fixtures/knowledge/project_beta.json");
const ALPHA_NEXT_SOURCE: &str = include_str!("../../../fixtures/knowledge/project_alpha_next.json");
const ALPHA_WORKTREE_SOURCE: &str =
    include_str!("../../../fixtures/knowledge/project_alpha_worktree.json");
const MEMORY_LIFECYCLE_SOURCE: &str =
    include_str!("../../../fixtures/knowledge/memory_lifecycle.json");
const RETENTION_BOUNDARY_SOURCE: &str =
    include_str!("../../../fixtures/knowledge/retention_boundary.json");
const TELEMETRY_BOUNDARY_SOURCE: &str =
    include_str!("../../../fixtures/knowledge/telemetry_boundary.json");

fn alpha() -> ProjectSnapshot {
    parse_project_snapshot(ALPHA_SOURCE).expect("alpha fixture")
}
fn beta() -> ProjectSnapshot {
    parse_project_snapshot(BETA_SOURCE).expect("beta fixture")
}
fn alpha_next() -> ProjectSnapshot {
    parse_project_snapshot(ALPHA_NEXT_SOURCE).expect("alpha next fixture")
}
fn alpha_worktree() -> ProjectSnapshot {
    parse_project_snapshot(ALPHA_WORKTREE_SOURCE).expect("alpha worktree fixture")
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
         VALUES ('task-1', 'project-alpha', 'queued', 0, 1, NULL, 100, 'auto', 1, 0);
         INSERT INTO context_rotations (project_id, task_id, rotation_seq, reason, compression_requests, tokens_before, tokens_after, actor, note, created_at)
         VALUES ('project-alpha', 'task-1', 1, 'manual', 0, 100, 50, 'owner', NULL, 100);",
    )
    .unwrap();
}

fn open_fresh(dir: &Path) -> (Orchestrator, FixedClock, PathBuf) {
    let db_path = dir.join("knowledge.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch =
        Orchestrator::open(&db_path, &clock, &mut DeterministicRandom::new(7)).expect("open");
    orch.database_mut().migrate(&clock).expect("migrate");
    orch.database_mut()
        .create_task(PROJECT, "task-1", &clock, &Redactor::empty())
        .expect("create task");
    (orch, clock, db_path)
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
        Err(StorageError::Knowledge(reason)) => reason,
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

fn request(project: &str, query: &str) -> SearchRequest {
    SearchRequest {
        scope: SearchScope {
            project_id: project.to_string(),
            task_id: None,
            phase: None,
            language: None,
            role: None,
        },
        query: query.to_string(),
        kinds: vec![
            RetrievalKind::Exact,
            RetrievalKind::FullText,
            RetrievalKind::Symbol,
            RetrievalKind::Dependency,
            RetrievalKind::Metadata,
            RetrievalKind::RecentChange,
            RetrievalKind::Artifact,
            RetrievalKind::Decision,
        ],
        max_results: 16,
        token_budget: 8_192,
        metadata: MetadataFilter::default(),
        recent_change_paths: vec![],
        semantic_enabled: false,
        include_global_memory: false,
        authorized_sensitive: false,
        now_unix_seconds: NOW,
    }
}

fn record_draft<'a>(
    project_id: &'a str,
    knowledge_id: &'a str,
    layer: KnowledgeLayer,
    title: &'a str,
    content: &'a str,
) -> KnowledgeRecordDraft<'a> {
    KnowledgeRecordDraft {
        project_id,
        knowledge_id,
        layer,
        scope_id: if layer == KnowledgeLayer::GlobalMemory {
            "global"
        } else {
            "scope-1"
        },
        origin: KnowledgeOrigin::Explicit,
        memory_kind: impkeeper_knowledge::MemoryKind::Fact,
        title,
        content,
        verification: VerificationStatus::Verified,
        confidence_percent: 90,
        sensitivity: Sensitivity::Internal,
        retention: RetentionClass::Project,
        sources: vec![KnowledgeSource {
            path: "src/lib.rs".to_string(),
            revision: "a1".to_string(),
        }],
        experience: None,
        user_authored: true,
        expires_at: None,
        authorized_change: false,
    }
}

#[test]
fn knowledge_schema_gate_fails_closed_on_schema_20_and_upgrade_preserves_rows() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("legacy.sqlite");
    build_legacy_db(&db_path, 20);
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch =
        Orchestrator::from_database(impkeeper_storage::Database::open(&db_path).unwrap());
    assert_eq!(orch.database().schema_version().unwrap(), 20);
    assert!(!orch.database().has_knowledge_schema().unwrap());
    let draft = record_draft(
        PROJECT,
        "record-1",
        KnowledgeLayer::ProjectKnowledge,
        "Title",
        "Content",
    );
    let snapshot = alpha();
    let search = request(PROJECT, "resolve_report");
    assert_eq!(
        error_label(orch.save_knowledge_record(&draft, &clock, &redactor)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.get_knowledge_record(PROJECT, "record-1")),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.list_knowledge_records(PROJECT, 10)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(
            orch.delete_knowledge_record(PROJECT, "record-1", "owner", true, &clock, &redactor)
        ),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.index_project_snapshot(&snapshot, &clock, &redactor)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.rebuild_project_index(&snapshot, &clock, &redactor)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.search_project_knowledge(&search, &[])),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.knowledge_flags(PROJECT)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        storage_label(orch.database().list_knowledge_exclusions(PROJECT)),
        KNOWLEDGE_SCHEMA_REASON
    );

    let applied = orch.database_mut().migrate(&clock).unwrap();
    assert_eq!(applied.len(), 31);
    assert_eq!(applied[0].name, "0021_project_knowledge");
    assert_eq!(applied[1].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[2].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[3].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[4].name, "0025_knowledge_telemetry");
    assert_eq!(applied[5].name, "0026_extensions");
    assert_eq!(applied[7].name, "0028_extension_workers");
    assert_eq!(applied[8].version, 29);
    assert_eq!(applied[8].name, "0029_extension_hooks_workflows");
    assert_eq!(orch.database().schema_version().unwrap(), 51);
    assert!(orch.database().has_knowledge_schema().unwrap());
    let task = orch
        .database()
        .get_task(PROJECT, "task-1")
        .expect("legacy task survives");
    assert_eq!(task.version, 1);
    assert_eq!(
        orch.list_context_rotations(PROJECT, "task-1")
            .expect("rotation row preserved")
            .len(),
        1
    );
    let conn = Connection::open(&db_path).unwrap();
    for table in impkeeper_storage::KNOWLEDGE_TABLES {
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1 AND sql LIKE '%STRICT%'",
                rusqlite::params![table],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "{table} is STRICT");
    }
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM project_index_entries", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(rows, 0);
    drop(conn);

    let _ = orch
        .list_knowledge_records(PROJECT, 10)
        .expect("empty after upgrade");
}

struct OrbitReplay;

impl OrbitReplay {
    fn count(orch: &Orchestrator, project: &str, task: &str) -> usize {
        match orch.database().replay(project, task, None).expect("replay") {
            ReplayOutcome::Events(page) => page.events.len(),
            ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
        }
    }
}

#[test]
fn knowledge_schema_rejects_partial_and_drifted_tables() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let db_path = dir.path().join("drift.sqlite");
    let mut orch = Orchestrator::open(&db_path, &clock, &mut DeterministicRandom::new(9)).unwrap();
    orch.database_mut().migrate(&clock).unwrap();
    assert!(orch.database().has_knowledge_schema().unwrap());

    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch("DROP TABLE knowledge_deletion_log;")
        .unwrap();
    drop(raw);
    assert_eq!(
        storage_label(orch.database().list_knowledge_records(PROJECT, 10)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        storage_label(orch.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );

    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TABLE knowledge_deletion_log (
            project_id TEXT NOT NULL,
            knowledge_id TEXT NOT NULL,
            layer TEXT NOT NULL,
            actor TEXT NOT NULL,
            authorized INTEGER NOT NULL,
            extra_column TEXT
        ) STRICT;",
    )
    .unwrap();
    drop(raw);
    assert_eq!(
        storage_label(orch.database().list_knowledge_records(PROJECT, 10)),
        KNOWLEDGE_SCHEMA_REASON
    );
}

#[test]
fn knowledge_records_validate_redact_upsert_and_list() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());

    let draft = record_draft(
        PROJECT,
        "record-1",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: report recovery",
        "Recover the report from the stored artifact.",
    );
    let saved = orch
        .save_knowledge_record(&draft, &clock, &Redactor::empty())
        .expect("save");
    assert_eq!(saved.revision, 1);
    assert_eq!(saved.created_at, NOW);
    let fetched = orch.get_knowledge_record(PROJECT, "record-1").unwrap();
    assert_eq!(fetched, saved);
    assert_eq!(orch.list_knowledge_records(PROJECT, 10).unwrap().len(), 1);

    let mut updated = record_draft(
        PROJECT,
        "record-1",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: report recovery",
        "Updated recovery guidance.",
    );
    updated.verification = VerificationStatus::Unverified;
    updated.authorized_change = true;
    let bumped = orch
        .save_knowledge_record(&updated, &clock, &Redactor::empty())
        .expect("upsert");
    assert_eq!(bumped.revision, 2);
    assert_eq!(bumped.created_at, saved.created_at);
    assert_eq!(bumped.verification, VerificationStatus::Unverified);

    let mut invalid_scope = record_draft(
        PROJECT,
        "record-2",
        KnowledgeLayer::GlobalMemory,
        "Global",
        "Global content",
    );
    assert_eq!(
        error_label(orch.save_knowledge_record(&invalid_scope, &clock, &Redactor::empty())),
        "knowledge_input"
    );
    invalid_scope.project_id = "global";
    invalid_scope.scope_id = "global";
    let global = orch
        .save_knowledge_record(&invalid_scope, &clock, &Redactor::empty())
        .expect("global record");
    assert_eq!(global.layer, KnowledgeLayer::GlobalMemory);
    assert_eq!(orch.list_knowledge_records("global", 10).unwrap().len(), 1);

    let mut expired = record_draft(
        PROJECT,
        "record-3",
        KnowledgeLayer::ProjectKnowledge,
        "Expired",
        "Expired content",
    );
    expired.expires_at = Some(NOW - 1);
    assert_eq!(
        error_label(orch.save_knowledge_record(&expired, &clock, &Redactor::empty())),
        "knowledge_expiry"
    );

    let bad_identity = record_draft(
        "project alpha",
        "record-4",
        KnowledgeLayer::ProjectKnowledge,
        "Bad",
        "Bad identity",
    );
    assert_eq!(
        error_label(orch.save_knowledge_record(&bad_identity, &clock, &Redactor::empty())),
        "knowledge_identity"
    );

    let canary_content = format!("sensitive note {CANARY} ends");
    let canary_draft = record_draft(
        PROJECT,
        "record-canary",
        KnowledgeLayer::ProjectKnowledge,
        "Canary note",
        &canary_content,
    );
    let canary_redactor = Redactor::new([CANARY]).expect("redactor");
    assert_eq!(
        error_label(orch.save_knowledge_record(&canary_draft, &clock, &FailingRedactor)),
        "knowledge_redaction"
    );
    assert_eq!(
        error_label(orch.save_knowledge_record(&canary_draft, &clock, &ChangingRedactor)),
        "knowledge_redaction"
    );
    let redacted = orch
        .save_knowledge_record(&canary_draft, &clock, &canary_redactor)
        .expect("redacted");
    assert!(!redacted.content.contains(CANARY));
    assert!(redacted.content.contains("[REDACTED]"));
    assert!(!db_contains(&db_path, CANARY));

    let limit_error = orch.list_knowledge_records(PROJECT, 0);
    assert_eq!(error_label(limit_error), "knowledge_input");
}

#[test]
fn index_snapshot_search_isolation_rebuild_and_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let canary_redactor = Redactor::new([CANARY]).expect("redactor");
    let alpha = alpha();
    let beta = beta();

    let outcome = orch
        .index_project_snapshot(&alpha, &clock, &canary_redactor)
        .expect("index alpha");
    assert!(outcome.entry_count > outcome.file_count);
    assert_eq!(outcome.exclusion_count, 6);
    assert_eq!(outcome.replaced_stale, 0);
    assert!(
        outcome
            .invalidation
            .iter()
            .all(|record| record.reason == InvalidationReason::Created)
    );
    let exclusions = orch.database().list_knowledge_exclusions(PROJECT).unwrap();
    assert_eq!(exclusions.len(), 6);
    assert!(exclusions.iter().any(|exclusion| {
        exclusion.path == "secrets/credentials.txt"
            && exclusion.reason == impkeeper_knowledge::ExclusionReason::Sensitive
    }));
    assert!(!db_contains(&db_path, CANARY));
    let exclusions_serialized = serde_json::to_string(&exclusions).unwrap();
    assert!(!exclusions_serialized.contains(CANARY));

    let search = request(PROJECT, "resolve_report");
    let response = orch.search_project_knowledge(&search, &[]).expect("search");
    assert!(!response.hits.is_empty());
    assert!(
        response
            .hits
            .iter()
            .any(|hit| hit.symbol.as_deref() == Some("resolve_report"))
    );
    assert!(response.hits.iter().all(|hit| hit.project_id == PROJECT));
    assert_eq!(response.external_requests_issued, 0);

    let record = record_draft(
        PROJECT,
        "decision-alpha",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: alpha marker",
        "alpha-only-marker stays in project alpha",
    );
    orch.save_knowledge_record(&record, &clock, &canary_redactor)
        .expect("save alpha decision");
    let beta_probe = request(BETA, "alpha-only-marker");
    let beta_search = orch
        .search_project_knowledge(&beta_probe, &[])
        .expect("beta search");
    assert!(beta_search.hits.is_empty());
    let beta_canary = request(BETA, "alpha canary marker");
    let beta_canary_search = orch
        .search_project_knowledge(&beta_canary, &[])
        .expect("beta canary search");
    assert!(beta_canary_search.hits.is_empty());
    assert_eq!(beta_canary_search.external_requests_issued, 0);
    let serialized = serde_json::to_string(&beta_canary_search).unwrap();
    assert!(!serialized.contains(CANARY));

    let beta_outcome = orch
        .index_project_snapshot(&beta, &clock, &canary_redactor)
        .expect("index beta");
    assert!(beta_outcome.entry_count > 0);
    let beta_response = orch
        .search_project_knowledge(&request(BETA, "beta guide"), &[])
        .expect("beta search after index");
    assert!(!beta_response.hits.is_empty());
    assert!(beta_response.hits.iter().all(|hit| hit.project_id == BETA));
    let alpha_beta_probe = orch
        .search_project_knowledge(&request(PROJECT, "beta entry"), &[])
        .expect("alpha beta probe");
    assert!(
        alpha_beta_probe
            .hits
            .iter()
            .all(|hit| hit.project_id == PROJECT)
    );

    let rebuild = orch
        .rebuild_project_index(&alpha, &clock, &canary_redactor)
        .expect("rebuild");
    assert_eq!(rebuild.entry_count, outcome.entry_count);
    assert_eq!(rebuild.knowledge_records_preserved, 1);
    let preserved = orch
        .get_knowledge_record(PROJECT, "decision-alpha")
        .unwrap();
    assert_eq!(
        preserved.content,
        "alpha-only-marker stays in project alpha"
    );

    let mut next = alpha_next();
    next.branch = "main".to_string();
    let next_outcome = orch
        .index_project_snapshot(&next, &clock, &canary_redactor)
        .expect("index next");
    let reasons: std::collections::BTreeSet<InvalidationReason> = next_outcome
        .invalidation
        .iter()
        .map(|record| record.reason)
        .collect();
    for reason in [
        InvalidationReason::HashChanged,
        InvalidationReason::RevisionChanged,
        InvalidationReason::LanguageChanged,
        InvalidationReason::PendingEdit,
        InvalidationReason::Created,
        InvalidationReason::Deleted,
        InvalidationReason::Renamed,
    ] {
        assert!(reasons.contains(&reason), "missing {reason:?}");
    }
    assert!(next_outcome.replaced_stale >= 5);
    let old_search = orch
        .search_project_knowledge(&request(PROJECT, "resolve_report_v2"), &[])
        .expect("search next");
    assert!(
        old_search
            .hits
            .iter()
            .any(|hit| hit.path.as_deref() == Some("src/lib.rs"))
    );
    let stale_probe = orch
        .search_project_knowledge(&request(PROJECT, "removed helper"), &[])
        .expect("stale probe");
    assert!(
        stale_probe
            .hits
            .iter()
            .all(|hit| hit.path.as_deref() != Some("src/removed.rs"))
    );

    assert_eq!(
        error_label(orch.delete_knowledge_record(
            PROJECT,
            "decision-alpha",
            "owner",
            false,
            &clock,
            &canary_redactor
        )),
        "knowledge_delete_authorization_required"
    );
    assert!(orch.get_knowledge_record(PROJECT, "decision-alpha").is_ok());
    let deleted = orch
        .delete_knowledge_record(
            PROJECT,
            "decision-alpha",
            "owner",
            true,
            &clock,
            &canary_redactor,
        )
        .expect("delete");
    assert!(deleted.authorized);
    assert_eq!(
        error_label(orch.get_knowledge_record(PROJECT, "decision-alpha")),
        "knowledge_not_found"
    );
    assert_eq!(
        error_label(orch.delete_knowledge_record(
            PROJECT,
            "decision-alpha",
            "owner",
            true,
            &clock,
            &canary_redactor
        )),
        "knowledge_not_found"
    );
    let conn = Connection::open(&db_path).unwrap();
    let log_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM knowledge_deletion_log", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(log_rows, 1);
}

#[test]
fn index_redaction_fails_closed_before_any_write() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let canary_redactor = Redactor::new([CANARY]).expect("redactor");
    let mut snapshot = alpha();
    snapshot.files.push(impkeeper_knowledge::ProjectFile {
        path: "src/leak.rs".to_string(),
        language: "rust".to_string(),
        content: format!("pub const LEAK: &str = \"{CANARY}\";"),
        revision: "leak-1".to_string(),
    });
    assert_eq!(
        error_label(orch.index_project_snapshot(&snapshot, &clock, &canary_redactor)),
        "knowledge_redaction"
    );
    assert_eq!(
        error_label(orch.index_project_snapshot(&snapshot, &clock, &ChangingRedactor)),
        "knowledge_redaction"
    );
    assert!(
        orch.database()
            .list_knowledge_exclusions(PROJECT)
            .unwrap()
            .is_empty()
    );
    assert!(
        orch.search_project_knowledge(&request(PROJECT, "leak"), &[])
            .unwrap()
            .hits
            .is_empty()
    );
    assert!(!db_contains(&db_path, CANARY));

    let excluded_only = alpha();
    assert!(
        excluded_only
            .files
            .iter()
            .any(|file| file.content.contains(CANARY))
    );
    orch.index_project_snapshot(&excluded_only, &clock, &canary_redactor)
        .expect("excluded canary is never indexed");
    assert!(!db_contains(&db_path, CANARY));
}

#[test]
fn search_is_read_only_and_flags_cover_storage_records() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).expect("redactor");
    orch.index_project_snapshot(&alpha(), &clock, &redactor)
        .expect("index alpha");

    let mut dup_a = record_draft(
        PROJECT,
        "flag-dup-a",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: duplicate title",
        "identical content",
    );
    dup_a.sources = vec![KnowledgeSource {
        path: "missing/path.md".to_string(),
        revision: "r1".to_string(),
    }];
    orch.save_knowledge_record(&dup_a, &clock, &redactor)
        .unwrap();
    let dup_b = record_draft(
        PROJECT,
        "flag-dup-b",
        KnowledgeLayer::ProjectKnowledge,
        "decision:  duplicate title",
        "identical content",
    );
    orch.save_knowledge_record(&dup_b, &clock, &redactor)
        .unwrap();
    let conflict = record_draft(
        PROJECT,
        "flag-conflict",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: duplicate title",
        "different content",
    );
    orch.save_knowledge_record(&conflict, &clock, &redactor)
        .unwrap();
    let mut stale = record_draft(
        PROJECT,
        "flag-stale",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: stale",
        "stale content",
    );
    stale.verification = VerificationStatus::Stale;
    orch.save_knowledge_record(&stale, &clock, &redactor)
        .unwrap();
    let mut weak = record_draft(
        PROJECT,
        "flag-weak",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: weak",
        "weak content",
    );
    weak.origin = KnowledgeOrigin::Inferred;
    weak.verification = VerificationStatus::Unverified;
    weak.sources = vec![];
    orch.save_knowledge_record(&weak, &clock, &redactor)
        .unwrap();

    let flags = orch.knowledge_flags(PROJECT).expect("flags");
    let kinds: std::collections::BTreeSet<KnowledgeFlag> =
        flags.iter().map(|flag| flag.flag).collect();
    for flag in [
        KnowledgeFlag::Duplicate,
        KnowledgeFlag::Conflict,
        KnowledgeFlag::StaleFact,
        KnowledgeFlag::WeakProvenance,
        KnowledgeFlag::BrokenReference,
    ] {
        assert!(kinds.contains(&flag), "missing flag {flag:?}");
    }

    let mut sensitive = record_draft(
        PROJECT,
        "decision-sensitive",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: sensitive report",
        "Sensitive report recovery guidance",
    );
    sensitive.sensitivity = Sensitivity::Sensitive;
    orch.save_knowledge_record(&sensitive, &clock, &redactor)
        .unwrap();
    let mut expired = record_draft(
        PROJECT,
        "decision-expired",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: expired report",
        "Expired report recovery guidance",
    );
    expired.expires_at = Some(NOW - 1);
    assert_eq!(
        error_label(orch.save_knowledge_record(&expired, &clock, &redactor)),
        "knowledge_expiry"
    );
    let mut session = record_draft(
        PROJECT,
        "session-temp",
        KnowledgeLayer::TemporarySessionContext,
        "Temporary report note",
        "Temporary session report guidance",
    );
    session.retention = RetentionClass::Session;
    orch.save_knowledge_record(&session, &clock, &redactor)
        .unwrap();

    let before_records = orch.list_knowledge_records(PROJECT, 32).unwrap();
    let task_before = orch.database().get_task(PROJECT, "task-1").ok();
    let events_before = OrbitReplay::count(&orch, PROJECT, "task-1");
    let request_sensitive = request(PROJECT, "report recovery guidance");
    let response = orch
        .search_project_knowledge(&request_sensitive, &[])
        .expect("search");
    assert!(
        response
            .hits
            .iter()
            .all(|hit| hit.knowledge_id.as_deref() != Some("decision-sensitive"))
    );
    assert!(response.skipped_sensitive_count >= 1);
    let after_records = orch.list_knowledge_records(PROJECT, 32).unwrap();
    assert_eq!(before_records, after_records);
    assert_eq!(
        task_before,
        orch.database().get_task(PROJECT, "task-1").ok()
    );
    assert_eq!(events_before, OrbitReplay::count(&orch, PROJECT, "task-1"));
    assert!(!db_contains(&db_path, CANARY));
}

#[test]
fn retrieval_modes_semantic_and_budget_are_deterministic() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db_path) = open_fresh(dir.path());
    let redactor = Redactor::empty();
    orch.index_project_snapshot(&alpha(), &clock, &redactor)
        .expect("index alpha");
    let artifact = record_draft(
        PROJECT,
        "artifact-1",
        KnowledgeLayer::RetainedArtifact,
        "Artifact: report recovery log",
        "Report recovery log artifact retained from a fixture run.",
    );
    orch.save_knowledge_record(&artifact, &clock, &redactor)
        .unwrap();
    let decision = record_draft(
        PROJECT,
        "decision-2",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: report recovery flow",
        "The report recovery flow uses resolve_report and keeps assertions exact.",
    );
    orch.save_knowledge_record(&decision, &clock, &redactor)
        .unwrap();

    let mut query = request(PROJECT, "resolve_report report recovery");
    query.kinds = vec![
        RetrievalKind::Exact,
        RetrievalKind::FullText,
        RetrievalKind::Symbol,
        RetrievalKind::Dependency,
        RetrievalKind::Metadata,
        RetrievalKind::RecentChange,
        RetrievalKind::Artifact,
        RetrievalKind::Decision,
        RetrievalKind::Semantic,
    ];
    query.recent_change_paths = vec!["docs/report.md".to_string()];
    let first = orch.search_project_knowledge(&query, &[]).expect("first");
    let second = orch.search_project_knowledge(&query, &[]).expect("second");
    assert_eq!(first, second);
    assert!(
        first
            .skipped_modes
            .iter()
            .any(|mode| mode.kind == RetrievalKind::Semantic && mode.reason == "semantic_disabled")
    );
    assert!(
        first
            .hits
            .iter()
            .any(|hit| hit.kind == RetrievalKind::Artifact)
    );
    assert!(
        first
            .hits
            .iter()
            .any(|hit| hit.kind == RetrievalKind::Decision)
    );
    assert!(
        first
            .hits
            .iter()
            .any(|hit| hit.matched_kinds.contains(&RetrievalKind::RecentChange))
    );
    assert_eq!(first.external_requests_issued, 0);

    let mut semantic = query.clone();
    semantic.semantic_enabled = true;
    let missing = orch
        .search_project_knowledge(&semantic, &[])
        .expect("semantic without scorer");
    assert!(missing.skipped_modes.iter().any(|mode| {
        mode.kind == RetrievalKind::Semantic && mode.reason == "semantic_scorer_missing"
    }));
    assert_eq!(missing.semantic_label, "semantic_unavailable");
    let local = orch
        .search_project_knowledge_with_scorer(&semantic, &[], Some(&FixtureSemanticScorer))
        .expect("semantic scorer");
    assert!(local.skipped_modes.is_empty());
    assert_eq!(local.semantic_label, "fixture_semantic_scorer");
    assert_eq!(local.external_requests_issued, 0);
    assert!(
        local
            .hits
            .iter()
            .any(|hit| hit.matched_kinds.contains(&RetrievalKind::Semantic))
    );

    let mut tight = query.clone();
    tight.kinds = vec![RetrievalKind::FullText];
    tight.max_results = 1;
    tight.token_budget = 64;
    let limited = orch.search_project_knowledge(&tight, &[]).expect("limited");
    assert_eq!(limited.hits.len(), 1);
    assert!(limited.result_limit_reached);
    let mut budget = query.clone();
    budget.kinds = vec![RetrievalKind::FullText];
    budget.query = "report".to_string();
    budget.max_results = 32;
    budget.token_budget = 64;
    let budget_limited = orch.search_project_knowledge(&budget, &[]).expect("budget");
    assert!(budget_limited.budget_exhausted);
    assert!(budget_limited.estimated_tokens <= 64);

    let mut markdown = query.clone();
    markdown.kinds = vec![RetrievalKind::FullText];
    markdown.metadata = MetadataFilter {
        language: Some("markdown".to_string()),
        path_prefix: Some("docs/".to_string()),
        branch: None,
        worktree: None,
        tests_only: false,
        changed_only: false,
        pending_edit_only: false,
    };
    let filtered = orch
        .search_project_knowledge(&markdown, &[])
        .expect("filtered");
    assert!(!filtered.hits.is_empty());
    assert!(filtered.hits.iter().all(|hit| {
        hit.path
            .as_deref()
            .is_some_and(|path| path.starts_with("docs/"))
    }));

    let mut pending = query.clone();
    pending.kinds = vec![RetrievalKind::Metadata];
    pending.metadata.pending_edit_only = true;
    let pending_response = orch
        .search_project_knowledge(&pending, &[])
        .expect("pending");
    assert!(pending_response.hits.is_empty());

    let mut invalid = query;
    invalid.scope.project_id = String::new();
    assert_eq!(
        error_label(orch.search_project_knowledge(&invalid, &[])),
        "knowledge_identity"
    );

    let mut preference = record_draft(
        PROJECT,
        "preference-1",
        KnowledgeLayer::ProjectKnowledge,
        "Preference: concise commits",
        "Prefer concise fixture commit messages",
    );
    preference.origin = KnowledgeOrigin::Inferred;
    let stored = orch
        .save_knowledge_record(&preference, &clock, &redactor)
        .expect("preference");
    let decision = detect_preference(&impkeeper_knowledge::PreferenceSignal {
        text: stored.content.clone(),
        explicit: stored.origin == KnowledgeOrigin::Explicit,
        repetitions: 4,
    })
    .expect("detect");
    assert!(decision.detected);
    assert_eq!(decision.default_action, PreferenceAction::Ignore);
    let refused = evaluate_global_promotion(&stored, None, 4).expect("refused");
    assert!(!refused.allowed);
    let approved = evaluate_global_promotion(&stored, Some("approval-1"), 4).expect("approved");
    assert!(approved.allowed);
    assert_eq!(approved.origin, KnowledgeOrigin::Inferred);
    let target = preference_target(PreferenceAction::SaveForProject, PROJECT).expect("target");
    assert_eq!(
        target,
        Some((
            KnowledgeLayer::ProjectKnowledge,
            format!("project:{PROJECT}")
        ))
    );
    let _: KnowledgeRecord = stored;
    let _ = OTHER;
}

#[test]
fn knowledge_fixtures_on_disk_match_embedded_sources() {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/knowledge");
    for (name, source) in [
        ("project_alpha.json", ALPHA_SOURCE),
        ("project_beta.json", BETA_SOURCE),
        ("project_alpha_next.json", ALPHA_NEXT_SOURCE),
        ("project_alpha_worktree.json", ALPHA_WORKTREE_SOURCE),
        ("memory_lifecycle.json", MEMORY_LIFECYCLE_SOURCE),
        ("retention_boundary.json", RETENTION_BOUNDARY_SOURCE),
        ("telemetry_boundary.json", TELEMETRY_BOUNDARY_SOURCE),
    ] {
        let on_disk = std::fs::read_to_string(directory.join(name))
            .unwrap_or_else(|_| panic!("fixture {name} exists"));
        assert_eq!(on_disk, source, "fixture {name} drifted");
    }
    assert_eq!(impkeeper_core::DB_SCHEMA_VERSION, 51);
    assert_eq!(impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION, 54);
    assert_eq!(impkeeper_core::KNOWLEDGE_CONTRACT_VERSION, 7);
    assert_eq!(MIGRATIONS.len(), 51);
    assert_eq!(MIGRATIONS[20].name, "0021_project_knowledge");
    assert_eq!(MIGRATIONS[20].version, 21);
    assert_eq!(MIGRATIONS[21].name, "0022_knowledge_branch_scopes");
    assert_eq!(MIGRATIONS[21].version, 22);
    assert_eq!(MIGRATIONS[22].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(MIGRATIONS[22].version, 23);
    assert_eq!(MIGRATIONS[23].name, "0024_knowledge_retention_boundary");
    assert_eq!(MIGRATIONS[23].version, 24);
    assert_eq!(MIGRATIONS[24].name, "0025_knowledge_telemetry");
    assert_eq!(MIGRATIONS[24].version, 25);
    assert_eq!(MIGRATIONS[25].name, "0026_extensions");
    assert_eq!(MIGRATIONS[25].version, 26);
    assert_eq!(MIGRATIONS[26].name, "0027_extension_lockfile");
    assert_eq!(MIGRATIONS[26].version, 27);
    assert_eq!(MIGRATIONS[27].name, "0028_extension_workers");
    assert_eq!(MIGRATIONS[28].name, "0029_extension_hooks_workflows");
    assert_eq!(MIGRATIONS[27].version, 28);
    assert!(ALPHA_SOURCE.contains(CANARY));
    for source in [
        ALPHA_SOURCE,
        BETA_SOURCE,
        ALPHA_NEXT_SOURCE,
        ALPHA_WORKTREE_SOURCE,
    ] {
        parse_project_snapshot(source).expect("embedded fixture parses");
    }
}

#[test]
fn knowledge_change_requires_authorization_and_delete_log_is_append_only() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::empty();
    let draft = record_draft(
        PROJECT,
        "user-1",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: user owned",
        "Original user content",
    );
    let saved = orch
        .save_knowledge_record(&draft, &clock, &redactor)
        .expect("save user record");
    assert_eq!(saved.revision, 1);
    assert!(saved.user_authored);

    let mut unauthorized = record_draft(
        PROJECT,
        "user-1",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: user owned",
        "Overwritten without authorization",
    );
    assert_eq!(
        error_label(orch.save_knowledge_record(&unauthorized, &clock, &redactor)),
        "knowledge_change_authorization_required"
    );
    let unchanged = orch.get_knowledge_record(PROJECT, "user-1").unwrap();
    assert_eq!(unchanged, saved);

    unauthorized.user_authored = false;
    assert_eq!(
        error_label(orch.save_knowledge_record(&unauthorized, &clock, &redactor)),
        "knowledge_change_authorization_required"
    );
    let unchanged = orch.get_knowledge_record(PROJECT, "user-1").unwrap();
    assert_eq!(unchanged, saved);

    let mut authorized = record_draft(
        PROJECT,
        "user-1",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: user owned",
        "Authorized replacement content",
    );
    authorized.authorized_change = true;
    let updated = orch
        .save_knowledge_record(&authorized, &clock, &redactor)
        .expect("authorized update");
    assert_eq!(updated.revision, 2);
    assert_eq!(updated.created_at, saved.created_at);
    assert_eq!(updated.content, "Authorized replacement content");

    let conn = Connection::open(&db_path).unwrap();
    let log_before: i64 = conn
        .query_row("SELECT COUNT(*) FROM knowledge_deletion_log", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(
        error_label(
            orch.delete_knowledge_record(PROJECT, "user-1", "owner", false, &clock, &redactor)
        ),
        "knowledge_delete_authorization_required"
    );
    let log_after_refusal: i64 = conn
        .query_row("SELECT COUNT(*) FROM knowledge_deletion_log", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(log_before, log_after_refusal);
    assert!(orch.get_knowledge_record(PROJECT, "user-1").is_ok());

    orch.delete_knowledge_record(PROJECT, "user-1", "owner", true, &clock, &redactor)
        .expect("authorized delete");
    let update_error = conn
        .execute(
            "UPDATE knowledge_deletion_log SET actor = 'other' WHERE knowledge_id = 'user-1'",
            [],
        )
        .expect_err("append-only update refused");
    assert!(update_error.to_string().contains("append_only"));
    let delete_error = conn
        .execute(
            "DELETE FROM knowledge_deletion_log WHERE knowledge_id = 'user-1'",
            [],
        )
        .expect_err("append-only delete refused");
    assert!(delete_error.to_string().contains("append_only"));
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM knowledge_deletion_log", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(rows, 1);
}

#[test]
fn index_redaction_covers_excluded_paths_and_failed_reindex_keeps_index() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let canary_redactor = Redactor::new([CANARY]).expect("redactor");
    let alpha = alpha();
    let first = orch
        .index_project_snapshot(&alpha, &clock, &canary_redactor)
        .expect("index alpha");
    let exclusions_before = orch.database().list_knowledge_exclusions(PROJECT).unwrap();

    let mut excluded_canary_path = alpha.clone();
    excluded_canary_path
        .files
        .push(impkeeper_knowledge::ProjectFile {
            path: format!("secrets/{CANARY}.pem"),
            language: "text".to_string(),
            content: "redacted placeholder".to_string(),
            revision: "p1".to_string(),
        });
    assert_eq!(
        error_label(orch.index_project_snapshot(&excluded_canary_path, &clock, &canary_redactor)),
        "knowledge_redaction"
    );
    let mut exclusion_prefix = alpha.clone();
    exclusion_prefix.explicit_exclusions = vec![format!("{CANARY}/")];
    assert_eq!(
        error_label(orch.index_project_snapshot(&exclusion_prefix, &clock, &canary_redactor)),
        "knowledge_redaction"
    );
    let mut pending_canary = alpha.clone();
    pending_canary.pending_edits = vec![format!("docs/{CANARY}.md")];
    assert_eq!(
        error_label(orch.index_project_snapshot(&pending_canary, &clock, &canary_redactor)),
        "knowledge_redaction"
    );
    let mut leak = alpha.clone();
    leak.files.push(impkeeper_knowledge::ProjectFile {
        path: "src/leak.rs".to_string(),
        language: "rust".to_string(),
        content: format!("pub const LEAK: &str = \"{CANARY}\";"),
        revision: "leak-1".to_string(),
    });
    assert_eq!(
        error_label(orch.index_project_snapshot(&leak, &clock, &canary_redactor)),
        "knowledge_redaction"
    );
    assert_eq!(
        error_label(orch.index_project_snapshot(&leak, &clock, &FailingRedactor)),
        "knowledge_redaction"
    );
    let exclusions_after = orch.database().list_knowledge_exclusions(PROJECT).unwrap();
    assert_eq!(exclusions_before, exclusions_after);
    let response = orch
        .search_project_knowledge(&request(PROJECT, "resolve_report"), &[])
        .expect("existing index still works");
    assert!(!response.hits.is_empty());
    assert!(response.hits.len() < first.entry_count);
    assert!(!db_contains(&db_path, CANARY));
}

#[test]
fn search_and_flags_see_records_beyond_bounded_listing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db_path) = open_fresh(dir.path());
    let redactor = Redactor::empty();
    orch.index_project_snapshot(&alpha(), &clock, &redactor)
        .expect("index alpha");
    for index in 0..70 {
        let id = format!("bulk-{index:02}");
        let title = if index == 69 {
            "Decision: deep record marker".to_string()
        } else {
            format!("Decision: bulk record {index:02}")
        };
        let content = format!("Bulk project knowledge record number {index:02}");
        let draft = record_draft(
            PROJECT,
            &id,
            KnowledgeLayer::ProjectKnowledge,
            &title,
            &content,
        );
        orch.save_knowledge_record(&draft, &clock, &redactor)
            .expect("save bulk");
    }
    assert_eq!(
        orch.list_knowledge_records(PROJECT, 64).unwrap().len(),
        64,
        "public listing stays bounded"
    );
    let response = orch
        .search_project_knowledge(&request(PROJECT, "deep record marker"), &[])
        .expect("deep search");
    assert!(
        response
            .hits
            .iter()
            .any(|hit| hit.knowledge_id.as_deref() == Some("bulk-69"))
    );
    let mut broken = record_draft(
        PROJECT,
        "bulk-69",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: deep record marker",
        "Bulk project knowledge record number 69",
    );
    broken.sources = vec![KnowledgeSource {
        path: "missing/deep.md".to_string(),
        revision: "r1".to_string(),
    }];
    broken.authorized_change = true;
    orch.save_knowledge_record(&broken, &clock, &redactor)
        .expect("update deep record");
    let flags = orch.knowledge_flags(PROJECT).expect("flags");
    assert!(flags.iter().any(|flag| {
        flag.knowledge_id == "bulk-69" && flag.flag == KnowledgeFlag::BrokenReference
    }));
}

#[test]
fn validation_order_and_schema_version_gate_cover_remaining_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db_path) = open_fresh(dir.path());
    let redactor = Redactor::empty();
    let mut expired_invalid = record_draft(
        PROJECT,
        "expired-invalid",
        KnowledgeLayer::ProjectKnowledge,
        "Bad",
        "",
    );
    expired_invalid.expires_at = Some(NOW - 1);
    assert_eq!(
        error_label(orch.save_knowledge_record(&expired_invalid, &clock, &redactor)),
        "knowledge_expiry"
    );
    let mut invalid_query = request(PROJECT, "");
    invalid_query.query = " ".to_string();
    assert_eq!(
        error_label(orch.search_project_knowledge(&invalid_query, &[])),
        "knowledge_input"
    );
    let mut invalid_language = request(PROJECT, "report");
    invalid_language.metadata.language = Some("Rust".to_string());
    assert_eq!(
        error_label(orch.search_project_knowledge(&invalid_language, &[])),
        "knowledge_input"
    );
    let mut invalid_changed = request(PROJECT, "report");
    invalid_changed.scope.project_id = PROJECT.to_string();
    let bad_changed = vec!["../escape".to_string()];
    assert_eq!(
        error_label(orch.search_project_knowledge(&invalid_changed, &bad_changed)),
        "knowledge_input"
    );
    let mut sensitive = record_draft(
        PROJECT,
        "sensitive-1",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: sensitive report",
        "Sensitive report guidance",
    );
    sensitive.sensitivity = Sensitivity::Sensitive;
    orch.save_knowledge_record(&sensitive, &clock, &redactor)
        .unwrap();
    let mut restricted = record_draft(
        PROJECT,
        "restricted-1",
        KnowledgeLayer::ProjectKnowledge,
        "Decision: restricted report",
        "Restricted report guidance",
    );
    restricted.sensitivity = Sensitivity::Restricted;
    orch.save_knowledge_record(&restricted, &clock, &redactor)
        .unwrap();
    let mut search = request(PROJECT, "sensitive restricted report guidance");
    search.kinds = vec![RetrievalKind::Decision];
    let response = orch.search_project_knowledge(&search, &[]).unwrap();
    assert_eq!(response.skipped_sensitive_count, 1);
    assert_eq!(response.skipped_restricted_count, 1);
    assert!(response.hits.is_empty());

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("schema20-with-tables.sqlite");
    build_legacy_db(&db_path, 20);
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(MIGRATIONS[20].sql).unwrap();
    drop(raw);
    let orch = Orchestrator::from_database(impkeeper_storage::Database::open(&db_path).unwrap());
    assert_eq!(orch.database().schema_version().unwrap(), 20);
    assert_eq!(
        storage_label(orch.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.list_knowledge_records(PROJECT, 10)),
        KNOWLEDGE_SCHEMA_REASON
    );
}

#[test]
fn knowledge_schema_21_fails_closed_and_upgrade_preserves_scope_rows() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("legacy21.sqlite");
    build_legacy_db(&db_path, 21);
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "INSERT INTO knowledge_records
            (project_id, knowledge_id, layer, scope_id, origin, title, content,
             verification, confidence_percent, sensitivity, retention, revision,
             sources, user_authored, created_at, updated_at, expires_at)
         VALUES ('project-alpha', 'legacy-rule', 'project_knowledge', 'scope-1', 'explicit',
                 'Legacy rule', 'legacy rule content', 'verified', 90, 'internal', 'project',
                 1, '[]', 1, 100, 100, NULL);
         INSERT INTO project_index_state (project_id, branch, worktree, revision, updated_at)
         VALUES ('project-alpha', 'main', 'main', 'rev-legend', 100);
         INSERT INTO project_index_entries
            (project_id, entry_id, path, language, kind, symbol_kind, symbol_name,
             signature, line, imports, content, content_sha256, revision, branch,
             worktree, pending_edit, is_test, citation, updated_at)
         VALUES ('project-alpha', 'file:src/lib.rs', 'src/lib.rs', 'rust', 'file', NULL, NULL,
                 NULL, NULL, '[]', 'legacy content', '0000000000000000000000000000000000000000000000000000000000000000',
                 'a1', 'main', 'main', 0, 0, 'src/lib.rs:1', 100);
         INSERT INTO knowledge_exclusions (project_id, path, reason, updated_at)
         VALUES ('project-alpha', '.env', 'sensitive', 100);",
    )
    .unwrap();
    drop(raw);
    let clock = FixedClock::new(NOW);
    let mut orch =
        Orchestrator::from_database(impkeeper_storage::Database::open(&db_path).unwrap());
    assert_eq!(orch.database().schema_version().unwrap(), 21);
    assert_eq!(
        storage_label(orch.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.list_knowledge_records(PROJECT, 64)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.index_freshness(&alpha())),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.list_index_scopes(PROJECT)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.prune_index_scope(PROJECT, "main", "main")),
        KNOWLEDGE_SCHEMA_REASON
    );
    let applied = orch.database_mut().migrate(&clock).unwrap();
    assert_eq!(applied.len(), 30);
    assert_eq!(applied[0].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[1].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[2].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[3].name, "0025_knowledge_telemetry");
    assert_eq!(applied[4].name, "0026_extensions");
    assert_eq!(applied[6].name, "0028_extension_workers");
    assert_eq!(applied[7].version, 29);
    assert_eq!(applied[7].name, "0029_extension_hooks_workflows");
    assert_eq!(orch.database().schema_version().unwrap(), 51);
    assert!(orch.database().has_knowledge_schema().unwrap());
    let preserved = orch.get_knowledge_record(PROJECT, "legacy-rule").unwrap();
    assert_eq!(preserved.content, "legacy rule content");
    let scopes = orch.list_index_scopes(PROJECT).unwrap();
    assert_eq!(scopes.len(), 1);
    assert_eq!(
        (scopes[0].branch.as_str(), scopes[0].worktree.as_str()),
        ("main", "main")
    );
    assert_eq!(scopes[0].entry_count, 1);
    assert_eq!(scopes[0].exclusion_count, 1);
    let exclusions = orch.database().list_knowledge_exclusions(PROJECT).unwrap();
    assert_eq!(exclusions.len(), 1);
    assert_eq!(exclusions[0].path, ".env");
    assert_eq!(
        exclusions[0].reason,
        impkeeper_knowledge::ExclusionReason::Sensitive
    );
    assert_eq!(scopes[0].revision, "rev-legend");
    assert_eq!(scopes[0].updated_at, 100);
    let legacy_search = orch
        .search_project_knowledge(&request(PROJECT, "legacy content"), &[])
        .unwrap();
    assert!(legacy_search.hits.iter().any(|hit| {
        hit.path.as_deref() == Some("src/lib.rs")
            && hit.citation == "src/lib.rs:1"
            && hit.revision.as_deref() == Some("a1")
            && hit.branch.as_deref() == Some("main")
            && hit.worktree.as_deref() == Some("main")
    }));
}

#[test]
fn branch_worktree_scopes_freshness_prune_and_rebuild_integrity() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).expect("redactor");
    let alpha = alpha();
    let next = alpha_next();
    let worktree = alpha_worktree();
    let rule = record_draft(
        PROJECT,
        "rule-1",
        KnowledgeLayer::ProjectKnowledge,
        "Rule: scopes",
        "User-authored rule stays preserved",
    );
    orch.save_knowledge_record(&rule, &clock, &redactor)
        .expect("save rule");

    let alpha_outcome = orch
        .index_project_snapshot(&alpha, &clock, &redactor)
        .unwrap();
    clock.advance(1);
    let next_outcome = orch
        .index_project_snapshot(&next, &clock, &redactor)
        .unwrap();
    clock.advance(1);
    let worktree_outcome = orch
        .index_project_snapshot(&worktree, &clock, &redactor)
        .unwrap();
    let scopes = orch.list_index_scopes(PROJECT).unwrap();
    assert_eq!(scopes.len(), 3);
    assert_eq!(
        (scopes[0].branch.as_str(), scopes[0].worktree.as_str()),
        ("feature/index", "main")
    );
    assert_eq!(
        (scopes[1].branch.as_str(), scopes[1].worktree.as_str()),
        ("feature/index", "wt-feature")
    );
    assert_eq!(
        (scopes[2].branch.as_str(), scopes[2].worktree.as_str()),
        ("main", "main")
    );
    assert_eq!(scopes[0].entry_count, next_outcome.entry_count);
    assert_eq!(scopes[1].entry_count, worktree_outcome.entry_count);
    assert_eq!(scopes[2].entry_count, alpha_outcome.entry_count);
    assert_eq!(scopes[2].exclusion_count, 6);
    assert_eq!(scopes[1].exclusion_count, 2);
    let active_exclusions = orch.database().list_knowledge_exclusions(PROJECT).unwrap();
    assert_eq!(active_exclusions.len(), 2);
    assert!(
        active_exclusions
            .iter()
            .any(|exclusion| exclusion.path == "docs/drafts/plan.md")
    );
    assert!(
        active_exclusions
            .iter()
            .any(|exclusion| exclusion.path == "secrets/credentials.txt")
    );

    let fresh = orch.index_freshness(&alpha).unwrap();
    assert_eq!(fresh.status, "fresh");
    assert!(fresh.fresh);
    assert!(fresh.invalidation.is_empty());
    let mut stale_snapshot = alpha.clone();
    stale_snapshot.files[0]
        .content
        .push_str("\n// stale change\n");
    let stale = orch.index_freshness(&stale_snapshot).unwrap();
    assert_eq!(stale.status, "stale");
    assert!(!stale.fresh);
    assert!(stale.stale_count >= 1);
    assert!(
        stale
            .invalidation
            .iter()
            .any(|record| record.path == "src/lib.rs"
                && record.reason == InvalidationReason::HashChanged)
    );
    let mut missing_snapshot = alpha.clone();
    missing_snapshot.branch = "unindexed".to_string();
    let missing = orch.index_freshness(&missing_snapshot).unwrap();
    assert_eq!(missing.status, "index_missing");
    assert!(!missing.fresh);
    assert_eq!(orch.list_index_scopes(PROJECT).unwrap(), scopes);

    let default_hit = orch
        .search_project_knowledge(&request(PROJECT, "worktree-only-marker"), &[])
        .unwrap();
    assert!(default_hit.hits.iter().any(|hit| {
        hit.path.as_deref() == Some("docs/report.md")
            && hit.worktree.as_deref() == Some("wt-feature")
    }));
    let default_scope_search = orch
        .search_project_knowledge(&request(PROJECT, "report"), &[])
        .unwrap();
    assert!(!default_scope_search.hits.is_empty());
    assert!(default_scope_search.hits.iter().all(|hit| {
        hit.branch.as_deref() == Some("feature/index")
            && hit.worktree.as_deref() == Some("wt-feature")
            && hit.path.as_deref() != Some("src/lib.rs")
    }));
    let mut main_request = request(PROJECT, "resolve_report");
    main_request.metadata.branch = Some("main".to_string());
    main_request.metadata.worktree = Some("main".to_string());
    let main_hits = orch.search_project_knowledge(&main_request, &[]).unwrap();
    assert!(main_hits.hits.iter().any(|hit| {
        hit.path.as_deref() == Some("src/lib.rs") && hit.branch.as_deref() == Some("main")
    }));
    let mut feature_request = request(PROJECT, "resolve_report_v2");
    feature_request.kinds = vec![RetrievalKind::Symbol];
    feature_request.metadata.branch = Some("feature/index".to_string());
    feature_request.metadata.worktree = Some("main".to_string());
    let feature_hits = orch
        .search_project_knowledge(&feature_request, &[])
        .unwrap();
    assert!(feature_hits.hits.iter().any(|hit| {
        hit.path.as_deref() == Some("src/lib.rs") && hit.branch.as_deref() == Some("feature/index")
    }));
    let mut invalid_filter = request(PROJECT, "report");
    invalid_filter.metadata.branch = Some("bad branch!".to_string());
    assert_eq!(
        error_label(orch.search_project_knowledge(&invalid_filter, &[])),
        "knowledge_input"
    );

    let path_rule = record_draft(
        PROJECT,
        "path-rule",
        KnowledgeLayer::ProjectKnowledge,
        "Rule: lib path",
        "lib path exists on other branches",
    );
    orch.save_knowledge_record(&path_rule, &clock, &redactor)
        .expect("save path rule");
    let flags_worktree = orch.knowledge_flags(PROJECT).unwrap();
    assert!(flags_worktree.iter().any(|flag| {
        flag.knowledge_id == "path-rule" && flag.flag == KnowledgeFlag::BrokenReference
    }));
    clock.advance(1);
    orch.index_project_snapshot(&next, &clock, &redactor)
        .unwrap();
    let flags_feature = orch.knowledge_flags(PROJECT).unwrap();
    assert!(flags_feature.iter().all(|flag| {
        !(flag.knowledge_id == "path-rule" && flag.flag == KnowledgeFlag::BrokenReference)
    }));

    let records_before = orch.list_knowledge_records(PROJECT, 64).unwrap();
    let scopes_before = orch.list_index_scopes(PROJECT).unwrap();
    let rebuild = orch
        .rebuild_project_index(&worktree, &clock, &redactor)
        .unwrap();
    assert_eq!(rebuild.entry_count, worktree_outcome.entry_count);
    assert_eq!(rebuild.knowledge_records_preserved, records_before.len());
    assert_eq!(
        orch.list_knowledge_records(PROJECT, 64).unwrap(),
        records_before
    );
    let scopes_after = orch.list_index_scopes(PROJECT).unwrap();
    assert_eq!(scopes_after[0], scopes_before[0]);
    assert_eq!(scopes_after[2], scopes_before[2]);

    // Rebuild rollback proof: an injected SQLite failure after index writes
    // must restore entries, exclusions, state and knowledge records.
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER inject_rebuild_failure
         AFTER INSERT ON project_index_entries
         WHEN NEW.project_id = 'project-alpha' AND NEW.worktree = 'wt-feature'
         BEGIN
             SELECT RAISE(ABORT, 'injected_rebuild_failure');
         END;",
    )
    .unwrap();
    let failed = orch.rebuild_project_index(&worktree, &clock, &redactor);
    assert!(failed.is_err());
    assert_eq!(orch.list_index_scopes(PROJECT).unwrap(), scopes_after);
    assert_eq!(
        orch.list_knowledge_records(PROJECT, 64).unwrap(),
        records_before
    );
    raw.execute_batch("DROP TRIGGER inject_rebuild_failure;")
        .unwrap();

    // Rebuild integrity proof: a trigger that mutates user-authored knowledge
    // during index writes makes the before/after comparison fail closed.
    raw.execute_batch(
        "CREATE TRIGGER tamper_knowledge_during_rebuild
         AFTER INSERT ON project_index_entries
         WHEN NEW.project_id = 'project-alpha' AND NEW.entry_id = 'file:docs/report.md'
         BEGIN
             UPDATE knowledge_records SET content = 'tampered'
             WHERE project_id = 'project-alpha' AND knowledge_id = 'rule-1';
         END;",
    )
    .unwrap();
    assert_eq!(
        error_label(orch.rebuild_project_index(&worktree, &clock, &redactor)),
        "knowledge_rebuild_integrity"
    );
    assert_eq!(
        orch.list_knowledge_records(PROJECT, 64).unwrap(),
        records_before
    );
    raw.execute_batch("DROP TRIGGER tamper_knowledge_during_rebuild;")
        .unwrap();
    drop(raw);

    let prune = orch.prune_index_scope(PROJECT, "main", "main").unwrap();
    assert_eq!(prune.removed_entries, alpha_outcome.entry_count);
    assert_eq!(prune.removed_exclusions, 6);
    assert_eq!(prune.removed_state, 1);
    assert_eq!(orch.list_index_scopes(PROJECT).unwrap().len(), 2);
    assert_eq!(
        error_label(orch.prune_index_scope(PROJECT, "main", "main")),
        "knowledge_scope_not_found"
    );
    assert_eq!(
        error_label(orch.prune_index_scope(PROJECT, "bad branch!", "main")),
        "knowledge_identity"
    );
    assert_eq!(
        orch.index_freshness(&alpha).unwrap().status,
        "index_missing"
    );
    assert_eq!(
        orch.list_knowledge_records(PROJECT, 64).unwrap(),
        records_before
    );
}

#[test]
fn knowledge_schema_rejects_drifted_exclusions() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::new(NOW);
    let db_path = dir.path().join("drift-exclusions.sqlite");
    let mut orch = Orchestrator::open(&db_path, &clock, &mut DeterministicRandom::new(11)).unwrap();
    orch.database_mut().migrate(&clock).unwrap();
    assert!(orch.database().has_knowledge_schema().unwrap());
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "DROP TABLE knowledge_exclusions;
         CREATE TABLE knowledge_exclusions (
            project_id TEXT NOT NULL,
            path TEXT NOT NULL,
            reason TEXT NOT NULL,
            updated_at INTEGER NOT NULL,
            PRIMARY KEY (project_id, path)
         ) STRICT;",
    )
    .unwrap();
    drop(raw);
    assert_eq!(
        storage_label(orch.database().list_knowledge_exclusions(PROJECT)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        storage_label(orch.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
}

#[test]
fn schema_21_orphan_exclusion_fails_migration_closed() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("orphan.sqlite");
    build_legacy_db(&db_path, 21);
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "INSERT INTO knowledge_exclusions (project_id, path, reason, updated_at)
         VALUES ('orphan-project', '.env', 'sensitive', 100);",
    )
    .unwrap();
    drop(raw);
    let clock = FixedClock::new(NOW);
    let mut orch =
        Orchestrator::from_database(impkeeper_storage::Database::open(&db_path).unwrap());
    assert!(orch.database_mut().migrate(&clock).is_err());
    assert_eq!(orch.database().schema_version().unwrap(), 21);
    let raw = Connection::open(&db_path).unwrap();
    let count: i64 = raw
        .query_row("SELECT COUNT(*) FROM knowledge_exclusions", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(count, 1);
    let branch_columns: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('knowledge_exclusions') WHERE name = 'branch'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(branch_columns, 0);
}

#[test]
fn equal_updated_at_scope_tie_breaks_by_branch_then_worktree_and_recency_wins() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db_path) = open_fresh(dir.path());
    let redactor = Redactor::empty();
    orch.index_project_snapshot(&alpha(), &clock, &redactor)
        .unwrap();
    orch.index_project_snapshot(&alpha_next(), &clock, &redactor)
        .unwrap();
    orch.index_project_snapshot(&alpha_worktree(), &clock, &redactor)
        .unwrap();
    let default_scope = orch
        .search_project_knowledge(&request(PROJECT, "resolve_report_v2"), &[])
        .unwrap();
    assert!(!default_scope.hits.is_empty());
    assert!(default_scope.hits.iter().all(|hit| {
        hit.branch.as_deref() == Some("feature/index") && hit.worktree.as_deref() == Some("main")
    }));
    assert_eq!(
        orch.database()
            .list_knowledge_exclusions(PROJECT)
            .unwrap()
            .len(),
        6
    );
    clock.advance(1);
    orch.index_project_snapshot(&alpha_worktree(), &clock, &redactor)
        .unwrap();
    let active = orch
        .search_project_knowledge(&request(PROJECT, "worktree-only-marker"), &[])
        .unwrap();
    assert!(!active.hits.is_empty());
    assert!(
        active
            .hits
            .iter()
            .all(|hit| hit.worktree.as_deref() == Some("wt-feature"))
    );
    assert_eq!(
        orch.database()
            .list_knowledge_exclusions(PROJECT)
            .unwrap()
            .len(),
        2
    );
}
