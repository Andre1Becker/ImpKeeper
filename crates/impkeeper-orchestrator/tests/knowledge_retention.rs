use std::path::{Path, PathBuf};

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_knowledge::{
    FixtureSemanticScorer, KnowledgeLayer, KnowledgeOrigin, KnowledgeSource, MemoryKind,
    PreferenceAction, PreferenceSignal, RetentionClass, RetentionPolicy, RetrievalKind,
    SearchRequest, SearchScope, Sensitivity, VerificationStatus, parse_project_snapshot,
};
use impkeeper_orchestrator::{
    AggregateExportRequest, BoundarySettingsDraft, KnowledgeRecordDraft, Orchestrator,
    OrchestratorError, PreferenceCapture, RetentionPolicyDraft,
};
use impkeeper_storage::{KNOWLEDGE_SCHEMA_REASON, MIGRATIONS, StorageError};
use rusqlite::Connection;
use serde_json::json;

const ALPHA: &str = "project-alpha";
const BETA: &str = "project-beta";
const GAMMA: &str = "project-gamma";
const DELTA: &str = "project-delta";
const OWNER: &str = "project-owner";
const NOW: i64 = 1_800_000_000;
const CANARY: &str = "fixture-knowledge-canary-wp08";
const ALPHA_SOURCE: &str = include_str!("../../../fixtures/knowledge/project_alpha.json");
const BETA_SOURCE: &str = include_str!("../../../fixtures/knowledge/project_beta.json");

struct ChangingRedactor;

impl PayloadRedactor for ChangingRedactor {
    fn redact(&self, _value: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        Ok(serde_json::Value::String("changed".to_string()))
    }
}

struct PayloadChangingRedactor;

impl PayloadRedactor for PayloadChangingRedactor {
    fn redact(&self, value: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        let mut out = value.clone();
        if let Some(map) = out.as_object_mut() {
            if let Some(records) = map
                .get_mut("records")
                .and_then(|value| value.as_array_mut())
                && let Some(first) = records.first_mut().and_then(|value| value.as_object_mut())
            {
                first.insert(
                    "content".to_string(),
                    serde_json::Value::String("changed".to_string()),
                );
            }
            if map.contains_key("records_by_layer") {
                map.insert("total_records".to_string(), serde_json::json!(999_u64));
            }
        }
        Ok(out)
    }
}

#[derive(Default)]
struct KeyRecordingRedactor {
    keys: std::cell::RefCell<Vec<String>>,
}

impl PayloadRedactor for KeyRecordingRedactor {
    fn redact(&self, value: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        if let Some(map) = value.as_object()
            && (map.contains_key("records_by_layer") || map.contains_key("records"))
        {
            let mut keys: Vec<String> = map.keys().cloned().collect();
            keys.sort();
            *self.keys.borrow_mut() = keys;
        }
        Ok(value.clone())
    }
}

fn open_fresh(dir: &Path) -> (Orchestrator, FixedClock, PathBuf) {
    let db_path = dir.join("retention.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch =
        Orchestrator::open(&db_path, &clock, &mut DeterministicRandom::new(11)).expect("open");
    orch.database_mut().migrate(&clock).expect("migrate");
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

fn count_query(path: &Path, sql: &str) -> i64 {
    let raw = Connection::open(path).unwrap();
    raw.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn dump_rows(conn: &Connection, sql: &str) -> Vec<String> {
    let mut stmt = conn.prepare(sql).unwrap();
    let columns = stmt.column_count();
    stmt.query_map([], |row| {
        let mut values = Vec::new();
        for index in 0..columns {
            let value: rusqlite::types::Value = row.get(index)?;
            values.push(format!("{value:?}"));
        }
        Ok(values.join("|"))
    })
    .unwrap()
    .collect::<Result<Vec<_>, _>>()
    .unwrap()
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
        metadata: Default::default(),
        recent_change_paths: vec![],
        semantic_enabled: false,
        include_global_memory: false,
        authorized_sensitive: false,
        now_unix_seconds: NOW,
    }
}

fn draft<'a>(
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
        scope_id: if project_id == "global" {
            "global"
        } else {
            "scope-1"
        },
        origin: KnowledgeOrigin::Explicit,
        memory_kind: MemoryKind::Fact,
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
        user_authored: false,
        expires_at: None,
        authorized_change: false,
    }
}

fn aggregate_request<'a>(
    export_id: &'a str,
    contributing_projects: &'a [&'a str],
    min_group_size: Option<u32>,
) -> AggregateExportRequest<'a> {
    AggregateExportRequest {
        requester_project: OWNER,
        export_id,
        contributing_projects,
        min_group_size,
        actor: "owner",
    }
}

fn preserved_snapshot(path: &Path) -> Vec<Vec<String>> {
    let raw = Connection::open(path).unwrap();
    let queries = [
        "SELECT * FROM knowledge_records WHERE project_id IN ('project-beta', 'global') ORDER BY project_id, knowledge_id",
        "SELECT * FROM project_index_entries WHERE project_id = 'project-beta' ORDER BY branch, worktree, entry_id",
        "SELECT * FROM project_index_state WHERE project_id = 'project-beta' ORDER BY branch, worktree",
        "SELECT * FROM knowledge_exclusions WHERE project_id = 'project-beta' ORDER BY branch, worktree, path",
        "SELECT * FROM knowledge_preferences WHERE project_id = 'project-beta' ORDER BY preference_id",
        "SELECT * FROM knowledge_promotion_requests WHERE project_id = 'project-beta' ORDER BY request_id",
        "SELECT * FROM knowledge_review_requests WHERE project_id = 'project-beta' ORDER BY review_id",
        "SELECT * FROM knowledge_retention_policies WHERE project_id = 'project-beta'",
        "SELECT * FROM knowledge_boundary_settings WHERE project_id = 'project-beta'",
        "SELECT * FROM knowledge_deletion_log WHERE project_id <> 'project-alpha' ORDER BY deleted_at, knowledge_id",
    ];
    queries.iter().map(|sql| dump_rows(&raw, sql)).collect()
}

