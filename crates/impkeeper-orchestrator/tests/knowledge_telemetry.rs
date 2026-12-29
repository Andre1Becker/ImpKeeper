use std::path::{Path, PathBuf};

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_knowledge::{
    IndexTelemetryAction, IndexTelemetryDraft, KnowledgeLayer, KnowledgeOrigin, KnowledgeSource,
    MAX_TELEMETRY_COUNT, MemoryKind, PreferenceAction, PreferenceSignal, RetentionClass,
    RetrievalKind, RetrievalSemanticState, RetrievalTelemetryDraft, Sensitivity,
    VerificationStatus, parse_project_snapshot,
};
use impkeeper_orchestrator::{
    BoundarySettingsDraft, KnowledgeRecordDraft, Orchestrator, OrchestratorError,
    PreferenceCapture, RetentionPolicyDraft, TelemetryPruneDraft,
};
use impkeeper_storage::{KNOWLEDGE_SCHEMA_REASON, StorageError};
use rusqlite::Connection;

const ALPHA: &str = "project-alpha";
const BETA: &str = "project-beta";
const NOW: i64 = 1_800_000_000;
const CANARY: &str = "fixture-knowledge-canary-wp08";
const SOURCE: &str = include_str!("../../../fixtures/knowledge/telemetry_boundary.json");

struct ChangingRedactor;

impl PayloadRedactor for ChangingRedactor {
    fn redact(&self, _value: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        Ok(serde_json::Value::String("changed".to_string()))
    }
}

struct FailingRedactor;

impl PayloadRedactor for FailingRedactor {
    fn redact(&self, _value: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        Err(RedactionError::Failed)
    }
}

fn open_fresh(dir: &Path, name: &str) -> (Orchestrator, FixedClock, PathBuf) {
    let db_path = dir.join(name);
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

fn count_query(path: &Path, sql: &str) -> i64 {
    let conn = Connection::open(path).unwrap();
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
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

fn index_draft(
    project: &str,
    action: IndexTelemetryAction,
    fresh: Option<bool>,
    entry_count: u32,
) -> IndexTelemetryDraft {
    IndexTelemetryDraft {
        project_id: project.to_string(),
        task_id: Some("task-1".to_string()),
        branch: "main".to_string(),
        worktree: "main".to_string(),
        action,
        entry_count,
        file_count: 1,
        symbol_count: 1,
        exclusion_count: 0,
        invalidation_count: 0,
        fresh,
    }
}

fn retrieval_draft(project: &str) -> RetrievalTelemetryDraft {
    RetrievalTelemetryDraft {
        project_id: project.to_string(),
        task_id: Some("task-1".to_string()),
        query_length: 11,
        kinds: vec![RetrievalKind::Semantic, RetrievalKind::FullText],
        returned_count: 1,
        estimated_tokens: 64,
        token_budget: 64,
        max_results: 4,
        skipped_quarantined_count: 0,
        skipped_global_count: 0,
        skipped_expired_count: 0,
        skipped_sensitive_count: 0,
        skipped_restricted_count: 0,
        deduplicated_count: 1,
        budget_exhausted: false,
        result_limit_reached: false,
        authorized_sensitive: false,
        semantic_state: RetrievalSemanticState::Disabled,
        external_requests_issued: 0,
    }
}

fn prune_draft<'a>(project: &'a str, before: i64) -> TelemetryPruneDraft<'a> {
    TelemetryPruneDraft {
        project_id: project,
        before_unix_seconds: before,
        actor: "owner",
    }
}

fn record_draft<'a>(
    project: &'a str,
    knowledge_id: &'a str,
    title: &'a str,
    content: &'a str,
    user_authored: bool,
) -> KnowledgeRecordDraft<'a> {
    KnowledgeRecordDraft {
        project_id: project,
        knowledge_id,
        layer: KnowledgeLayer::ProjectKnowledge,
        scope_id: "project:project-alpha",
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
        user_authored,
        expires_at: None,
        authorized_change: false,
    }
}

fn dump_rows(conn: &Connection, sql: &str) -> Vec<String> {
    let mut stmt = conn.prepare(sql).unwrap();
    let columns = stmt.column_count();
    let rows = stmt
        .query_map([], |row| {
            let mut parts = Vec::new();
            for index in 0..columns {
                let value = row.get_ref(index)?;
                parts.push(format!("{value:?}"));
            }
            Ok(parts.join("|"))
        })
        .unwrap();
    rows.collect::<Result<Vec<_>, _>>().unwrap()
}

const LEGACY_TABLES: [&str; 11] = [
    "knowledge_records",
    "project_index_entries",
    "project_index_state",
    "knowledge_exclusions",
    "knowledge_deletion_log",
    "knowledge_preferences",
    "knowledge_promotion_requests",
    "knowledge_review_requests",
    "knowledge_retention_policies",
    "knowledge_boundary_settings",
    "knowledge_export_audit",
];