#[test]
fn retention_policy_and_purge_across_layers_with_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).unwrap();
    let policy = RetentionPolicy {
        session_ttl_seconds: 60,
        task_ttl_seconds: 120,
        project_ttl_seconds: 300,
    };

    // Policy validation fails closed and writes nothing.
    assert_eq!(
        error_label(orch.set_knowledge_retention_policy(
            &RetentionPolicyDraft {
                project_id: ALPHA,
                policy: RetentionPolicy {
                    session_ttl_seconds: 0,
                    task_ttl_seconds: 60,
                    project_ttl_seconds: 300,
                },
                actor: "owner",
            },
            &clock,
            &redactor,
        )),
        "knowledge_input"
    );
    assert_eq!(
        error_label(orch.set_knowledge_retention_policy(
            &RetentionPolicyDraft {
                project_id: "global",
                policy: policy.clone(),
                actor: "owner",
            },
            &clock,
            &redactor,
        )),
        "knowledge_identity"
    );
    assert_eq!(
        error_label(orch.set_knowledge_retention_policy(
            &RetentionPolicyDraft {
                project_id: ALPHA,
                policy: policy.clone(),
                actor: "bad actor",
            },
            &clock,
            &redactor,
        )),
        "knowledge_identity"
    );
    assert_eq!(
        error_label(orch.set_knowledge_retention_policy(
            &RetentionPolicyDraft {
                project_id: ALPHA,
                policy: policy.clone(),
                actor: "owner",
            },
            &clock,
            &ChangingRedactor,
        )),
        "knowledge_redaction"
    );
    assert!(orch.knowledge_retention_policy(ALPHA).unwrap().is_none());
    let stored = orch
        .set_knowledge_retention_policy(
            &RetentionPolicyDraft {
                project_id: ALPHA,
                policy: policy.clone(),
                actor: "owner",
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(stored.policy, policy);
    assert_eq!(stored.updated_at, NOW);
    assert_eq!(
        orch.knowledge_retention_policy(ALPHA)
            .unwrap()
            .unwrap()
            .policy,
        policy
    );
    assert_eq!(
        error_label(orch.knowledge_retention_policy("global")),
        "knowledge_identity"
    );

    // Records across all six layers plus global memory and a captured
    // preference with a pending global promotion.
    let mut keep = draft(
        ALPHA,
        "keep-persistent",
        KnowledgeLayer::ProjectKnowledge,
        "Keep",
        "keep content",
    );
    keep.retention = RetentionClass::Persistent;
    orch.save_knowledge_record(&keep, &clock, &redactor)
        .unwrap();
    let mut global_draft = draft(
        "global",
        "global-keep",
        KnowledgeLayer::GlobalMemory,
        "Global keep",
        "global keep content",
    );
    global_draft.retention = RetentionClass::Persistent;
    orch.save_knowledge_record(&global_draft, &clock, &redactor)
        .unwrap();
    let mut explicit = draft(
        ALPHA,
        "exp-explicit",
        KnowledgeLayer::ProjectKnowledge,
        "Explicit",
        "explicit expiring content",
    );
    explicit.retention = RetentionClass::Persistent;
    explicit.expires_at = Some(NOW + 10);
    orch.save_knowledge_record(&explicit, &clock, &redactor)
        .unwrap();
    let mut session = draft(
        ALPHA,
        "exp-session-a",
        KnowledgeLayer::TemporarySessionContext,
        "Session",
        "session expiring content",
    );
    session.retention = RetentionClass::Session;
    orch.save_knowledge_record(&session, &clock, &redactor)
        .unwrap();
    let mut sensitive_session = draft(
        ALPHA,
        "exp-session-sensitive",
        KnowledgeLayer::AgentAssignmentContext,
        "Sensitive session",
        "sensitive session expiring content",
    );
    sensitive_session.retention = RetentionClass::Session;
    sensitive_session.sensitivity = Sensitivity::Sensitive;
    orch.save_knowledge_record(&sensitive_session, &clock, &redactor)
        .unwrap();
    let mut task = draft(
        ALPHA,
        "exp-task",
        KnowledgeLayer::RetainedTaskState,
        "Task",
        "task expiring content",
    );
    task.retention = RetentionClass::Task;
    orch.save_knowledge_record(&task, &clock, &redactor)
        .unwrap();
    let artifact = draft(
        ALPHA,
        "exp-project-artifact",
        KnowledgeLayer::RetainedArtifact,
        "Artifact",
        "artifact expiring content",
    );
    orch.save_knowledge_record(&artifact, &clock, &redactor)
        .unwrap();
    let captured = orch
        .capture_preference(
            &PreferenceCapture {
                project_id: ALPHA,
                preference_id: "pref-ret",
                knowledge_id: "pref-ret-record",
                title: "Tab style",
                signal: PreferenceSignal {
                    text: "prefer tabs over spaces".to_string(),
                    explicit: true,
                    repetitions: 1,
                },
                action: PreferenceAction::SaveGlobally,
                promotion_request_id: Some("ret-req"),
                target_knowledge_id: Some("global-ret-record"),
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(captured.wrote_knowledge_record);
    assert_eq!(
        orch.list_knowledge_promotion_requests(ALPHA, 64).unwrap()[0].status,
        "pending"
    );
    assert_eq!(
        orch.list_knowledge_preferences(ALPHA, 64).unwrap()[0].status,
        "pending_global_promotion"
    );

    orch.save_knowledge_record(
        &draft(
            BETA,
            "beta-keep-during-purge",
            KnowledgeLayer::ProjectKnowledge,
            "Beta keep",
            "beta keep during purge",
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    let other_before = {
        let raw = Connection::open(&db_path).unwrap();
        (
            dump_rows(
                &raw,
                "SELECT * FROM knowledge_records WHERE project_id IN ('project-beta', 'global') ORDER BY project_id, knowledge_id",
            ),
            dump_rows(
                &raw,
                "SELECT * FROM knowledge_deletion_log WHERE project_id = 'project-beta' ORDER BY rowid",
            ),
        )
    };

    // Explicit expiry is purged first without touching unexpired classes;
    // a changing redactor fails closed before any write.
    clock.advance(10);
    assert_eq!(
        error_label(orch.apply_knowledge_retention(
            ALPHA,
            "owner",
            false,
            &clock,
            &ChangingRedactor
        )),
        "knowledge_redaction"
    );
    let first = orch
        .apply_knowledge_retention(ALPHA, "owner", false, &clock, &redactor)
        .unwrap();
    assert!(first.policy_applied);
    assert_eq!(first.removed_records, 1);
    assert_eq!(first.removed_explicit_expiry, 1);
    assert_eq!(first.purged_ids, vec!["exp-explicit".to_string()]);
    assert_eq!(first.purged_at, NOW + 10);
    assert_eq!(first.remaining_records, 6);
    {
        let raw = Connection::open(&db_path).unwrap();
        let row: (i64, i64) = raw
            .query_row(
                "SELECT authorized, deleted_at FROM knowledge_deletion_log
                 WHERE project_id = 'project-alpha' AND knowledge_id = 'exp-explicit'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(row, (0, NOW + 10));
    }

    // Session TTL expiry closes the pending sensitive review.
    clock.set(NOW + 60);
    let second = orch
        .apply_knowledge_retention(ALPHA, "owner", true, &clock, &redactor)
        .unwrap();
    assert_eq!(second.removed_records, 2);
    assert_eq!(second.removed_session, 2);
    assert_eq!(
        second.purged_ids,
        vec![
            "exp-session-a".to_string(),
            "exp-session-sensitive".to_string()
        ]
    );
    assert_eq!(second.closed_reviews, 1);
    assert_eq!(second.remaining_records, 4);
    let reviews = orch.list_knowledge_reviews(ALPHA, 64).unwrap();
    let session_review = reviews
        .iter()
        .find(|review| review.knowledge_id == "exp-session-sensitive")
        .unwrap();
    assert_eq!(session_review.status, "closed");
    assert_eq!(session_review.decision.as_deref(), Some("delete_entry"));
    assert_eq!(session_review.actor.as_deref(), Some("owner"));
    assert_eq!(session_review.decided_at, Some(NOW + 60));

    // Rollback proof: the trigger fires after the record row was deleted and
    // rolls the whole purge back.
    let now = clock.now_unix_seconds();
    let mut rollback = draft(
        ALPHA,
        "rollback-expired",
        KnowledgeLayer::ProjectKnowledge,
        "Rollback",
        "rollback content",
    );
    rollback.expires_at = Some(now + 1);
    orch.save_knowledge_record(&rollback, &clock, &redactor)
        .unwrap();
    clock.advance(1);
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute_batch(
            "CREATE TRIGGER probe_retention_rollback
             BEFORE INSERT ON knowledge_deletion_log
             WHEN NEW.knowledge_id = 'rollback-expired'
               AND NOT EXISTS (SELECT 1 FROM knowledge_records
                               WHERE project_id = NEW.project_id
                                 AND knowledge_id = NEW.knowledge_id)
             BEGIN
                 SELECT RAISE(ABORT, 'probe');
             END;",
        )
        .unwrap();
    }
    assert!(
        orch.apply_knowledge_retention(ALPHA, "owner", true, &clock, &redactor)
            .is_err()
    );
    assert!(orch.get_knowledge_record(ALPHA, "rollback-expired").is_ok());
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_deletion_log WHERE knowledge_id = 'rollback-expired'"
        ),
        0
    );
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute_batch("DROP TRIGGER probe_retention_rollback;")
            .unwrap();
    }
    let after_rollback = orch
        .apply_knowledge_retention(ALPHA, "owner", true, &clock, &redactor)
        .unwrap();
    assert_eq!(after_rollback.removed_explicit_expiry, 1);
    assert_eq!(
        after_rollback.purged_ids,
        vec!["rollback-expired".to_string()]
    );

    // A misplaced global-memory row with a pending quarantine review is
    // purged by explicit expiry and its review closes as deleted_misplaced.
    let misplaced_at = clock.now_unix_seconds();
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute(
            "INSERT INTO knowledge_records
                (project_id, knowledge_id, layer, scope_id, origin, title, content,
                 verification, confidence_percent, sensitivity, retention, revision,
                 sources, user_authored, created_at, updated_at, expires_at, memory_kind)
             VALUES (?1, 'misplaced-purge', 'global_memory', 'scope-1', 'explicit',
                     'Misplaced purge', 'misplaced purge body', 'verified', 90, 'internal',
                     'persistent', 1, '[]', 0, ?2, ?2, ?3, 'fact')",
            rusqlite::params![ALPHA, misplaced_at, misplaced_at + 1],
        )
        .unwrap();
    }
    let misplaced_review = orch
        .request_knowledge_review(ALPHA, "misplaced-purge", &clock)
        .unwrap();
    assert_eq!(misplaced_review.target_kind, "quarantined_record");
    assert_eq!(misplaced_review.status, "pending");
    clock.advance(1);
    let misplaced_outcome = orch
        .apply_knowledge_retention(ALPHA, "owner", true, &clock, &redactor)
        .unwrap();
    assert_eq!(misplaced_outcome.removed_explicit_expiry, 1);
    assert_eq!(
        misplaced_outcome.purged_ids,
        vec!["misplaced-purge".to_string()]
    );
    assert_eq!(misplaced_outcome.closed_reviews, 1);
    let reviews = orch.list_knowledge_reviews(ALPHA, 64).unwrap();
    let misplaced_closed = reviews
        .iter()
        .find(|review| review.knowledge_id == "misplaced-purge")
        .unwrap();
    assert_eq!(misplaced_closed.status, "closed");
    assert_eq!(
        misplaced_closed.decision.as_deref(),
        Some("deleted_misplaced")
    );
    assert_eq!(misplaced_closed.actor.as_deref(), Some("owner"));
    assert_eq!(misplaced_closed.decided_at, Some(misplaced_at + 1));

    // Task and project TTLs purge the remaining class records and decline the
    // pending promotion of the purged preference record; persistent and global
    // records stay.
    clock.set(NOW + 300);
    let third = orch
        .apply_knowledge_retention(ALPHA, "owner", true, &clock, &redactor)
        .unwrap();
    assert_eq!(third.removed_records, 3);
    assert_eq!(third.removed_task, 1);
    assert_eq!(third.removed_project, 2);
    assert_eq!(
        third.purged_ids,
        vec![
            "exp-project-artifact".to_string(),
            "exp-task".to_string(),
            "pref-ret-record".to_string()
        ]
    );
    assert_eq!(third.declined_promotions, 1);
    assert_eq!(third.remaining_records, 1);
    let promotions = orch.list_knowledge_promotion_requests(ALPHA, 64).unwrap();
    assert_eq!(promotions.len(), 1);
    assert_eq!(promotions[0].status, "declined");
    assert_eq!(promotions[0].approval_ref, None);
    assert_eq!(promotions[0].decided_at, Some(NOW + 300));
    let preferences = orch.list_knowledge_preferences(ALPHA, 64).unwrap();
    assert_eq!(preferences[0].status, "declined");
    assert_eq!(preferences[0].updated_at, NOW + 300);
    assert!(orch.get_knowledge_record(ALPHA, "keep-persistent").is_ok());
    assert!(orch.get_knowledge_record("global", "global-keep").is_ok());
    let empty = orch
        .apply_knowledge_retention(ALPHA, "owner", true, &clock, &redactor)
        .unwrap();
    assert_eq!(empty.removed_records, 0);
    assert!(empty.purged_ids.is_empty());
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_deletion_log WHERE project_id = 'project-alpha'"
        ),
        8
    );
    let other_after = {
        let raw = Connection::open(&db_path).unwrap();
        (
            dump_rows(
                &raw,
                "SELECT * FROM knowledge_records WHERE project_id IN ('project-beta', 'global') ORDER BY project_id, knowledge_id",
            ),
            dump_rows(
                &raw,
                "SELECT * FROM knowledge_deletion_log WHERE project_id = 'project-beta' ORDER BY rowid",
            ),
        )
    };
    assert_eq!(other_before, other_after);
    assert!(!db_contains(&db_path, CANARY));
}

#[test]
fn retention_authorization_refuses_user_authored_without_flag() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).unwrap();
    let no_policy = orch
        .apply_knowledge_retention(BETA, "owner", true, &clock, &redactor)
        .unwrap();
    assert!(!no_policy.policy_applied);
    assert_eq!(no_policy.removed_records, 0);
    assert_eq!(no_policy.purged_at, NOW);
    assert_eq!(no_policy.remaining_records, 0);
    let mut user_exp = draft(
        ALPHA,
        "user-exp",
        KnowledgeLayer::ProjectKnowledge,
        "User expiry",
        "user expiring content",
    );
    user_exp.user_authored = true;
    user_exp.expires_at = Some(NOW + 5);
    orch.save_knowledge_record(&user_exp, &clock, &redactor)
        .unwrap();
    let mut auto_exp = draft(
        ALPHA,
        "auto-exp",
        KnowledgeLayer::RetainedArtifact,
        "Auto expiry",
        "auto expiring content",
    );
    auto_exp.expires_at = Some(NOW + 5);
    orch.save_knowledge_record(&auto_exp, &clock, &redactor)
        .unwrap();
    clock.advance(5);
    assert_eq!(
        error_label(orch.apply_knowledge_retention(ALPHA, "owner", false, &clock, &redactor)),
        "knowledge_delete_authorization_required"
    );
    assert!(orch.get_knowledge_record(ALPHA, "user-exp").is_ok());
    assert!(orch.get_knowledge_record(ALPHA, "auto-exp").is_ok());
    assert_eq!(
        count_query(&db_path, "SELECT COUNT(*) FROM knowledge_deletion_log"),
        0
    );
    assert_eq!(
        error_label(orch.apply_knowledge_retention("global", "owner", true, &clock, &redactor)),
        "knowledge_identity"
    );
    assert_eq!(
        error_label(orch.apply_knowledge_retention(ALPHA, "bad actor", true, &clock, &redactor)),
        "knowledge_identity"
    );
    let purged = orch
        .apply_knowledge_retention(ALPHA, "owner", true, &clock, &redactor)
        .unwrap();
    assert_eq!(purged.removed_explicit_expiry, 2);
    assert_eq!(
        purged.purged_ids,
        vec!["auto-exp".to_string(), "user-exp".to_string()]
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_deletion_log WHERE project_id = 'project-alpha' AND authorized = 1"
        ),
        2
    );
    assert_eq!(
        storage_label(orch.database_mut().set_knowledge_retention_policy(
            &RetentionPolicyDraft {
                project_id: ALPHA,
                policy: RetentionPolicy {
                    session_ttl_seconds: 0,
                    task_ttl_seconds: 1,
                    project_ttl_seconds: 1,
                },
                actor: "owner",
            },
            &clock,
            &redactor,
        )),
        "knowledge_input"
    );
}