#[test]
fn telemetry_records_validation_redaction_and_project_scope() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path(), "scope.sqlite");
    let empty = Redactor::empty();
    let redactor = Redactor::new([CANARY]).unwrap();
    orch.database_mut()
        .create_task(ALPHA, "task-1", &clock, &empty)
        .unwrap();
    orch.save_knowledge_record(
        &record_draft(
            ALPHA,
            "scope-rule",
            "Scope rule",
            "scope rule content",
            false,
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    let snapshot = parse_project_snapshot(SOURCE).unwrap();
    orch.index_project_snapshot(&snapshot, &clock, &redactor)
        .unwrap();
    let task_before = orch.database().get_task(ALPHA, "task-1").unwrap();
    let events_before = count_query(&db_path, "SELECT COUNT(*) FROM events");
    let records_before = count_query(&db_path, "SELECT COUNT(*) FROM knowledge_records");
    let index_before = count_query(&db_path, "SELECT COUNT(*) FROM project_index_entries");

    let index_record = orch
        .record_index_telemetry(
            &index_draft(ALPHA, IndexTelemetryAction::Index, None, 4),
            &clock,
            &redactor,
        )
        .unwrap();
    let freshness_record = orch
        .record_index_telemetry(
            &index_draft(ALPHA, IndexTelemetryAction::Freshness, Some(true), 0),
            &clock,
            &redactor,
        )
        .unwrap();
    let retrieval_record = orch
        .record_retrieval_telemetry(&retrieval_draft(ALPHA), &clock, &redactor)
        .unwrap();
    assert_eq!(index_record.seq, 1);
    assert_eq!(freshness_record.seq, 2);
    assert_eq!(index_record.recorded_at, NOW);
    assert_eq!(index_record.entry_count, 4);
    assert_eq!(freshness_record.fresh, Some(true));
    assert_eq!(retrieval_record.seq, 1);
    assert_eq!(
        retrieval_record.kinds,
        vec![RetrievalKind::FullText, RetrievalKind::Semantic]
    );
    assert_eq!(retrieval_record.external_requests_issued, 0);
    assert_eq!(
        orch.database().get_task(ALPHA, "task-1").unwrap(),
        task_before
    );
    assert_eq!(
        count_query(&db_path, "SELECT COUNT(*) FROM events"),
        events_before
    );
    assert_eq!(
        count_query(&db_path, "SELECT COUNT(*) FROM knowledge_records"),
        records_before
    );
    assert_eq!(
        count_query(&db_path, "SELECT COUNT(*) FROM project_index_entries"),
        index_before
    );

    // Fixed validation order and labels for index telemetry.
    let mut global = index_draft("global", IndexTelemetryAction::Index, None, 1);
    assert_eq!(
        error_label(orch.record_index_telemetry(&global, &clock, &redactor)),
        "knowledge_identity"
    );
    global.project_id = "bad project".to_string();
    assert_eq!(
        error_label(orch.record_index_telemetry(&global, &clock, &redactor)),
        "knowledge_identity"
    );
    let mut bad_task = index_draft(ALPHA, IndexTelemetryAction::Index, None, 1);
    bad_task.task_id = Some("bad task".to_string());
    assert_eq!(
        error_label(orch.record_index_telemetry(&bad_task, &clock, &redactor)),
        "knowledge_identity"
    );
    let mut bad_branch = index_draft(ALPHA, IndexTelemetryAction::Index, None, 1);
    bad_branch.branch = "bad branch".to_string();
    assert_eq!(
        error_label(orch.record_index_telemetry(&bad_branch, &clock, &redactor)),
        "knowledge_input"
    );
    let missing_fresh = index_draft(ALPHA, IndexTelemetryAction::Freshness, None, 0);
    assert_eq!(
        error_label(orch.record_index_telemetry(&missing_fresh, &clock, &redactor)),
        "knowledge_input"
    );
    let unexpected_fresh = index_draft(ALPHA, IndexTelemetryAction::Index, Some(false), 0);
    assert_eq!(
        error_label(orch.record_index_telemetry(&unexpected_fresh, &clock, &redactor)),
        "knowledge_input"
    );
    let too_large = index_draft(
        ALPHA,
        IndexTelemetryAction::Index,
        None,
        MAX_TELEMETRY_COUNT + 1,
    );
    assert_eq!(
        error_label(orch.record_index_telemetry(&too_large, &clock, &redactor)),
        "knowledge_input"
    );

    // Fixed validation labels for retrieval telemetry.
    let mut cases: Vec<(RetrievalTelemetryDraft, &'static str)> = Vec::new();
    let mut draft = retrieval_draft(ALPHA);
    draft.project_id = "global".to_string();
    cases.push((draft, "knowledge_identity"));
    let mut draft = retrieval_draft(ALPHA);
    draft.task_id = Some("bad task".to_string());
    cases.push((draft, "knowledge_identity"));
    let mut draft = retrieval_draft(ALPHA);
    draft.query_length = 0;
    cases.push((draft, "knowledge_input"));
    let mut draft = retrieval_draft(ALPHA);
    draft.query_length = 513;
    cases.push((draft, "knowledge_input"));
    let mut draft = retrieval_draft(ALPHA);
    draft.kinds = Vec::new();
    cases.push((draft, "knowledge_input"));
    let mut draft = retrieval_draft(ALPHA);
    draft.kinds = vec![RetrievalKind::Exact, RetrievalKind::Exact];
    cases.push((draft, "knowledge_input"));
    let mut draft = retrieval_draft(ALPHA);
    draft.token_budget = 63;
    cases.push((draft, "knowledge_input"));
    let mut draft = retrieval_draft(ALPHA);
    draft.token_budget = 100_001;
    cases.push((draft, "knowledge_input"));
    let mut draft = retrieval_draft(ALPHA);
    draft.max_results = 0;
    cases.push((draft, "knowledge_input"));
    let mut draft = retrieval_draft(ALPHA);
    draft.max_results = 33;
    cases.push((draft, "knowledge_input"));
    let mut draft = retrieval_draft(ALPHA);
    draft.returned_count = 5;
    cases.push((draft, "knowledge_input"));
    let mut draft = retrieval_draft(ALPHA);
    draft.estimated_tokens = 65;
    cases.push((draft, "knowledge_input"));
    let mut draft = retrieval_draft(ALPHA);
    draft.external_requests_issued = 1;
    cases.push((draft, "knowledge_input"));
    let mut draft = retrieval_draft(ALPHA);
    draft.skipped_restricted_count = MAX_TELEMETRY_COUNT + 1;
    cases.push((draft, "knowledge_input"));
    for (draft, expected) in cases {
        assert_eq!(
            error_label(orch.record_retrieval_telemetry(&draft, &clock, &redactor)),
            expected
        );
    }

    // Fail-closed redaction: canary-shaped identities, changing and failing
    // redactors leave no row behind.
    let mut canary_task = index_draft(ALPHA, IndexTelemetryAction::Index, None, 1);
    canary_task.task_id = Some(CANARY.to_string());
    assert_eq!(
        error_label(orch.record_index_telemetry(&canary_task, &clock, &redactor)),
        "knowledge_redaction"
    );
    assert_eq!(
        error_label(orch.record_index_telemetry(
            &index_draft(ALPHA, IndexTelemetryAction::Index, None, 1),
            &clock,
            &ChangingRedactor
        )),
        "knowledge_redaction"
    );
    assert_eq!(
        error_label(orch.record_index_telemetry(
            &index_draft(ALPHA, IndexTelemetryAction::Index, None, 1),
            &clock,
            &FailingRedactor
        )),
        "knowledge_redaction"
    );
    let mut canary_retrieval = retrieval_draft(ALPHA);
    canary_retrieval.task_id = Some(CANARY.to_string());
    assert_eq!(
        error_label(orch.record_retrieval_telemetry(&canary_retrieval, &clock, &redactor)),
        "knowledge_redaction"
    );
    for (field, draft) in [
        ("project", {
            let mut draft = index_draft(CANARY, IndexTelemetryAction::Index, None, 1);
            draft.task_id = None;
            draft
        }),
        ("branch", {
            let mut draft = index_draft(ALPHA, IndexTelemetryAction::Index, None, 1);
            draft.branch = CANARY.to_string();
            draft
        }),
        ("worktree", {
            let mut draft = index_draft(ALPHA, IndexTelemetryAction::Index, None, 1);
            draft.worktree = CANARY.to_string();
            draft
        }),
    ] {
        assert_eq!(
            error_label(orch.record_index_telemetry(&draft, &clock, &redactor)),
            "knowledge_redaction",
            "canary {field}"
        );
    }
    let canary_retrieval_project = retrieval_draft(CANARY);
    assert_eq!(
        error_label(orch.record_retrieval_telemetry(&canary_retrieval_project, &clock, &redactor)),
        "knowledge_redaction"
    );
    assert_eq!(
        error_label(orch.record_retrieval_telemetry(
            &retrieval_draft(ALPHA),
            &clock,
            &ChangingRedactor
        )),
        "knowledge_redaction"
    );
    assert_eq!(
        count_query(&db_path, "SELECT COUNT(*) FROM knowledge_index_telemetry"),
        2
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_retrieval_telemetry"
        ),
        1
    );

    // Project scope isolation for listing and summary.
    orch.record_index_telemetry(
        &index_draft(BETA, IndexTelemetryAction::Index, None, 9),
        &clock,
        &redactor,
    )
    .unwrap();
    orch.record_retrieval_telemetry(&retrieval_draft(BETA), &clock, &redactor)
        .unwrap();
    let alpha_index = orch.list_knowledge_index_telemetry(ALPHA, 0, 16).unwrap();
    let beta_index = orch.list_knowledge_index_telemetry(BETA, 0, 16).unwrap();
    assert_eq!(alpha_index.len(), 2);
    assert_eq!(beta_index.len(), 1);
    assert!(alpha_index.iter().all(|record| record.project_id == ALPHA));
    assert_eq!(beta_index[0].entry_count, 9);
    let alpha_summary = orch.knowledge_telemetry_summary(ALPHA).unwrap();
    let beta_summary = orch.knowledge_telemetry_summary(BETA).unwrap();
    assert_eq!(alpha_summary.index_observation_count, 2);
    assert_eq!(beta_summary.index_observation_count, 1);
    assert_eq!(beta_summary.retrieval_observation_count, 1);
    assert_eq!(beta_summary.index_entry_count_total, 9);

    // Immutability triggers reject UPDATE on both tables.
    let raw = Connection::open(&db_path).unwrap();
    let update_index = raw.execute(
        "UPDATE knowledge_index_telemetry SET entry_count = 99 WHERE project_id = ?1",
        [ALPHA],
    );
    assert!(update_index.is_err());
    assert!(
        update_index
            .unwrap_err()
            .to_string()
            .contains("knowledge_telemetry_append_only")
    );
    let update_retrieval = raw.execute(
        "UPDATE knowledge_retrieval_telemetry SET returned_count = 0 WHERE project_id = ?1",
        [ALPHA],
    );
    assert!(update_retrieval.is_err());
    assert!(
        update_retrieval
            .unwrap_err()
            .to_string()
            .contains("knowledge_telemetry_append_only")
    );
    assert!(!db_contains(&db_path, CANARY));
}

#[test]
fn telemetry_listing_summary_caps_paging_overflow_and_payload_errors() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path(), "caps.sqlite");
    let redactor = Redactor::empty();
    for index in 0..260u32 {
        let action = if index % 2 == 0 {
            IndexTelemetryAction::Index
        } else {
            IndexTelemetryAction::Rebuild
        };
        let mut draft = index_draft(ALPHA, action, None, index % 10);
        draft.file_count = 0;
        draft.symbol_count = 0;
        orch.record_index_telemetry(&draft, &clock, &redactor)
            .unwrap();
        let mut retrieval = retrieval_draft(ALPHA);
        retrieval.kinds = vec![RetrievalKind::FullText];
        retrieval.returned_count = 1;
        retrieval.estimated_tokens = 64;
        retrieval.token_budget = 64;
        retrieval.max_results = 1;
        retrieval.task_id = None;
        orch.record_retrieval_telemetry(&retrieval, &clock, &redactor)
            .unwrap();
    }
    let first_page = orch.list_knowledge_index_telemetry(ALPHA, 0, 256).unwrap();
    assert_eq!(first_page.len(), 256);
    assert!(first_page.windows(2).all(|pair| pair[0].seq < pair[1].seq));
    let last_seq = first_page.last().unwrap().seq;
    let second_page = orch
        .list_knowledge_index_telemetry(ALPHA, last_seq, 256)
        .unwrap();
    assert_eq!(second_page.len(), 4);
    assert!(second_page.iter().all(|record| record.seq > last_seq));
    let retrieval_first = orch
        .list_knowledge_retrieval_telemetry(ALPHA, 0, 256)
        .unwrap();
    let retrieval_second = orch
        .list_knowledge_retrieval_telemetry(ALPHA, retrieval_first.last().unwrap().seq, 256)
        .unwrap();
    assert_eq!(retrieval_first.len(), 256);
    assert_eq!(retrieval_second.len(), 4);
    assert_eq!(
        error_label(orch.list_knowledge_index_telemetry(ALPHA, 0, 0)),
        "knowledge_telemetry_limit"
    );
    assert_eq!(
        error_label(orch.list_knowledge_index_telemetry(ALPHA, 0, 257)),
        "knowledge_telemetry_limit"
    );
    assert_eq!(
        error_label(orch.list_knowledge_retrieval_telemetry(ALPHA, -1, 16)),
        "knowledge_telemetry_limit"
    );
    assert_eq!(
        error_label(orch.list_knowledge_index_telemetry("global", 0, 16)),
        "knowledge_identity"
    );

    let summary = orch.knowledge_telemetry_summary(ALPHA).unwrap();
    assert_eq!(summary.index_observation_count, 260);
    assert_eq!(summary.retrieval_observation_count, 260);
    assert_eq!(summary.index_entry_count_total, 1170);
    assert_eq!(summary.retrieval_returned_count_total, 260);
    assert_eq!(summary.retrieval_estimated_tokens_total, 260 * 64);
    assert_eq!(summary.external_requests_issued_total, 0);
    assert_eq!(summary.index_actions[0].count, 130);
    assert_eq!(summary.index_actions[1].count, 130);
    assert_eq!(summary.index_actions[2].count, 0);
    assert_eq!(summary.index_actions[3].count, 0);
    assert_eq!(summary.semantic_states[0].count, 260);

    // Malformed stored payloads fail closed with the fixed payload label.
    let raw = Connection::open(&db_path).unwrap();
    let insert_retrieval = |seq_kinds: &str, task: Option<&str>| {
        raw.execute(
            "INSERT INTO knowledge_retrieval_telemetry
                (project_id, task_id, query_length, kinds, returned_count, estimated_tokens,
                 token_budget, max_results, skipped_quarantined_count, skipped_global_count,
                 skipped_expired_count, skipped_sensitive_count, skipped_restricted_count,
                 deduplicated_count, budget_exhausted, result_limit_reached,
                 authorized_sensitive, semantic_state, external_requests_issued, created_at)
             VALUES (?1, ?2, 3, ?3, 1, 64, 64, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 'disabled', 0, ?4)",
            rusqlite::params![ALPHA, task, seq_kinds, NOW],
        )
        .unwrap()
    };
    let after = retrieval_first.last().unwrap().seq;
    insert_retrieval("[\"decision\",\"exact\"]", None);
    assert_eq!(
        error_label(orch.list_knowledge_retrieval_telemetry(ALPHA, after, 16)),
        "knowledge_telemetry_payload"
    );
    assert_eq!(
        error_label(orch.knowledge_telemetry_summary(ALPHA)),
        "knowledge_telemetry_payload"
    );
    raw.execute(
        "DELETE FROM knowledge_retrieval_telemetry WHERE kinds = ?1",
        ["[\"decision\",\"exact\"]"],
    )
    .unwrap();
    insert_retrieval("not-json", None);
    assert_eq!(
        error_label(orch.list_knowledge_retrieval_telemetry(ALPHA, after, 16)),
        "knowledge_telemetry_payload"
    );
    raw.execute(
        "DELETE FROM knowledge_retrieval_telemetry WHERE kinds = ?1",
        ["not-json"],
    )
    .unwrap();
    insert_retrieval("[\"exact\",\"exact\"]", None);
    assert_eq!(
        error_label(orch.list_knowledge_retrieval_telemetry(ALPHA, after, 16)),
        "knowledge_telemetry_payload"
    );
    raw.execute(
        "DELETE FROM knowledge_retrieval_telemetry WHERE kinds = ?1",
        ["[\"exact\",\"exact\"]"],
    )
    .unwrap();
    insert_retrieval("[\"exact\"]", Some("bad task"));
    assert_eq!(
        error_label(orch.list_knowledge_retrieval_telemetry(ALPHA, after, 16)),
        "knowledge_telemetry_payload"
    );
    raw.execute(
        "DELETE FROM knowledge_retrieval_telemetry WHERE task_id = ?1",
        ["bad task"],
    )
    .unwrap();
    raw.execute(
        "INSERT INTO knowledge_index_telemetry
            (project_id, task_id, branch, worktree, action, entry_count, file_count,
             symbol_count, exclusion_count, invalidation_count, fresh, created_at)
         VALUES (?1, NULL, 'bad branch', 'main', 'index', 1, 0, 0, 0, 0, NULL, ?2)",
        rusqlite::params![ALPHA, NOW],
    )
    .unwrap();
    let index_after = orch
        .list_knowledge_index_telemetry(ALPHA, second_page.last().unwrap().seq, 16)
        .unwrap_err();
    assert_eq!(index_after.label(), "knowledge_telemetry_payload");

    // Checked u32 summary overflow with five maximum observations.
    let (mut overflow_orch, overflow_clock, _) = open_fresh(dir.path(), "overflow.sqlite");
    for _ in 0..5 {
        overflow_orch
            .record_index_telemetry(
                &index_draft(
                    ALPHA,
                    IndexTelemetryAction::Index,
                    None,
                    MAX_TELEMETRY_COUNT,
                ),
                &overflow_clock,
                &redactor,
            )
            .unwrap();
    }
    assert_eq!(
        error_label(overflow_orch.knowledge_telemetry_summary(ALPHA)),
        "knowledge_telemetry_overflow"
    );
    let (mut retrieval_overflow, retrieval_clock, _) =
        open_fresh(dir.path(), "overflow-retrieval.sqlite");
    for _ in 0..5 {
        let mut draft = retrieval_draft(ALPHA);
        draft.skipped_sensitive_count = MAX_TELEMETRY_COUNT;
        retrieval_overflow
            .record_retrieval_telemetry(&draft, &retrieval_clock, &redactor)
            .unwrap();
    }
    assert_eq!(
        error_label(retrieval_overflow.knowledge_telemetry_summary(ALPHA)),
        "knowledge_telemetry_overflow"
    );

    // Seeded malformed stored payload decoding fuzz.
    let malformed_kinds = [
        "[]",
        "[\"full_text\",\"exact\"]",
        "not-json",
        "[1]",
        "[\"unknown\"]",
        "[\"exact\",\"exact\"]",
        "{}",
    ];
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    for iteration in 0..24 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let kinds = malformed_kinds[(state as usize) % malformed_kinds.len()];
        let task = if (state >> 8).is_multiple_of(2) {
            Some("bad task")
        } else {
            None
        };
        raw.execute(
            "INSERT INTO knowledge_retrieval_telemetry
                (project_id, task_id, query_length, kinds, returned_count, estimated_tokens,
                 token_budget, max_results, skipped_quarantined_count, skipped_global_count,
                 skipped_expired_count, skipped_sensitive_count, skipped_restricted_count,
                 deduplicated_count, budget_exhausted, result_limit_reached,
                 authorized_sensitive, semantic_state, external_requests_issued, created_at)
             VALUES ('project-alpha', ?1, 3, ?2, 1, 64, 64, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 'disabled', 0, ?3)",
            rusqlite::params![task, kinds, NOW],
        )
        .unwrap();
        assert_eq!(
            error_label(orch.list_knowledge_retrieval_telemetry(ALPHA, after, 16)),
            "knowledge_telemetry_payload",
            "malformed retrieval iteration {iteration}"
        );
        raw.execute(
            "DELETE FROM knowledge_retrieval_telemetry WHERE seq = (SELECT MAX(seq) FROM knowledge_retrieval_telemetry)",
            [],
        )
        .unwrap();
    }
    let malformed_branches = ["", "bad branch", "a\\b", ".\u{0}"];
    for iteration in 0..8usize {
        let branch = malformed_branches[iteration % malformed_branches.len()];
        raw.execute(
            "INSERT INTO knowledge_index_telemetry
                (project_id, task_id, branch, worktree, action, entry_count, file_count,
                 symbol_count, exclusion_count, invalidation_count, fresh, created_at)
             VALUES ('project-alpha', NULL, ?1, 'main', 'index', 1, 0, 0, 0, 0, NULL, ?2)",
            rusqlite::params![branch, NOW],
        )
        .unwrap();
        assert_eq!(
            error_label(orch.list_knowledge_index_telemetry(
                ALPHA,
                second_page.last().unwrap().seq,
                16
            )),
            "knowledge_telemetry_payload",
            "malformed index iteration {iteration}"
        );
        raw.execute(
            "DELETE FROM knowledge_index_telemetry WHERE seq = (SELECT MAX(seq) FROM knowledge_index_telemetry)",
            [],
        )
        .unwrap();
    }
}