#[test]
fn project_deletion_removes_every_table_and_preserves_log_global_and_other_projects() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).unwrap();
    let alpha_snapshot = parse_project_snapshot(ALPHA_SOURCE).unwrap();
    let beta_snapshot = parse_project_snapshot(BETA_SOURCE).unwrap();
    orch.index_project_snapshot(&alpha_snapshot, &clock, &redactor)
        .unwrap();
    orch.index_project_snapshot(&beta_snapshot, &clock, &redactor)
        .unwrap();
    orch.save_knowledge_record(
        &draft(
            ALPHA,
            "alpha-normal",
            KnowledgeLayer::ProjectKnowledge,
            "Alpha normal",
            "alpha normal content",
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    let mut sensitive = draft(
        ALPHA,
        "alpha-sensitive",
        KnowledgeLayer::ProjectKnowledge,
        "Alpha sensitive",
        "alpha sensitive content",
    );
    sensitive.sensitivity = Sensitivity::Sensitive;
    orch.save_knowledge_record(&sensitive, &clock, &redactor)
        .unwrap();
    orch.capture_preference(
        &PreferenceCapture {
            project_id: ALPHA,
            preference_id: "pref-del",
            knowledge_id: "pref-del-record",
            title: "Delete preference",
            signal: PreferenceSignal {
                text: "prefer tabs over spaces".to_string(),
                explicit: true,
                repetitions: 1,
            },
            action: PreferenceAction::SaveGlobally,
            promotion_request_id: Some("req-del"),
            target_knowledge_id: Some("global-del-record"),
        },
        &clock,
        &redactor,
    )
    .unwrap();
    orch.save_knowledge_record(
        &draft(
            ALPHA,
            "old-alpha",
            KnowledgeLayer::ProjectKnowledge,
            "Old alpha",
            "old alpha content",
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    orch.delete_knowledge_record(ALPHA, "old-alpha", "owner", true, &clock, &redactor)
        .unwrap();
    orch.save_knowledge_record(
        &draft(
            BETA,
            "beta-keep",
            KnowledgeLayer::ProjectKnowledge,
            "Beta keep",
            "beta keep content",
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    let mut global_draft = draft(
        "global",
        "global-keep",
        KnowledgeLayer::GlobalMemory,
        "Global keep",
        "global keep content",
    );
    global_draft.retention = RetentionClass::Persistent;
    orch.save_knowledge_record(&global_draft, &clock, &redactor)
        .unwrap();
    orch.configure_knowledge_boundary(
        &BoundarySettingsDraft {
            project_id: ALPHA,
            opted_out: false,
            analytics_consent: true,
            actor: "owner",
        },
        &clock,
        &redactor,
    )
    .unwrap();
    orch.configure_knowledge_boundary(
        &BoundarySettingsDraft {
            project_id: BETA,
            opted_out: false,
            analytics_consent: true,
            actor: "owner",
        },
        &clock,
        &redactor,
    )
    .unwrap();
    orch.set_knowledge_retention_policy(
        &RetentionPolicyDraft {
            project_id: ALPHA,
            policy: RetentionPolicy {
                session_ttl_seconds: 60,
                task_ttl_seconds: 120,
                project_ttl_seconds: 300,
            },
            actor: "owner",
        },
        &clock,
        &redactor,
    )
    .unwrap();

    let before = preserved_snapshot(&db_path);
    assert_eq!(
        error_label(orch.delete_project_knowledge("global", "owner", true, &clock, &redactor)),
        "knowledge_identity"
    );
    assert_eq!(
        error_label(orch.delete_project_knowledge(ALPHA, "owner", false, &clock, &redactor)),
        "knowledge_delete_authorization_required"
    );
    assert_eq!(orch.list_knowledge_records(ALPHA, 64).unwrap().len(), 3);
    assert_eq!(
        error_label(orch.delete_project_knowledge(ALPHA, "owner", true, &clock, &ChangingRedactor)),
        "knowledge_redaction"
    );
    assert_eq!(orch.list_knowledge_records(ALPHA, 64).unwrap().len(), 3);

    // Rollback proof: the trigger fires when boundary settings are deleted
    // last, after records, index rows and preferences were already deleted.
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute_batch(
            "CREATE TRIGGER probe_project_delete_rollback
             BEFORE DELETE ON knowledge_boundary_settings
             WHEN NOT EXISTS (SELECT 1 FROM knowledge_records WHERE project_id = OLD.project_id)
             BEGIN
                 SELECT RAISE(ABORT, 'probe');
             END;",
        )
        .unwrap();
    }
    assert!(
        orch.delete_project_knowledge(ALPHA, "owner", true, &clock, &redactor)
            .is_err()
    );
    assert_eq!(orch.list_knowledge_records(ALPHA, 64).unwrap().len(), 3);
    assert_eq!(orch.list_index_scopes(ALPHA).unwrap().len(), 1);
    assert_eq!(orch.list_knowledge_preferences(ALPHA, 64).unwrap().len(), 1);
    assert_eq!(
        orch.list_knowledge_promotion_requests(ALPHA, 64)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(orch.list_knowledge_reviews(ALPHA, 64).unwrap().len(), 1);
    assert!(orch.knowledge_retention_policy(ALPHA).unwrap().is_some());
    assert!(
        orch.knowledge_boundary_settings(ALPHA)
            .unwrap()
            .analytics_consent
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_deletion_log WHERE project_id = 'project-alpha'"
        ),
        1
    );
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute_batch("DROP TRIGGER probe_project_delete_rollback;")
            .unwrap();
    }

    let deleted = orch
        .delete_project_knowledge(ALPHA, "owner", true, &clock, &redactor)
        .unwrap();
    assert_eq!(deleted.deleted_records, 3);
    assert_eq!(deleted.deleted_index_entries, 25);
    assert_eq!(deleted.deleted_index_states, 1);
    assert_eq!(deleted.deleted_exclusions, 6);
    assert_eq!(deleted.deleted_preferences, 1);
    assert_eq!(deleted.deleted_promotion_requests, 1);
    assert_eq!(deleted.deleted_review_requests, 1);
    assert_eq!(deleted.deleted_retention_policy, 1);
    assert_eq!(deleted.deleted_boundary_settings, 1);
    assert_eq!(deleted.deletion_log_entries, 3);
    assert_eq!(deleted.deleted_at, NOW);
    assert!(orch.list_knowledge_records(ALPHA, 64).unwrap().is_empty());
    assert!(orch.list_index_scopes(ALPHA).unwrap().is_empty());
    assert!(
        orch.list_knowledge_preferences(ALPHA, 64)
            .unwrap()
            .is_empty()
    );
    assert!(
        orch.list_knowledge_promotion_requests(ALPHA, 64)
            .unwrap()
            .is_empty()
    );
    assert!(orch.list_knowledge_reviews(ALPHA, 64).unwrap().is_empty());
    assert!(orch.knowledge_retention_policy(ALPHA).unwrap().is_none());
    let settings = orch.knowledge_boundary_settings(ALPHA).unwrap();
    assert!(!settings.opted_out);
    assert!(!settings.analytics_consent);
    assert!(settings.updated_by.is_none());
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_deletion_log WHERE project_id = 'project-alpha'"
        ),
        4
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_deletion_log WHERE project_id = 'project-alpha' AND actor = 'owner' AND authorized = 1"
        ),
        4
    );
    assert_eq!(preserved_snapshot(&db_path), before);
    let repeated = orch
        .delete_project_knowledge(ALPHA, "owner", true, &clock, &redactor)
        .unwrap();
    assert_eq!(repeated.deleted_records, 0);
    assert_eq!(repeated.deleted_index_entries, 0);
    assert_eq!(repeated.deleted_preferences, 0);
    assert_eq!(repeated.deleted_boundary_settings, 0);
    assert_eq!(repeated.deletion_log_entries, 0);
    assert_eq!(repeated.deleted_at, NOW);
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_deletion_log WHERE project_id = 'project-alpha'"
        ),
        4
    );
    assert!(!db_contains(&db_path, CANARY));
}

#[test]
fn redacted_export_excludes_sensitive_quarantined_expired_and_audits() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).unwrap();
    let alpha_snapshot = parse_project_snapshot(ALPHA_SOURCE).unwrap();
    orch.index_project_snapshot(&alpha_snapshot, &clock, &redactor)
        .unwrap();
    orch.save_knowledge_record(
        &draft(
            ALPHA,
            "exp-internal",
            KnowledgeLayer::ProjectKnowledge,
            "Internal export",
            "internal export content",
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    let mut public = draft(
        ALPHA,
        "exp-public",
        KnowledgeLayer::ProjectKnowledge,
        "Public export",
        "public export content",
    );
    public.sensitivity = Sensitivity::Public;
    public.verification = VerificationStatus::Unverified;
    orch.save_knowledge_record(&public, &clock, &redactor)
        .unwrap();
    let mut sensitive = draft(
        ALPHA,
        "exp-sensitive",
        KnowledgeLayer::ProjectKnowledge,
        "Sensitive export",
        "sensitive export content",
    );
    sensitive.sensitivity = Sensitivity::Sensitive;
    orch.save_knowledge_record(&sensitive, &clock, &redactor)
        .unwrap();
    let mut restricted = draft(
        ALPHA,
        "exp-restricted",
        KnowledgeLayer::ProjectKnowledge,
        "Restricted export",
        "restricted export content",
    );
    restricted.sensitivity = Sensitivity::Restricted;
    orch.save_knowledge_record(&restricted, &clock, &redactor)
        .unwrap();
    let mut expired = draft(
        ALPHA,
        "exp-expired",
        KnowledgeLayer::ProjectKnowledge,
        "Expired export",
        "expired export content",
    );
    expired.expires_at = Some(NOW + 5);
    orch.save_knowledge_record(&expired, &clock, &redactor)
        .unwrap();
    orch.save_knowledge_record(
        &draft(
            BETA,
            "beta-secret",
            KnowledgeLayer::ProjectKnowledge,
            "Beta only",
            "beta only marker",
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute(
            "INSERT INTO knowledge_records
                (project_id, knowledge_id, layer, scope_id, origin, title, content,
                 verification, confidence_percent, sensitivity, retention, revision,
                 sources, user_authored, created_at, updated_at, expires_at, memory_kind)
             VALUES (?1, 'misplaced-global', 'global_memory', 'scope-1', 'explicit',
                     'Misplaced row', 'misplaced body alpha-only', 'verified', 90, 'internal',
                     'persistent', 1, '[]', 1, 100, 100, NULL, 'fact')",
            [ALPHA],
        )
        .unwrap();
    }
    clock.advance(5);
    let records_before = orch.list_knowledge_records(ALPHA, 64).unwrap();
    let scopes_before = orch.list_index_scopes(ALPHA).unwrap();

    let exported = orch
        .export_project_knowledge(ALPHA, "export-1", "owner", false, &clock, &redactor)
        .unwrap();
    let ids: Vec<&str> = exported
        .exported_records
        .iter()
        .map(|record| record.knowledge_id.as_str())
        .collect();
    assert_eq!(ids, vec!["exp-internal", "exp-public"]);
    assert_eq!(exported.excluded_quarantined_count, 1);
    assert_eq!(exported.excluded_expired_count, 1);
    assert_eq!(exported.excluded_sensitive_count, 1);
    assert_eq!(exported.excluded_restricted_count, 1);
    assert_eq!(exported.index_scopes.len(), 1);
    assert_eq!(exported.index_scopes[0].entry_count, 25);
    assert_eq!(exported.index_scopes[0].file_count, 10);
    assert_eq!(exported.index_scopes[0].symbol_count, 15);
    assert_eq!(exported.index_scopes[0].exclusion_count, 6);
    assert_eq!(exported.exclusions.len(), 6);
    assert_eq!(exported.audit.project_id, ALPHA);
    assert_eq!(exported.audit.export_id, "export-1");
    assert_eq!(exported.audit.kind, "project");
    assert_eq!(exported.audit.actor, "owner");
    assert_eq!(exported.audit.record_count, 2);
    assert_eq!(exported.audit.excluded_count, 4);
    assert_eq!(exported.audit.exported_at, NOW + 5);
    {
        let raw = Connection::open(&db_path).unwrap();
        let row: (String, String, String, i64, i64, i64) = raw
            .query_row(
                "SELECT kind, actor, project_id, record_count, excluded_count, exported_at
                 FROM knowledge_export_audit WHERE project_id = ?1 AND export_id = 'export-1'",
                [ALPHA],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            row,
            (
                "project".to_string(),
                "owner".to_string(),
                ALPHA.to_string(),
                2,
                4,
                NOW + 5
            )
        );
    }
    assert_eq!(
        orch.list_knowledge_records(ALPHA, 64).unwrap(),
        records_before
    );
    assert_eq!(orch.list_index_scopes(ALPHA).unwrap(), scopes_before);

    assert_eq!(
        error_label(
            orch.export_project_knowledge(ALPHA, "export-1", "owner", false, &clock, &redactor)
        ),
        "knowledge_export_exists"
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_export_audit WHERE project_id = 'project-alpha'"
        ),
        1
    );
    let with_sensitive = orch
        .export_project_knowledge(ALPHA, "export-2", "owner", true, &clock, &redactor)
        .unwrap();
    let ids: Vec<&str> = with_sensitive
        .exported_records
        .iter()
        .map(|record| record.knowledge_id.as_str())
        .collect();
    assert_eq!(ids, vec!["exp-internal", "exp-public", "exp-sensitive"]);
    assert_eq!(with_sensitive.excluded_sensitive_count, 0);
    assert_eq!(with_sensitive.excluded_restricted_count, 1);
    assert_eq!(with_sensitive.excluded_expired_count, 1);
    assert_eq!(with_sensitive.excluded_quarantined_count, 1);
    assert_eq!(with_sensitive.audit.record_count, 3);
    assert_eq!(
        error_label(orch.export_project_knowledge(
            ALPHA,
            "export-redact",
            "owner",
            false,
            &clock,
            &ChangingRedactor
        )),
        "knowledge_redaction"
    );
    assert_eq!(
        error_label(orch.export_project_knowledge(
            ALPHA,
            "export-payload",
            "owner",
            false,
            &clock,
            &PayloadChangingRedactor
        )),
        "knowledge_redaction"
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_export_audit WHERE project_id = 'project-alpha'"
        ),
        2
    );
    // A complete project export payload is redaction-checked with the exact
    // documented key set, and export ids are unique across kinds per project.
    orch.configure_knowledge_boundary(
        &BoundarySettingsDraft {
            project_id: ALPHA,
            opted_out: false,
            analytics_consent: true,
            actor: "owner",
        },
        &clock,
        &redactor,
    )
    .unwrap();
    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &AggregateExportRequest {
                requester_project: ALPHA,
                export_id: "export-1",
                contributing_projects: &[ALPHA],
                min_group_size: Some(1),
                actor: "owner",
            },
            &clock,
            &redactor,
        )),
        "knowledge_export_exists"
    );
    let recording = KeyRecordingRedactor::default();
    let keyed_export = orch
        .export_project_knowledge(ALPHA, "export-keys", "owner", false, &clock, &recording)
        .unwrap();
    assert_eq!(keyed_export.exported_records.len(), 2);
    assert_eq!(
        *recording.keys.borrow(),
        vec![
            "excluded_expired_count",
            "excluded_quarantined_count",
            "excluded_restricted_count",
            "excluded_sensitive_count",
            "exclusions",
            "export_id",
            "exported_at",
            "index_scopes",
            "project_id",
            "records",
        ]
    );
    assert_eq!(
        error_label(
            orch.export_project_knowledge(ALPHA, "bad id!", "owner", false, &clock, &redactor)
        ),
        "knowledge_identity"
    );
    assert_eq!(
        error_label(orch.export_project_knowledge(
            "global",
            "export-global",
            "owner",
            false,
            &clock,
            &redactor
        )),
        "knowledge_identity"
    );
    assert_eq!(
        error_label(orch.export_project_knowledge(
            ALPHA,
            "export-actor",
            "bad actor",
            false,
            &clock,
            &redactor
        )),
        "knowledge_identity"
    );
    let beta_export = orch
        .export_project_knowledge(BETA, "export-1", "owner", false, &clock, &redactor)
        .unwrap();
    assert_eq!(beta_export.exported_records.len(), 1);
    assert_eq!(beta_export.exported_records[0].knowledge_id, "beta-secret");
    assert!(
        beta_export
            .exported_records
            .iter()
            .all(|record| !record.knowledge_id.starts_with("exp-"))
    );
    let serialized = json!({
        "records": exported.exported_records,
        "scopes": exported.index_scopes.len(),
        "exclusions": exported.exclusions.len(),
    })
    .to_string();
    assert!(!serialized.contains("beta-secret"));
    assert!(!serialized.contains("misplaced-global"));
    assert!(!serialized.contains(CANARY));
    assert_eq!(
        count_query(&db_path, "SELECT COUNT(*) FROM knowledge_export_audit"),
        4
    );
    {
        let raw = Connection::open(&db_path).unwrap();
        assert!(
            raw.execute("UPDATE knowledge_export_audit SET record_count = 0", [])
                .is_err()
        );
        assert!(
            raw.execute("DELETE FROM knowledge_export_audit", [])
                .is_err()
        );
    }
    assert_eq!(
        count_query(&db_path, "SELECT COUNT(*) FROM knowledge_export_audit"),
        4
    );
    assert!(!db_contains(&db_path, CANARY));
}