#[test]
fn telemetry_prune_rollback_deletion_and_opt_out() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path(), "prune.sqlite");
    let redactor = Redactor::new([CANARY]).unwrap();
    orch.save_knowledge_record(
        &record_draft(
            ALPHA,
            "prune-rule",
            "Prune rule",
            "prune rule content",
            false,
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    orch.record_index_telemetry(
        &index_draft(ALPHA, IndexTelemetryAction::Index, None, 1),
        &clock,
        &redactor,
    )
    .unwrap();
    orch.record_retrieval_telemetry(&retrieval_draft(ALPHA), &clock, &redactor)
        .unwrap();
    clock.set(NOW + 10);
    orch.record_index_telemetry(
        &index_draft(ALPHA, IndexTelemetryAction::Rebuild, None, 2),
        &clock,
        &redactor,
    )
    .unwrap();
    orch.record_retrieval_telemetry(&retrieval_draft(ALPHA), &clock, &redactor)
        .unwrap();
    orch.record_index_telemetry(
        &index_draft(BETA, IndexTelemetryAction::Index, None, 3),
        &clock,
        &redactor,
    )
    .unwrap();

    assert_eq!(
        error_label(orch.prune_knowledge_telemetry(&prune_draft(ALPHA, 0), &clock, &redactor)),
        "knowledge_input"
    );
    assert_eq!(
        error_label(orch.prune_knowledge_telemetry(&prune_draft("global", NOW), &clock, &redactor)),
        "knowledge_identity"
    );
    let mut bad_actor = prune_draft(ALPHA, NOW + 5);
    bad_actor.actor = "bad actor";
    assert_eq!(
        error_label(orch.prune_knowledge_telemetry(&bad_actor, &clock, &redactor)),
        "knowledge_identity"
    );
    let mut canary_actor = prune_draft(ALPHA, NOW + 5);
    canary_actor.actor = CANARY;
    assert_eq!(
        error_label(orch.prune_knowledge_telemetry(&canary_actor, &clock, &redactor)),
        "knowledge_redaction"
    );
    assert_eq!(
        error_label(orch.prune_knowledge_telemetry(
            &prune_draft(ALPHA, NOW + 5),
            &clock,
            &ChangingRedactor
        )),
        "knowledge_redaction"
    );

    // A late-trigger failure proves the two-table prune rolls back.
    let cutoff = NOW + 5;
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute_batch(&format!(
            "CREATE TRIGGER telemetry_prune_rollback
             BEFORE DELETE ON knowledge_retrieval_telemetry
             WHEN (SELECT COUNT(*) FROM knowledge_index_telemetry
                   WHERE project_id = '{ALPHA}' AND created_at < {cutoff}) = 0
             BEGIN
                 SELECT RAISE(ABORT, 'telemetry_prune_rollback');
             END;"
        ))
        .unwrap();
    }
    assert!(
        orch.prune_knowledge_telemetry(&prune_draft(ALPHA, cutoff), &clock, &redactor)
            .is_err()
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_index_telemetry WHERE project_id = 'project-alpha'"
        ),
        2
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_retrieval_telemetry WHERE project_id = 'project-alpha'"
        ),
        2
    );
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute_batch("DROP TRIGGER telemetry_prune_rollback;")
            .unwrap();
    }
    let pruned = orch
        .prune_knowledge_telemetry(&prune_draft(ALPHA, cutoff), &clock, &redactor)
        .unwrap();
    assert_eq!(pruned.removed_index_telemetry, 1);
    assert_eq!(pruned.removed_retrieval_telemetry, 1);
    assert_eq!(pruned.pruned_at, NOW + 10);
    let remaining_index = orch.list_knowledge_index_telemetry(ALPHA, 0, 16).unwrap();
    let remaining_retrieval = orch
        .list_knowledge_retrieval_telemetry(ALPHA, 0, 16)
        .unwrap();
    assert_eq!(remaining_index.len(), 1);
    assert_eq!(remaining_index[0].action, IndexTelemetryAction::Rebuild);
    assert_eq!(remaining_retrieval.len(), 1);
    assert_eq!(
        orch.list_knowledge_index_telemetry(BETA, 0, 16)
            .unwrap()
            .len(),
        1
    );
    let empty = orch
        .prune_knowledge_telemetry(&prune_draft(ALPHA, cutoff), &clock, &redactor)
        .unwrap();
    assert_eq!(empty.removed_index_telemetry, 0);
    assert_eq!(empty.removed_retrieval_telemetry, 0);

    // Opt-out enforcement leaves telemetry recording, listing and pruning
    // available while index and search stay refused.
    orch.configure_knowledge_boundary(
        &BoundarySettingsDraft {
            project_id: ALPHA,
            opted_out: true,
            analytics_consent: false,
            actor: "owner",
        },
        &clock,
        &redactor,
    )
    .unwrap();
    let snapshot = parse_project_snapshot(SOURCE).unwrap();
    assert_eq!(
        error_label(orch.index_project_snapshot(&snapshot, &clock, &redactor)),
        "knowledge_project_opted_out"
    );
    orch.record_index_telemetry(
        &index_draft(ALPHA, IndexTelemetryAction::Prune, None, 0),
        &clock,
        &redactor,
    )
    .unwrap();
    assert_eq!(
        orch.list_knowledge_index_telemetry(ALPHA, 0, 16)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        orch.knowledge_telemetry_summary(ALPHA)
            .unwrap()
            .index_observation_count,
        2
    );
    let opted_prune = orch
        .prune_knowledge_telemetry(&prune_draft(ALPHA, NOW + 11), &clock, &redactor)
        .unwrap();
    assert_eq!(opted_prune.removed_index_telemetry, 2);
    assert_eq!(opted_prune.removed_retrieval_telemetry, 1);
    assert!(
        orch.list_knowledge_index_telemetry(ALPHA, 0, 16)
            .unwrap()
            .is_empty()
    );
    orch.record_index_telemetry(
        &index_draft(ALPHA, IndexTelemetryAction::Prune, None, 0),
        &clock,
        &redactor,
    )
    .unwrap();
    orch.record_retrieval_telemetry(&retrieval_draft(ALPHA), &clock, &redactor)
        .unwrap();
    let export_keep = orch
        .export_project_knowledge(ALPHA, "export-keep", "owner", false, &clock, &redactor)
        .unwrap();
    assert_eq!(export_keep.exported_records.len(), 1);
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_export_audit WHERE project_id = 'project-alpha'"
        ),
        1
    );

    // Project deletion includes telemetry, preserves the append-only log and
    // export audit, and rolls back completely on a late-trigger failure.
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute_batch(
            "CREATE TRIGGER telemetry_deletion_rollback
             BEFORE DELETE ON knowledge_retrieval_telemetry
             BEGIN
                 SELECT RAISE(ABORT, 'telemetry_deletion_rollback');
             END;",
        )
        .unwrap();
    }
    assert!(
        orch.delete_project_knowledge(ALPHA, "owner", true, &clock, &redactor)
            .is_err()
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_records WHERE project_id = 'project-alpha'"
        ),
        1
    );
    assert_eq!(
        count_query(&db_path, "SELECT COUNT(*) FROM knowledge_deletion_log"),
        0
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_index_telemetry WHERE project_id = 'project-alpha'"
        ),
        1
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_retrieval_telemetry WHERE project_id = 'project-alpha'"
        ),
        1
    );
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute_batch("DROP TRIGGER telemetry_deletion_rollback;")
            .unwrap();
    }
    let deleted = orch
        .delete_project_knowledge(ALPHA, "owner", true, &clock, &redactor)
        .unwrap();
    assert_eq!(deleted.deleted_records, 1);
    assert_eq!(deleted.deleted_index_telemetry, 1);
    assert_eq!(deleted.deleted_retrieval_telemetry, 1);
    assert_eq!(deleted.deletion_log_entries, 1);
    assert_eq!(deleted.deleted_index_entries, 0);
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_export_audit WHERE project_id = 'project-alpha'"
        ),
        1
    );
    let repeated = orch
        .delete_project_knowledge(ALPHA, "owner", true, &clock, &redactor)
        .unwrap();
    assert_eq!(repeated.deleted_records, 0);
    assert_eq!(repeated.deleted_index_telemetry, 0);
    assert_eq!(repeated.deleted_retrieval_telemetry, 0);
    assert_eq!(
        count_query(&db_path, "SELECT COUNT(*) FROM knowledge_deletion_log"),
        1
    );
    assert_eq!(
        orch.list_knowledge_index_telemetry(BETA, 0, 16)
            .unwrap()
            .len(),
        1
    );
    assert!(!db_contains(&db_path, CANARY));
}

fn seed_full_db(dir: &Path, name: &str) -> PathBuf {
    let (mut orch, clock, db_path) = open_fresh(dir, name);
    let redactor = Redactor::new([CANARY]).unwrap();
    orch.save_knowledge_record(
        &record_draft(
            ALPHA,
            "legacy-rule",
            "Legacy rule",
            "legacy rule content",
            false,
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    orch.save_knowledge_record(
        &record_draft(
            ALPHA,
            "legacy-delete",
            "Legacy delete",
            "legacy delete content",
            false,
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    orch.delete_knowledge_record(ALPHA, "legacy-delete", "owner", true, &clock, &redactor)
        .unwrap();
    let mut sensitive = record_draft(
        ALPHA,
        "legacy-sensitive",
        "Legacy sensitive",
        "legacy sensitive content",
        false,
    );
    sensitive.sensitivity = Sensitivity::Sensitive;
    orch.save_knowledge_record(&sensitive, &clock, &redactor)
        .unwrap();
    orch.capture_preference(
        &PreferenceCapture {
            project_id: ALPHA,
            preference_id: "pref-1",
            knowledge_id: "pref-record",
            title: "Tab style",
            signal: PreferenceSignal {
                text: "prefer tabs over spaces".to_string(),
                explicit: true,
                repetitions: 1,
            },
            action: PreferenceAction::SaveGlobally,
            promotion_request_id: Some("req-1"),
            target_knowledge_id: Some("global-pref"),
        },
        &clock,
        &redactor,
    )
    .unwrap();
    let snapshot = parse_project_snapshot(SOURCE).unwrap();
    orch.index_project_snapshot(&snapshot, &clock, &redactor)
        .unwrap();
    orch.set_knowledge_retention_policy(
        &RetentionPolicyDraft {
            project_id: ALPHA,
            policy: impkeeper_knowledge::RetentionPolicy {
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
    orch.export_project_knowledge(ALPHA, "export-1", "owner", false, &clock, &redactor)
        .unwrap();
    orch.record_index_telemetry(
        &index_draft(ALPHA, IndexTelemetryAction::Index, None, 2),
        &clock,
        &redactor,
    )
    .unwrap();
    orch.record_retrieval_telemetry(&retrieval_draft(ALPHA), &clock, &redactor)
        .unwrap();
    db_path
}

fn schema_calls(orch: &mut Orchestrator, clock: &FixedClock) -> Vec<&'static str> {
    let redactor = Redactor::empty();
    let snapshot = parse_project_snapshot(SOURCE).unwrap();
    vec![
        error_label(orch.record_index_telemetry(
            &index_draft(ALPHA, IndexTelemetryAction::Index, None, 1),
            clock,
            &redactor,
        )),
        error_label(orch.record_retrieval_telemetry(&retrieval_draft(ALPHA), clock, &redactor)),
        error_label(orch.list_knowledge_index_telemetry(ALPHA, 0, 16)),
        error_label(orch.list_knowledge_retrieval_telemetry(ALPHA, 0, 16)),
        error_label(orch.knowledge_telemetry_summary(ALPHA)),
        error_label(orch.prune_knowledge_telemetry(&prune_draft(ALPHA, NOW), clock, &redactor)),
        error_label(orch.semantic_backend_status()),
        error_label(orch.list_knowledge_records(ALPHA, 64)),
        error_label(orch.export_project_knowledge(
            ALPHA,
            "export-schema",
            "owner",
            false,
            clock,
            &redactor,
        )),
        error_label(orch.index_project_snapshot(&snapshot, clock, &redactor)),
        error_label(orch.delete_project_knowledge(ALPHA, "owner", true, clock, &redactor)),
    ]
}

#[test]
fn schema_24_gate_partial_drift_and_upgrade_preserves_all_rows() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = seed_full_db(dir.path(), "legacy24.sqlite");
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute_batch(
            "DROP TRIGGER extension_telemetry_events_no_update;
             DROP TABLE extension_telemetry_events;
             DROP TABLE extension_dev_validations;
             DROP TABLE extension_dev_sessions;
             DROP TABLE extension_sdk_descriptors;
             DROP TABLE extension_registry_entries;
             DROP TRIGGER extension_advisories_no_update;
             DROP TABLE extension_advisories;
             DROP TABLE extension_provenance;
             DROP TABLE extension_compatibility_assessments;
             DROP TABLE extension_workflow_node_attempts;
             DROP TABLE extension_workflow_nodes;
             DROP TABLE extension_workflow_runs;
             DROP TABLE extension_workflow_templates;
             DROP TABLE extension_agent_templates;
             DROP TABLE extension_hook_invocations;
             DROP TABLE extension_hooks;
             DROP TABLE knowledge_index_telemetry;
             DROP TABLE knowledge_retrieval_telemetry;
             DROP TABLE extension_mcp_calls;
             DROP TABLE extension_mcp_health_checks;
             DROP TABLE extension_mcp_servers;
             DROP TABLE extension_worker_runs;
             DROP TABLE extension_cache_files;
             DROP TABLE extension_cache_entries;
             DROP TABLE extension_update_notifications;
             DROP TABLE extension_version_blocks;
             DROP TRIGGER extension_lock_revisions_no_update;
             DROP TABLE extension_lock_revisions;
             DROP TABLE extension_files;
             DROP TABLE extension_reviews;
             DROP TABLE extension_activations;
             DROP TABLE extension_audit;
             DROP TABLE extension_installs;
             DROP TABLE achievement_notice_state;
             DROP TABLE achievement_unlocks;
             DROP TABLE app_events;
             DROP TABLE stagnation_stops;
             DROP TABLE drift_findings;
             DROP TABLE progress_reports;
             DROP TABLE checkpoint_attempts;
             DROP TABLE task_goal_contracts;
             DELETE FROM schema_migrations WHERE version IN (25, 26, 27, 28, 29, 30, 31, 32);",
        )
        .unwrap();
    }
    let clock = FixedClock::new(NOW);
    let mut orch =
        Orchestrator::from_database(impkeeper_storage::Database::open(&db_path).unwrap());
    assert_eq!(
        storage_label(orch.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert!(
        schema_calls(&mut orch, &clock)
            .iter()
            .all(|label| *label == KNOWLEDGE_SCHEMA_REASON)
    );
    let before: Vec<Vec<String>> = {
        let raw = Connection::open(&db_path).unwrap();
        LEGACY_TABLES
            .iter()
            .map(|table| dump_rows(&raw, &format!("SELECT * FROM {table} ORDER BY rowid")))
            .collect()
    };
    let applied = orch.database_mut().migrate(&clock).unwrap();
    assert_eq!(applied.len(), 8);
    assert_eq!(applied[0].name, "0025_knowledge_telemetry");
    assert_eq!(applied[1].name, "0026_extensions");
    assert_eq!(applied[2].name, "0027_extension_lockfile");
    assert_eq!(applied[3].name, "0028_extension_workers");
    assert_eq!(applied[4].version, 29);
    assert_eq!(applied[4].name, "0029_extension_hooks_workflows");
    assert_eq!(applied[5].version, 30);
    assert_eq!(applied[5].name, "0030_extension_provenance_telemetry");
    assert_eq!(applied[6].version, 31);
    assert_eq!(applied[6].name, "0031_activity_achievements");
    assert_eq!(applied[7].version, 32);
    assert_eq!(applied[7].name, "0032_drift_stagnation");
    assert_eq!(orch.database().schema_version().unwrap(), 50);
    assert!(orch.database().has_knowledge_schema().unwrap());
    let after: Vec<Vec<String>> = {
        let raw = Connection::open(&db_path).unwrap();
        LEGACY_TABLES
            .iter()
            .map(|table| dump_rows(&raw, &format!("SELECT * FROM {table} ORDER BY rowid")))
            .collect()
    };
    assert_eq!(before, after);
    {
        let raw = Connection::open(&db_path).unwrap();
        for table in ["knowledge_index_telemetry", "knowledge_retrieval_telemetry"] {
            let count: i64 = raw
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(count, 0, "{table} backfilled");
        }
    }
    let records = orch.list_knowledge_records(ALPHA, 64).unwrap();
    assert!(
        records
            .iter()
            .any(|record| record.knowledge_id == "legacy-rule")
    );
    let empty_summary = orch.knowledge_telemetry_summary(ALPHA).unwrap();
    assert_eq!(empty_summary.index_observation_count, 0);
    assert_eq!(empty_summary.retrieval_observation_count, 0);
    orch.record_index_telemetry(
        &index_draft(ALPHA, IndexTelemetryAction::Index, None, 1),
        &clock,
        &Redactor::empty(),
    )
    .unwrap();
    assert_eq!(
        orch.knowledge_telemetry_summary(ALPHA)
            .unwrap()
            .index_observation_count,
        1
    );

    // Partial table set fails closed.
    let partial_path = seed_full_db(dir.path(), "partial.sqlite");
    {
        let raw = Connection::open(&partial_path).unwrap();
        raw.execute_batch("DROP TABLE knowledge_index_telemetry;")
            .unwrap();
    }
    let mut partial =
        Orchestrator::from_database(impkeeper_storage::Database::open(&partial_path).unwrap());
    assert_eq!(
        storage_label(partial.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert!(
        schema_calls(&mut partial, &clock)
            .iter()
            .all(|label| *label == KNOWLEDGE_SCHEMA_REASON)
    );
    let partial_retrieval_path = seed_full_db(dir.path(), "partial-retrieval.sqlite");
    {
        let raw = Connection::open(&partial_retrieval_path).unwrap();
        raw.execute_batch("DROP TABLE knowledge_retrieval_telemetry;")
            .unwrap();
    }
    let mut partial_retrieval = Orchestrator::from_database(
        impkeeper_storage::Database::open(&partial_retrieval_path).unwrap(),
    );
    assert_eq!(
        storage_label(partial_retrieval.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert!(
        schema_calls(&mut partial_retrieval, &clock)
            .iter()
            .all(|label| *label == KNOWLEDGE_SCHEMA_REASON)
    );

    // Drifted columns fail closed for retrieval and index telemetry tables.
    let drift_path = seed_full_db(dir.path(), "drift.sqlite");
    {
        let raw = Connection::open(&drift_path).unwrap();
        raw.execute_batch("ALTER TABLE knowledge_retrieval_telemetry ADD COLUMN extra TEXT;")
            .unwrap();
    }
    let mut drift =
        Orchestrator::from_database(impkeeper_storage::Database::open(&drift_path).unwrap());
    assert_eq!(
        storage_label(drift.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert!(
        schema_calls(&mut drift, &clock)
            .iter()
            .all(|label| *label == KNOWLEDGE_SCHEMA_REASON)
    );
    let drift_index_path = seed_full_db(dir.path(), "drift-index.sqlite");
    {
        let raw = Connection::open(&drift_index_path).unwrap();
        raw.execute_batch("ALTER TABLE knowledge_index_telemetry ADD COLUMN extra TEXT;")
            .unwrap();
    }
    let mut drift_index =
        Orchestrator::from_database(impkeeper_storage::Database::open(&drift_index_path).unwrap());
    assert_eq!(
        storage_label(drift_index.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert!(
        schema_calls(&mut drift_index, &clock)
            .iter()
            .all(|label| *label == KNOWLEDGE_SCHEMA_REASON)
    );
}