#[test]
fn boundary_opt_out_blocks_index_rebuild_and_search() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).unwrap();
    let alpha_snapshot = parse_project_snapshot(ALPHA_SOURCE).unwrap();
    let beta_snapshot = parse_project_snapshot(BETA_SOURCE).unwrap();

    let default = orch.knowledge_boundary_settings(ALPHA).unwrap();
    assert!(!default.opted_out);
    assert!(!default.analytics_consent);
    assert!(default.updated_by.is_none());
    assert!(default.updated_at.is_none());
    assert_eq!(
        error_label(orch.configure_knowledge_boundary(
            &BoundarySettingsDraft {
                project_id: ALPHA,
                opted_out: true,
                analytics_consent: true,
                actor: "owner",
            },
            &clock,
            &ChangingRedactor,
        )),
        "knowledge_redaction"
    );
    assert_eq!(
        error_label(orch.configure_knowledge_boundary(
            &BoundarySettingsDraft {
                project_id: ALPHA,
                opted_out: true,
                analytics_consent: true,
                actor: "bad actor",
            },
            &clock,
            &redactor,
        )),
        "knowledge_identity"
    );
    assert_eq!(
        error_label(orch.configure_knowledge_boundary(
            &BoundarySettingsDraft {
                project_id: "global",
                opted_out: true,
                analytics_consent: true,
                actor: "owner",
            },
            &clock,
            &redactor,
        )),
        "knowledge_identity"
    );
    assert_eq!(
        error_label(orch.knowledge_boundary_settings("global")),
        "knowledge_identity"
    );
    let configured = orch
        .configure_knowledge_boundary(
            &BoundarySettingsDraft {
                project_id: ALPHA,
                opted_out: true,
                analytics_consent: true,
                actor: "owner",
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(configured.opted_out);
    assert!(configured.analytics_consent);
    assert_eq!(configured.updated_by.as_deref(), Some("owner"));
    assert_eq!(configured.updated_at, Some(NOW));

    assert_eq!(
        error_label(orch.index_project_snapshot(&alpha_snapshot, &clock, &redactor)),
        "knowledge_project_opted_out"
    );
    assert!(orch.list_index_scopes(ALPHA).unwrap().is_empty());
    assert_eq!(
        error_label(orch.rebuild_project_index(&alpha_snapshot, &clock, &redactor)),
        "knowledge_project_opted_out"
    );
    assert_eq!(
        error_label(orch.search_project_knowledge(&request(ALPHA, "alpha"), &[])),
        "knowledge_project_opted_out"
    );
    assert_eq!(
        error_label(orch.search_project_knowledge_with_scorer(
            &request(ALPHA, "alpha"),
            &[],
            Some(&FixtureSemanticScorer),
        )),
        "knowledge_project_opted_out"
    );
    // Records, listing and deletion stay available while opted out, and other
    // projects keep indexing.
    orch.save_knowledge_record(
        &draft(
            ALPHA,
            "optout-record",
            KnowledgeLayer::ProjectKnowledge,
            "Optout record",
            "optout record content",
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    assert_eq!(orch.list_knowledge_records(ALPHA, 64).unwrap().len(), 1);
    assert_eq!(
        error_label(orch.prune_index_scope(ALPHA, "main", "main")),
        "knowledge_scope_not_found"
    );
    // Opt-out is checked before snapshot/request validation.
    let mut invalid_snapshot = alpha_snapshot.clone();
    invalid_snapshot.revision = "bad revision".to_string();
    assert_eq!(
        error_label(orch.index_project_snapshot(&invalid_snapshot, &clock, &redactor)),
        "knowledge_project_opted_out"
    );
    assert_eq!(
        error_label(orch.rebuild_project_index(&invalid_snapshot, &clock, &redactor)),
        "knowledge_project_opted_out"
    );
    let mut invalid_request = request(ALPHA, "alpha");
    invalid_request.query = String::new();
    assert_eq!(
        error_label(orch.search_project_knowledge(&invalid_request, &[])),
        "knowledge_project_opted_out"
    );
    // Flags, exclusions, freshness, retention, deletion and export stay
    // available while opted out.
    assert!(
        orch.knowledge_flags(ALPHA)
            .unwrap()
            .iter()
            .all(|flag| flag.project_id == ALPHA)
    );
    assert!(
        orch.database()
            .list_knowledge_exclusions(ALPHA)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        orch.index_freshness(&alpha_snapshot).unwrap().status,
        "index_missing"
    );
    let freeze = orch
        .set_knowledge_retention_policy(
            &RetentionPolicyDraft {
                project_id: ALPHA,
                policy: RetentionPolicy {
                    session_ttl_seconds: 60,
                    task_ttl_seconds: 120,
                    project_ttl_seconds: 300,
                },
                actor: "owner",
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(freeze.policy.project_ttl_seconds, 300);
    let empty_purge = orch
        .apply_knowledge_retention(ALPHA, "owner", true, &clock, &redactor)
        .unwrap();
    assert_eq!(empty_purge.removed_records, 0);
    let opted_export = orch
        .export_project_knowledge(ALPHA, "optout-export", "owner", false, &clock, &redactor)
        .unwrap();
    assert_eq!(opted_export.exported_records.len(), 1);
    orch.configure_knowledge_boundary(
        &BoundarySettingsDraft {
            project_id: "project-delete",
            opted_out: true,
            analytics_consent: false,
            actor: "owner",
        },
        &clock,
        &redactor,
    )
    .unwrap();
    orch.save_knowledge_record(
        &draft(
            "project-delete",
            "del-rec",
            KnowledgeLayer::ProjectKnowledge,
            "Delete me",
            "delete me content",
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    let deleted_opted = orch
        .delete_project_knowledge("project-delete", "owner", true, &clock, &redactor)
        .unwrap();
    assert_eq!(deleted_opted.deleted_records, 1);
    assert_eq!(deleted_opted.deleted_boundary_settings, 1);
    orch.index_project_snapshot(&beta_snapshot, &clock, &redactor)
        .unwrap();
    assert_eq!(orch.list_index_scopes(BETA).unwrap().len(), 1);

    clock.advance(1);
    let cleared = orch
        .configure_knowledge_boundary(
            &BoundarySettingsDraft {
                project_id: ALPHA,
                opted_out: false,
                analytics_consent: true,
                actor: "owner",
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(!cleared.opted_out);
    assert_eq!(cleared.updated_at, Some(NOW + 1));
    orch.index_project_snapshot(&alpha_snapshot, &clock, &redactor)
        .unwrap();
    assert_eq!(orch.list_index_scopes(ALPHA).unwrap().len(), 1);
    assert!(
        orch.search_project_knowledge(&request(ALPHA, "alpha"), &[])
            .is_ok()
    );
}

#[test]
fn aggregate_export_one_sided_consent_threshold_and_isolation() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).unwrap();
    let consent =
        |project: &'static str, opted_out: bool, analytics_consent: bool| BoundarySettingsDraft {
            project_id: project,
            opted_out,
            analytics_consent,
            actor: "owner",
        };
    orch.configure_knowledge_boundary(&consent(OWNER, false, true), &clock, &redactor)
        .unwrap();
    orch.configure_knowledge_boundary(&consent(ALPHA, false, true), &clock, &redactor)
        .unwrap();
    orch.configure_knowledge_boundary(&consent(DELTA, true, true), &clock, &redactor)
        .unwrap();

    orch.save_knowledge_record(
        &draft(
            ALPHA,
            "agg-alpha-1",
            KnowledgeLayer::ProjectKnowledge,
            "Agg alpha one",
            "alpha-only-agg-marker verified content",
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    let mut unverified = draft(
        ALPHA,
        "agg-alpha-2",
        KnowledgeLayer::ProjectKnowledge,
        "Agg alpha two",
        "alpha two content",
    );
    unverified.verification = VerificationStatus::Unverified;
    orch.save_knowledge_record(&unverified, &clock, &redactor)
        .unwrap();
    let mut sensitive = draft(
        ALPHA,
        "agg-alpha-3",
        KnowledgeLayer::ProjectKnowledge,
        "Agg alpha secret",
        "alpha secret content",
    );
    sensitive.sensitivity = Sensitivity::Sensitive;
    orch.save_knowledge_record(&sensitive, &clock, &redactor)
        .unwrap();
    let mut canary_record = draft(
        ALPHA,
        "agg-alpha-canary",
        KnowledgeLayer::RetainedArtifact,
        "Agg alpha canary",
        CANARY,
    );
    canary_record.retention = RetentionClass::Persistent;
    orch.save_knowledge_record(&canary_record, &clock, &redactor)
        .unwrap();
    let mut stale = draft(
        BETA,
        "agg-beta-1",
        KnowledgeLayer::ProjectKnowledge,
        "Agg beta one",
        "beta content",
    );
    stale.verification = VerificationStatus::Stale;
    orch.save_knowledge_record(&stale, &clock, &redactor)
        .unwrap();
    orch.save_knowledge_record(
        &draft(
            GAMMA,
            "agg-gamma-1",
            KnowledgeLayer::ProjectKnowledge,
            "Agg gamma one",
            "gamma content",
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    orch.save_knowledge_record(
        &draft(
            DELTA,
            "agg-delta-1",
            KnowledgeLayer::ProjectKnowledge,
            "Agg delta one",
            "delta content",
        ),
        &clock,
        &redactor,
    )
    .unwrap();

    // Requester consent is required; opt-out also refuses.
    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &AggregateExportRequest {
                requester_project: "project-none",
                export_id: "agg-none",
                contributing_projects: &[ALPHA],
                min_group_size: Some(1),
                actor: "owner",
            },
            &clock,
            &redactor,
        )),
        "knowledge_consent_missing"
    );
    orch.configure_knowledge_boundary(&consent(OWNER, true, true), &clock, &redactor)
        .unwrap();
    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &aggregate_request("agg-optout", &[ALPHA], Some(1)),
            &clock,
            &redactor,
        )),
        "knowledge_consent_missing"
    );
    clock.advance(1);
    orch.configure_knowledge_boundary(&consent(OWNER, false, true), &clock, &redactor)
        .unwrap();

    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &AggregateExportRequest {
                requester_project: "global",
                export_id: "agg-global-requester",
                contributing_projects: &[ALPHA],
                min_group_size: Some(1),
                actor: "owner",
            },
            &clock,
            &redactor,
        )),
        "knowledge_identity"
    );
    // Threshold and contributor validation.
    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &aggregate_request("agg-threshold-none", &[ALPHA], None),
            &clock,
            &redactor,
        )),
        "knowledge_threshold_required"
    );
    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &aggregate_request("agg-threshold-zero", &[ALPHA], Some(0)),
            &clock,
            &redactor,
        )),
        "knowledge_threshold_required"
    );
    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &aggregate_request("agg-threshold-high", &[ALPHA], Some(33)),
            &clock,
            &redactor,
        )),
        "knowledge_input"
    );
    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &aggregate_request("agg-empty", &[], Some(1)),
            &clock,
            &redactor,
        )),
        "knowledge_input"
    );
    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &aggregate_request("agg-dup", &[ALPHA, ALPHA], Some(1)),
            &clock,
            &redactor,
        )),
        "knowledge_input"
    );
    let many: Vec<String> = (0..33).map(|index| format!("project-{index:02}")).collect();
    let many_refs: Vec<&str> = many.iter().map(String::as_str).collect();
    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &aggregate_request("agg-many", &many_refs, Some(1)),
            &clock,
            &redactor,
        )),
        "knowledge_input"
    );
    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &aggregate_request("agg-global", &["global"], Some(1)),
            &clock,
            &redactor,
        )),
        "knowledge_input"
    );
    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &aggregate_request("agg-bad-token", &["bad id!"], Some(1)),
            &clock,
            &redactor,
        )),
        "knowledge_input"
    );
    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &aggregate_request("agg-redact", &[ALPHA], Some(1)),
            &clock,
            &ChangingRedactor,
        )),
        "knowledge_redaction"
    );
    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &aggregate_request("agg-payload-redact", &[ALPHA, BETA], Some(1)),
            &clock,
            &PayloadChangingRedactor,
        )),
        "knowledge_redaction"
    );
    assert_eq!(
        count_query(&db_path, "SELECT COUNT(*) FROM knowledge_export_audit"),
        0
    );

    // One-sided consent: only alpha consents, beta/gamma have no consent and
    // delta is opted out, so the group is below the threshold and nothing is
    // exported or audited.
    let suppressed = orch
        .export_knowledge_aggregate(
            &aggregate_request("agg-suppressed", &[ALPHA, GAMMA, BETA, DELTA], Some(2)),
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(suppressed.below_threshold);
    assert_eq!(suppressed.included_projects, vec![ALPHA.to_string()]);
    assert_eq!(
        suppressed.excluded_projects,
        vec![BETA.to_string(), DELTA.to_string(), GAMMA.to_string()]
    );
    assert_eq!(suppressed.total_records, 0);
    assert_eq!(suppressed.min_group_size, 2);
    assert!(suppressed.audit.is_none());
    assert!(suppressed.records_by_layer.iter().all(|row| row.count == 0));
    assert_eq!(
        count_query(&db_path, "SELECT COUNT(*) FROM knowledge_export_audit"),
        0
    );

    let aggregate_clock = clock.now_unix_seconds();
    let single = orch
        .export_knowledge_aggregate(
            &aggregate_request("agg-1", &[ALPHA, BETA, GAMMA, DELTA], Some(1)),
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(!single.below_threshold);
    assert_eq!(single.included_projects, vec![ALPHA.to_string()]);
    assert_eq!(single.excluded_projects.len(), 3);
    assert_eq!(single.total_records, 3);
    assert_eq!(
        single
            .records_by_layer
            .iter()
            .map(|row| (row.layer, row.count))
            .collect::<Vec<_>>(),
        vec![
            ("global_memory", 0),
            ("project_knowledge", 2),
            ("retained_task_state", 0),
            ("temporary_session_context", 0),
            ("agent_assignment_context", 0),
            ("retained_artifact", 1),
        ]
    );
    assert_eq!(single.verified_records, 2);
    assert_eq!(single.unverified_records, 1);
    assert_eq!(single.stale_records, 0);
    assert_eq!(single.contradicted_records, 0);
    let audit = single.audit.as_ref().expect("audit row");
    assert_eq!(audit.kind, "aggregate");
    assert_eq!(audit.project_id, OWNER);
    assert_eq!(audit.record_count, 3);
    assert_eq!(audit.excluded_count, 3);
    {
        let raw = Connection::open(&db_path).unwrap();
        let row: (String, String, i64, i64, i64) = raw
            .query_row(
                "SELECT kind, actor, record_count, excluded_count, exported_at
                 FROM knowledge_export_audit WHERE project_id = ?1 AND export_id = 'agg-1'",
                [OWNER],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            row,
            (
                "aggregate".to_string(),
                "owner".to_string(),
                3,
                3,
                aggregate_clock
            )
        );
    }
    // Export ids are unique per project across project and aggregate exports.
    assert_eq!(
        error_label(
            orch.export_project_knowledge(OWNER, "agg-1", "owner", false, &clock, &redactor)
        ),
        "knowledge_export_exists"
    );

    // With beta consenting, both consenting contributors aggregate without any
    // contributing project's records; excluded projects never change counts.
    orch.configure_knowledge_boundary(&consent(BETA, false, true), &clock, &redactor)
        .unwrap();
    let combined = orch
        .export_knowledge_aggregate(
            &aggregate_request("agg-2", &[ALPHA, BETA, GAMMA, DELTA], Some(2)),
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(!combined.below_threshold);
    assert_eq!(
        combined.included_projects,
        vec![ALPHA.to_string(), BETA.to_string()]
    );
    assert_eq!(
        combined.excluded_projects,
        vec![DELTA.to_string(), GAMMA.to_string()]
    );
    assert_eq!(combined.total_records, 4);
    assert_eq!(combined.records_by_layer[1].count, 3);
    assert_eq!(combined.records_by_layer[5].count, 1);
    assert_eq!(combined.verified_records, 2);
    assert_eq!(combined.unverified_records, 1);
    assert_eq!(combined.stale_records, 1);
    assert_eq!(combined.contradicted_records, 0);
    assert_eq!(combined.audit.as_ref().unwrap().record_count, 4);
    assert_eq!(combined.audit.as_ref().unwrap().excluded_count, 2);
    let recording = KeyRecordingRedactor::default();
    let keyed = orch
        .export_knowledge_aggregate(
            &aggregate_request("agg-keys", &[ALPHA, BETA], Some(2)),
            &clock,
            &recording,
        )
        .unwrap();
    assert_eq!(keyed.total_records, 4);
    assert_eq!(
        *recording.keys.borrow(),
        vec![
            "below_threshold",
            "contradicted_records",
            "excluded_project_count",
            "excluded_projects",
            "export_id",
            "exported_at",
            "included_project_count",
            "included_projects",
            "min_group_size",
            "records_by_layer",
            "requester_project",
            "stale_records",
            "total_records",
            "unverified_records",
            "verified_records",
        ]
    );
    let omitted = orch
        .export_knowledge_aggregate(
            &aggregate_request("agg-3", &[ALPHA, BETA], Some(2)),
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(omitted.excluded_projects.is_empty());
    assert_eq!(omitted.total_records, combined.total_records);
    assert_eq!(omitted.records_by_layer, combined.records_by_layer);
    assert_eq!(omitted.verified_records, combined.verified_records);
    assert_eq!(omitted.audit.as_ref().unwrap().excluded_count, 0);

    // Threshold suppression writes no audit row, so the export id stays free.
    let below = orch
        .export_knowledge_aggregate(
            &aggregate_request("agg-4", &[ALPHA, BETA], Some(3)),
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(below.below_threshold);
    assert_eq!(below.total_records, 0);
    assert!(below.audit.is_none());
    let reused = orch
        .export_knowledge_aggregate(
            &aggregate_request("agg-4", &[ALPHA, BETA], Some(2)),
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(!reused.below_threshold);
    assert_eq!(reused.total_records, 4);
    assert_eq!(
        error_label(orch.export_knowledge_aggregate(
            &aggregate_request("agg-2", &[ALPHA, BETA], Some(2)),
            &clock,
            &redactor,
        )),
        "knowledge_export_exists"
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_export_audit WHERE project_id = 'project-owner'"
        ),
        5
    );

    // The aggregate outcome carries no contributing record content, ids or
    // markers and the other project's search never returns alpha's record.
    let serialized = json!({
        "requester_project": combined.requester_project,
        "included_projects": combined.included_projects,
        "excluded_projects": combined.excluded_projects,
        "total_records": combined.total_records,
        "records_by_layer": combined.records_by_layer.iter().map(|row| json!({"layer": row.layer, "count": row.count})).collect::<Vec<_>>(),
    })
    .to_string();
    assert!(serialized.contains("project-alpha"));
    for forbidden in [
        "agg-alpha-1",
        "agg-alpha-2",
        "agg-alpha-3",
        "Agg alpha one",
        "alpha-only-agg-marker",
        "alpha secret content",
        CANARY,
        "src/lib.rs",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "aggregate leaked {forbidden}"
        );
    }
    let probe = orch
        .search_project_knowledge(
            &SearchRequest {
                include_global_memory: true,
                ..request(BETA, "alpha-only-agg-marker")
            },
            &[],
        )
        .unwrap();
    assert!(
        probe.hits.iter().all(|hit| hit.project_id == BETA
            && hit
                .knowledge_id
                .as_deref()
                .is_none_or(|id| !id.starts_with("agg-alpha-"))),
        "{:?}",
        probe.hits
    );
    let beta_export = orch
        .export_project_knowledge(BETA, "beta-check", "owner", false, &clock, &redactor)
        .unwrap();
    let beta_serialized = json!(beta_export.exported_records).to_string();
    assert!(!beta_serialized.contains("agg-alpha-1"));
    assert!(!beta_serialized.contains("alpha-only-agg-marker"));
    assert!(!serialized.contains(CANARY));
    assert!(!db_contains(&db_path, CANARY));
}

fn build_schema_23_db(path: &Path) {
    let raw = Connection::open(path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 23) {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    raw.execute_batch(
        "INSERT INTO knowledge_records
            (project_id, knowledge_id, layer, scope_id, origin, title, content,
             verification, confidence_percent, sensitivity, retention, revision,
             sources, user_authored, created_at, updated_at, expires_at)
         VALUES ('project-alpha', 'legacy-rule', 'project_knowledge', 'scope-1',
                 'explicit', 'Legacy rule', 'legacy rule content', 'verified', 90,
                 'internal', 'project', 1, '[]', 1, 100, 100, NULL);
         INSERT INTO project_index_state (project_id, branch, worktree, revision, updated_at)
         VALUES ('project-alpha', 'main', 'main', 'rev-legacy', 100);
         INSERT INTO project_index_entries
            (project_id, entry_id, path, language, kind, symbol_kind, symbol_name,
             signature, line, imports, content, content_sha256, revision, branch,
             worktree, pending_edit, is_test, citation, updated_at)
         VALUES ('project-alpha', 'file:src/lib.rs', 'src/lib.rs', 'rust', 'file', NULL,
                 NULL, NULL, NULL, '[]', 'legacy content',
                 '0000000000000000000000000000000000000000000000000000000000000000',
                 'a1', 'main', 'main', 0, 0, 'src/lib.rs:1', 100);
         INSERT INTO knowledge_exclusions (project_id, branch, worktree, path, reason, updated_at)
         VALUES ('project-alpha', 'main', 'main', '.env', 'sensitive', 100);
         INSERT INTO knowledge_deletion_log
            (project_id, knowledge_id, layer, actor, authorized, deleted_at)
         VALUES ('project-alpha', 'old-rule', 'project_knowledge', 'owner', 1, 90);
         INSERT INTO knowledge_preferences
            (project_id, preference_id, origin, explicit, text, repetitions, status,
             knowledge_id, promotion_request_id, created_at, updated_at)
         VALUES ('project-alpha', 'pref-legacy', 'explicit', 1, 'prefer legacy', 2,
                 'pending_global_promotion', 'legacy-rule', 'req-legacy', 100, 100);
         INSERT INTO knowledge_promotion_requests
            (project_id, request_id, knowledge_id, target_knowledge_id, preference_id,
             origin, status, approval_ref, created_at, decided_at)
         VALUES ('project-alpha', 'req-legacy', 'legacy-rule', 'global-legacy',
                 'pref-legacy', 'explicit', 'pending', NULL, 100, NULL);
         INSERT INTO knowledge_review_requests
            (project_id, review_id, target_kind, knowledge_id, reason, status,
             decision, actor, created_at, decided_at)
         VALUES ('project-alpha', 'legacy-rule', 'sensitive_entry', 'legacy-rule',
                 'sensitivity_sensitive', 'pending', NULL, NULL, 100, NULL);",
    )
    .unwrap();
}

fn build_full_db(path: &Path) {
    let raw = Connection::open(path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
}

#[test]
fn schema_23_gate_partial_drift_and_upgrade_preserves_all_rows() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("legacy23.sqlite");
    build_schema_23_db(&db_path);
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::new([CANARY]).unwrap();
    let mut orch =
        Orchestrator::from_database(impkeeper_storage::Database::open(&db_path).unwrap());
    let tables = [
        "knowledge_records",
        "project_index_entries",
        "project_index_state",
        "knowledge_exclusions",
        "knowledge_deletion_log",
        "knowledge_preferences",
        "knowledge_promotion_requests",
        "knowledge_review_requests",
    ];
    let before: Vec<Vec<String>> = {
        let raw = Connection::open(&db_path).unwrap();
        tables
            .iter()
            .map(|table| dump_rows(&raw, &format!("SELECT * FROM {table} ORDER BY rowid")))
            .collect()
    };
    assert_eq!(
        storage_label(orch.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
    let snapshot = parse_project_snapshot(ALPHA_SOURCE).unwrap();
    let schema_aggregate = AggregateExportRequest {
        requester_project: OWNER,
        export_id: "schema-agg",
        contributing_projects: &[ALPHA],
        min_group_size: Some(1),
        actor: "owner",
    };
    let policy = RetentionPolicy {
        session_ttl_seconds: 10,
        task_ttl_seconds: 10,
        project_ttl_seconds: 10,
    };
    let schema_calls: Vec<&'static str> = vec![
        error_label(orch.set_knowledge_retention_policy(
            &RetentionPolicyDraft {
                project_id: ALPHA,
                policy: policy.clone(),
                actor: "owner",
            },
            &clock,
            &redactor,
        )),
        error_label(orch.knowledge_retention_policy(ALPHA)),
        error_label(orch.apply_knowledge_retention(ALPHA, "owner", true, &clock, &redactor)),
        error_label(orch.delete_project_knowledge(ALPHA, "owner", true, &clock, &redactor)),
        error_label(orch.configure_knowledge_boundary(
            &BoundarySettingsDraft {
                project_id: ALPHA,
                opted_out: false,
                analytics_consent: true,
                actor: "owner",
            },
            &clock,
            &redactor,
        )),
        error_label(orch.knowledge_boundary_settings(ALPHA)),
        error_label(orch.export_project_knowledge(
            ALPHA,
            "export-schema",
            "owner",
            false,
            &clock,
            &redactor,
        )),
        error_label(orch.export_knowledge_aggregate(&schema_aggregate, &clock, &redactor)),
        error_label(orch.list_knowledge_records(ALPHA, 64)),
        error_label(orch.index_project_snapshot(&snapshot, &clock, &redactor)),
        error_label(orch.search_project_knowledge(&request(ALPHA, "legacy"), &[])),
    ];
    assert!(
        schema_calls
            .iter()
            .all(|label| *label == KNOWLEDGE_SCHEMA_REASON)
    );
    let applied = orch.database_mut().migrate(&clock).unwrap();
    assert_eq!(applied.len(), 28);
    assert_eq!(applied[0].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[1].name, "0025_knowledge_telemetry");
    assert_eq!(applied[2].name, "0026_extensions");
    assert_eq!(applied[4].name, "0028_extension_workers");
    assert_eq!(applied[5].version, 29);
    assert_eq!(applied[5].name, "0029_extension_hooks_workflows");
    assert_eq!(orch.database().schema_version().unwrap(), 51);
    let after: Vec<Vec<String>> = {
        let raw = Connection::open(&db_path).unwrap();
        tables
            .iter()
            .map(|table| dump_rows(&raw, &format!("SELECT * FROM {table} ORDER BY rowid")))
            .collect()
    };
    let expected: Vec<Vec<String>> = before
        .iter()
        .enumerate()
        .map(|(index, rows)| {
            if tables[index] == "knowledge_records" {
                rows.iter()
                    .map(|row| format!("{row}|Null|Null|Null"))
                    .collect()
            } else {
                rows.clone()
            }
        })
        .collect();
    assert_eq!(expected, after);
    {
        let raw = Connection::open(&db_path).unwrap();
        for table in [
            "knowledge_retention_policies",
            "knowledge_boundary_settings",
            "knowledge_export_audit",
        ] {
            let count: i64 = raw
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(count, 0, "{table} backfilled");
        }
    }
    assert!(orch.database().has_knowledge_schema().unwrap());
    orch.set_knowledge_retention_policy(
        &RetentionPolicyDraft {
            project_id: ALPHA,
            policy: policy.clone(),
            actor: "owner",
        },
        &clock,
        &redactor,
    )
    .unwrap();
    let export = orch
        .export_project_knowledge(ALPHA, "export-upgraded", "owner", false, &clock, &redactor)
        .unwrap();
    assert_eq!(export.exported_records.len(), 1);
    assert_eq!(export.exported_records[0].knowledge_id, "legacy-rule");
    assert_eq!(export.index_scopes.len(), 1);

    // Partial table set fails closed.
    let partial_path = dir.path().join("partial.sqlite");
    build_full_db(&partial_path);
    {
        let raw = Connection::open(&partial_path).unwrap();
        raw.execute_batch("DROP TABLE knowledge_export_audit;")
            .unwrap();
    }
    let mut partial =
        Orchestrator::from_database(impkeeper_storage::Database::open(&partial_path).unwrap());
    assert_eq!(
        storage_label(partial.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(partial.export_project_knowledge(
            ALPHA,
            "export-partial",
            "owner",
            false,
            &clock,
            &redactor,
        )),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(partial.export_knowledge_aggregate(&schema_aggregate, &clock, &redactor)),
        KNOWLEDGE_SCHEMA_REASON
    );
    let partial2_path = dir.path().join("partial2.sqlite");
    build_full_db(&partial2_path);
    {
        let raw = Connection::open(&partial2_path).unwrap();
        raw.execute_batch("DROP TABLE knowledge_boundary_settings;")
            .unwrap();
    }
    let mut partial2 =
        Orchestrator::from_database(impkeeper_storage::Database::open(&partial2_path).unwrap());
    assert_eq!(
        error_label(partial2.configure_knowledge_boundary(
            &BoundarySettingsDraft {
                project_id: ALPHA,
                opted_out: false,
                analytics_consent: true,
                actor: "owner",
            },
            &clock,
            &redactor,
        )),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(partial2.knowledge_boundary_settings(ALPHA)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(partial2.index_project_snapshot(&snapshot, &clock, &redactor)),
        KNOWLEDGE_SCHEMA_REASON
    );

    // Drifted columns fail closed.
    let drift_path = dir.path().join("drift.sqlite");
    build_full_db(&drift_path);
    {
        let raw = Connection::open(&drift_path).unwrap();
        raw.execute_batch("ALTER TABLE knowledge_retention_policies ADD COLUMN extra TEXT;")
            .unwrap();
    }
    let mut drift =
        Orchestrator::from_database(impkeeper_storage::Database::open(&drift_path).unwrap());
    assert_eq!(
        storage_label(drift.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drift.set_knowledge_retention_policy(
            &RetentionPolicyDraft {
                project_id: ALPHA,
                policy: policy.clone(),
                actor: "owner",
            },
            &clock,
            &redactor,
        )),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drift.apply_knowledge_retention(ALPHA, "owner", true, &clock, &redactor)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drift.knowledge_boundary_settings(ALPHA)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drift.delete_project_knowledge(ALPHA, "owner", true, &clock, &redactor)),
        KNOWLEDGE_SCHEMA_REASON
    );
}
