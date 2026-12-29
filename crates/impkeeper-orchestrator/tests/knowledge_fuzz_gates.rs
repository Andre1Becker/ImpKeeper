use std::path::{Path, PathBuf};

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_knowledge::{
    FixtureSemanticScorer, IndexTelemetryAction, IndexTelemetryDraft, KnowledgeLayer,
    KnowledgeOrigin, KnowledgeSource, MemoryKind, MetadataFilter, RetentionClass, RetrievalKind,
    RetrievalSemanticState, RetrievalTelemetryDraft, SearchRequest, SearchScope, Sensitivity,
    VerificationStatus, parse_project_snapshot,
};
use impkeeper_orchestrator::{
    AggregateExportRequest, BoundarySettingsDraft, KnowledgeRecordDraft, Orchestrator,
    OrchestratorError,
};
use rusqlite::Connection;
use serde_json::Value;

const ALPHA: &str = "project-alpha";
const BETA: &str = "project-beta";
const NOW: i64 = 1_800_000_000;
const CANARY: &str = "fixture-knowledge-canary-wp08";
const ALPHA_MARKER: &str = "alpha-only-marker";
const TELEMETRY_SOURCE: &str = include_str!("../../../fixtures/knowledge/telemetry_boundary.json");
const BETA_SOURCE: &str = include_str!("../../../fixtures/knowledge/project_beta.json");

struct StringRedactor;

impl PayloadRedactor for StringRedactor {
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Ok(Value::String("changed".to_string()))
    }
}

struct FailingRedactor;

impl PayloadRedactor for FailingRedactor {
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Err(RedactionError::Failed)
    }
}

struct ExpandingRedactor;

fn expand_value(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace("EXPAND", &"E".repeat(20_000))),
        Value::Array(items) => Value::Array(items.iter().map(expand_value).collect()),
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, item) in map {
                out.insert(key.clone(), expand_value(item));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

impl PayloadRedactor for ExpandingRedactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        Ok(expand_value(value))
    }
}

struct PayloadChangingRedactor;

impl PayloadRedactor for PayloadChangingRedactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        let mut out = value.clone();
        if let Some(map) = out.as_object_mut()
            && let Some(records) = map.get_mut("records").and_then(Value::as_array_mut)
            && let Some(first) = records.first_mut().and_then(Value::as_object_mut)
        {
            first.insert("content".to_string(), Value::String("changed".to_string()));
        }
        Ok(out)
    }
}

struct FreeTextChangingRedactor;

fn change_keys(value: &Value, keys: &[&str]) -> Value {
    match value {
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| change_keys(item, keys)).collect())
        }
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, item) in map {
                if keys.contains(&key.as_str()) {
                    out.insert(key.clone(), Value::String("changed".to_string()));
                } else {
                    out.insert(key.clone(), change_keys(item, keys));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

impl PayloadRedactor for FreeTextChangingRedactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        Ok(change_keys(value, &["title", "content", "layer"]))
    }
}

struct IdentityChangingRedactor;

impl PayloadRedactor for IdentityChangingRedactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        Ok(change_keys(value, &["branch", "task_id"]))
    }
}

fn open_fresh(dir: &Path) -> (Orchestrator, FixedClock, PathBuf) {
    let db_path = dir.join("fuzz-gates.sqlite");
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

fn record_draft<'a>(
    project: &'a str,
    knowledge_id: &'a str,
    title: &'a str,
    content: &'a str,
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
        user_authored: false,
        expires_at: None,
        authorized_change: false,
    }
}

fn index_draft(project: &str) -> IndexTelemetryDraft {
    IndexTelemetryDraft {
        project_id: project.to_string(),
        task_id: Some("task-1".to_string()),
        branch: "main".to_string(),
        worktree: "main".to_string(),
        action: IndexTelemetryAction::Index,
        entry_count: 1,
        file_count: 1,
        symbol_count: 0,
        exclusion_count: 0,
        invalidation_count: 0,
        fresh: None,
    }
}

fn retrieval_draft(project: &str) -> RetrievalTelemetryDraft {
    RetrievalTelemetryDraft {
        project_id: project.to_string(),
        task_id: Some("task-1".to_string()),
        query_length: 11,
        kinds: vec![RetrievalKind::FullText],
        returned_count: 1,
        estimated_tokens: 64,
        token_budget: 64,
        max_results: 4,
        skipped_quarantined_count: 0,
        skipped_global_count: 0,
        skipped_expired_count: 0,
        skipped_sensitive_count: 0,
        skipped_restricted_count: 0,
        deduplicated_count: 0,
        budget_exhausted: false,
        result_limit_reached: false,
        authorized_sensitive: false,
        semantic_state: RetrievalSemanticState::Disabled,
        external_requests_issued: 0,
    }
}

fn search_request(project: &str, query: &str, semantic: bool) -> SearchRequest {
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
            RetrievalKind::Semantic,
            RetrievalKind::Metadata,
            RetrievalKind::RecentChange,
            RetrievalKind::Artifact,
            RetrievalKind::Decision,
        ],
        max_results: 16,
        token_budget: 8_192,
        metadata: MetadataFilter::default(),
        recent_change_paths: Vec::new(),
        semantic_enabled: semantic,
        include_global_memory: false,
        authorized_sensitive: true,
        now_unix_seconds: NOW,
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn index(&mut self, len: usize) -> usize {
        (self.next() as usize) % len
    }
}

#[test]
fn redaction_fuzz_fails_closed_across_write_paths() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).unwrap();

    // Every write path refuses failing and string-returning redactors.
    for label in ["failing", "string"] {
        let redactor_ref: &dyn PayloadRedactor = match label {
            "failing" => &FailingRedactor,
            _ => &StringRedactor,
        };
        let draft = record_draft(ALPHA, "redactor-case", "Title", "plain content");
        assert_eq!(
            error_label(orch.save_knowledge_record(&draft, &clock, redactor_ref)),
            "knowledge_redaction",
            "save {label}"
        );
        let snapshot = parse_project_snapshot(TELEMETRY_SOURCE).unwrap();
        assert_eq!(
            error_label(orch.index_project_snapshot(&snapshot, &clock, redactor_ref)),
            "knowledge_redaction",
            "index {label}"
        );
        assert_eq!(
            error_label(orch.record_index_telemetry(&index_draft(ALPHA), &clock, redactor_ref)),
            "knowledge_redaction",
            "index telemetry {label}"
        );
        assert_eq!(
            error_label(orch.record_retrieval_telemetry(
                &retrieval_draft(ALPHA),
                &clock,
                redactor_ref
            )),
            "knowledge_redaction",
            "retrieval telemetry {label}"
        );
        assert_eq!(
            error_label(orch.export_project_knowledge(
                ALPHA,
                &format!("export-{label}"),
                "owner",
                false,
                &clock,
                redactor_ref
            )),
            "knowledge_redaction",
            "export {label}"
        );
    }
    assert!(orch.list_knowledge_records(ALPHA, 64).unwrap().is_empty());
    assert!(orch.list_index_scopes(ALPHA).unwrap().is_empty());
    assert!(
        orch.list_knowledge_index_telemetry(ALPHA, 0, 16)
            .unwrap()
            .is_empty()
    );
    assert!(
        orch.list_knowledge_retrieval_telemetry(ALPHA, 0, 16)
            .unwrap()
            .is_empty()
    );

    // Expanding post-redaction content and titles fail closed.
    assert_eq!(
        error_label(orch.save_knowledge_record(
            &record_draft(ALPHA, "expand-title", "EXPAND", "plain content"),
            &clock,
            &ExpandingRedactor
        )),
        "knowledge_redaction"
    );
    assert_eq!(
        error_label(orch.save_knowledge_record(
            &record_draft(ALPHA, "expand-content", "Title", "about EXPAND"),
            &clock,
            &ExpandingRedactor
        )),
        "knowledge_redaction"
    );
    assert!(orch.list_knowledge_records(ALPHA, 64).unwrap().is_empty());
    assert_eq!(
        error_label(orch.save_knowledge_record(
            &record_draft(ALPHA, "changing-save", "Title", "plain content"),
            &clock,
            &FreeTextChangingRedactor
        )),
        "knowledge_redaction"
    );
    let snapshot = parse_project_snapshot(TELEMETRY_SOURCE).unwrap();
    assert_eq!(
        error_label(orch.index_project_snapshot(&snapshot, &clock, &FreeTextChangingRedactor)),
        "knowledge_redaction"
    );
    assert_eq!(
        error_label(orch.record_index_telemetry(
            &index_draft(ALPHA),
            &clock,
            &IdentityChangingRedactor
        )),
        "knowledge_redaction"
    );
    assert_eq!(
        error_label(orch.record_retrieval_telemetry(
            &retrieval_draft(ALPHA),
            &clock,
            &IdentityChangingRedactor
        )),
        "knowledge_redaction"
    );

    // Canary-shaped identities fail closed; canary text in free text is stored
    // only redacted and never appears in database or WAL bytes.
    let mut canary_id = record_draft(ALPHA, CANARY, "Title", "plain content");
    canary_id.authorized_change = true;
    assert_eq!(
        error_label(orch.save_knowledge_record(&canary_id, &clock, &redactor)),
        "knowledge_redaction"
    );
    let saved = orch
        .save_knowledge_record(
            &record_draft(
                ALPHA,
                "canary-text",
                "Title",
                &format!("content with {CANARY} secret"),
            ),
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(saved.content, "content with [REDACTED] secret");
    assert!(!saved.content.contains(CANARY));
    let saved_title = orch
        .save_knowledge_record(
            &record_draft(
                ALPHA,
                "canary-title",
                &format!("Title {CANARY}"),
                "plain content",
            ),
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(!saved_title.title.contains(CANARY));

    // Snapshot metadata and content are redaction-checked before any write.
    let mut pending_canary = parse_project_snapshot(TELEMETRY_SOURCE).unwrap();
    pending_canary.pending_edits = vec![format!("docs/{CANARY}.md")];
    assert_eq!(
        error_label(orch.index_project_snapshot(&pending_canary, &clock, &redactor)),
        "knowledge_redaction"
    );
    let mut exclusion_canary = parse_project_snapshot(TELEMETRY_SOURCE).unwrap();
    exclusion_canary.explicit_exclusions = vec![format!("docs/{CANARY}/")];
    assert_eq!(
        error_label(orch.index_project_snapshot(&exclusion_canary, &clock, &redactor)),
        "knowledge_redaction"
    );
    let mut snapshot = parse_project_snapshot(TELEMETRY_SOURCE).unwrap();
    snapshot.files[0].content = "EXPAND".repeat(4);
    assert_eq!(
        error_label(orch.index_project_snapshot(&snapshot, &clock, &ExpandingRedactor)),
        "knowledge_redaction"
    );
    assert!(orch.list_index_scopes(ALPHA).unwrap().is_empty());

    // Telemetry identities and expandable tokens fail closed with no row.
    let mut canary_index = index_draft(ALPHA);
    canary_index.task_id = Some(CANARY.to_string());
    assert_eq!(
        error_label(orch.record_index_telemetry(&canary_index, &clock, &redactor)),
        "knowledge_redaction"
    );
    let mut canary_retrieval = retrieval_draft(ALPHA);
    canary_retrieval.task_id = Some(CANARY.to_string());
    assert_eq!(
        error_label(orch.record_retrieval_telemetry(&canary_retrieval, &clock, &redactor)),
        "knowledge_redaction"
    );
    let mut expand_project = index_draft("EXPAND");
    expand_project.project_id = "EXPAND".to_string();
    assert_eq!(
        error_label(orch.record_index_telemetry(&expand_project, &clock, &ExpandingRedactor)),
        "knowledge_redaction"
    );
    assert_eq!(
        error_label(orch.record_retrieval_telemetry(
            &retrieval_draft("EXPAND"),
            &clock,
            &ExpandingRedactor
        )),
        "knowledge_redaction"
    );
    assert!(
        orch.list_knowledge_index_telemetry(ALPHA, 0, 16)
            .unwrap()
            .is_empty()
    );
    assert!(
        orch.list_knowledge_retrieval_telemetry(ALPHA, 0, 16)
            .unwrap()
            .is_empty()
    );

    // Export payload redaction fails closed before the audit write.
    let export_error = error_label(orch.export_project_knowledge(
        ALPHA,
        "export-changing",
        "owner",
        false,
        &clock,
        &PayloadChangingRedactor,
    ));
    assert_eq!(export_error, "knowledge_redaction");
    assert_eq!(
        Connection::open(&db_path)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM knowledge_export_audit", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap(),
        0
    );
    orch.save_knowledge_record(
        &record_draft(ALPHA, "expand-export", "Title", "about EXPAND"),
        &clock,
        &Redactor::empty(),
    )
    .unwrap();
    assert_eq!(
        error_label(orch.export_project_knowledge(
            ALPHA,
            "export-expanding",
            "owner",
            false,
            &clock,
            &ExpandingRedactor
        )),
        "knowledge_redaction"
    );
    assert_eq!(
        Connection::open(&db_path)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM knowledge_export_audit", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap(),
        0
    );

    // Seeded redaction/validation fuzz: adversarial text never panics, labels
    // stay fixed and no persisted row ever carries the canary.
    let mut rng = Rng(0xA5A5_5A5A_C3C3_3C3C);
    let pieces = [
        "ok",
        CANARY,
        "\0",
        "\u{7f}",
        "é",
        "\n\t",
        "EXPAND",
        "with spaces",
        "",
    ];
    for iteration in 0..64 {
        let title = (0..rng.index(4) + 1)
            .map(|_| pieces[rng.index(pieces.len())])
            .collect::<String>();
        let content = (0..rng.index(6) + 1)
            .map(|_| pieces[rng.index(pieces.len())])
            .collect::<String>();
        let id = format!("fuzz-{iteration}");
        let first = orch.save_knowledge_record(
            &record_draft(ALPHA, &id, &title, &content),
            &clock,
            &redactor,
        );
        let second = orch.save_knowledge_record(
            &record_draft(ALPHA, &id, &title, &content),
            &clock,
            &redactor,
        );
        match (first, second) {
            (Ok(first), Ok(second)) => {
                assert_eq!(first.title, second.title);
                assert!(!first.title.contains(CANARY));
                assert!(!first.content.contains(CANARY));
            }
            (Err(first), Err(second)) => {
                assert_eq!(first.label(), second.label());
                assert!(
                    matches!(
                        first.label(),
                        "knowledge_input" | "knowledge_redaction" | "knowledge_expiry"
                    ),
                    "unexpected label {}",
                    first.label()
                );
            }
            _ => panic!("fuzz save outcome must be deterministic"),
        }
    }
    for record in orch.list_knowledge_records(ALPHA, 64).unwrap() {
        assert!(!record.title.contains(CANARY));
        assert!(!record.content.contains(CANARY));
    }
    assert!(!db_contains(&db_path, CANARY));

    // Unchanged redactors pass every write path without partial writes.
    let unchanged_dir = tempfile::tempdir().unwrap();
    let (mut unchanged_orch, unchanged_clock, _) = open_fresh(unchanged_dir.path());
    let empty = Redactor::empty();
    let saved = unchanged_orch
        .save_knowledge_record(
            &record_draft(ALPHA, "unchanged-ok", "Title", "plain content"),
            &unchanged_clock,
            &empty,
        )
        .unwrap();
    assert_eq!(saved.title, "Title");
    let snapshot = parse_project_snapshot(TELEMETRY_SOURCE).unwrap();
    assert!(
        unchanged_orch
            .index_project_snapshot(&snapshot, &unchanged_clock, &empty)
            .is_ok()
    );
    assert!(
        unchanged_orch
            .record_index_telemetry(&index_draft(ALPHA), &unchanged_clock, &empty)
            .is_ok()
    );
    assert!(
        unchanged_orch
            .record_retrieval_telemetry(&retrieval_draft(ALPHA), &unchanged_clock, &empty)
            .is_ok()
    );
    let unchanged_export = unchanged_orch
        .export_project_knowledge(ALPHA, "export-ok", "owner", false, &unchanged_clock, &empty)
        .unwrap();
    assert_eq!(unchanged_export.exported_records.len(), 1);
}

#[test]
fn cross_project_gate_probes_every_knowledge_api() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).unwrap();
    let alpha_content = format!("{ALPHA_MARKER} details for project alpha");
    orch.save_knowledge_record(
        &record_draft(ALPHA, "alpha-record", "Alpha record", &alpha_content),
        &clock,
        &redactor,
    )
    .unwrap();
    let alpha_snapshot = parse_project_snapshot(TELEMETRY_SOURCE).unwrap();
    orch.index_project_snapshot(&alpha_snapshot, &clock, &redactor)
        .unwrap();
    let mut alpha_index = index_draft(ALPHA);
    alpha_index.task_id = Some("alpha-task".to_string());
    alpha_index.entry_count = 5;
    orch.record_index_telemetry(&alpha_index, &clock, &redactor)
        .unwrap();
    let mut alpha_retrieval = retrieval_draft(ALPHA);
    alpha_retrieval.task_id = Some("alpha-task".to_string());
    alpha_retrieval.returned_count = 2;
    orch.record_retrieval_telemetry(&alpha_retrieval, &clock, &redactor)
        .unwrap();

    let mut beta_record = record_draft(BETA, "beta-record", "Beta record", "beta-only-content");
    beta_record.scope_id = "project:project-beta";
    orch.save_knowledge_record(&beta_record, &clock, &redactor)
        .unwrap();
    let beta_snapshot = parse_project_snapshot(BETA_SOURCE).unwrap();
    orch.index_project_snapshot(&beta_snapshot, &clock, &redactor)
        .unwrap();
    let mut beta_index = index_draft(BETA);
    beta_index.task_id = Some("beta-task".to_string());
    beta_index.entry_count = 7;
    orch.record_index_telemetry(&beta_index, &clock, &redactor)
        .unwrap();
    let mut beta_retrieval = retrieval_draft(BETA);
    beta_retrieval.task_id = Some("beta-task".to_string());
    beta_retrieval.returned_count = 1;
    orch.record_retrieval_telemetry(&beta_retrieval, &clock, &redactor)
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

    let disabled_response = orch
        .search_project_knowledge(
            &search_request(BETA, &format!("{ALPHA_MARKER} {CANARY}"), false),
            &[],
        )
        .unwrap();
    let scorer = FixtureSemanticScorer;
    let enabled_response = orch
        .search_project_knowledge_with_scorer(
            &search_request(BETA, &format!("{ALPHA_MARKER} {CANARY}"), true),
            &[],
            Some(&scorer),
        )
        .unwrap();
    let beta_term_response = orch
        .search_project_knowledge(&search_request(BETA, "beta_entry", false), &[])
        .unwrap();
    assert!(
        !beta_term_response.hits.is_empty(),
        "beta term search must return beta hits"
    );
    assert!(
        beta_term_response
            .hits
            .iter()
            .all(|hit| hit.project_id == BETA)
    );
    for response in [&disabled_response, &enabled_response] {
        assert_eq!(response.external_requests_issued, 0);
        assert!(
            response.hits.iter().all(|hit| hit.project_id == BETA),
            "project B search returned a foreign hit"
        );
        assert!(
            response
                .hits
                .iter()
                .all(|hit| !hit.citation.contains(ALPHA) && !hit.citation.contains("telemetry.md"))
        );
    }

    let export_outcome = orch
        .export_project_knowledge(BETA, "export-b", "owner", true, &clock, &redactor)
        .unwrap();
    let aggregate = orch
        .export_knowledge_aggregate(
            &AggregateExportRequest {
                requester_project: BETA,
                export_id: "aggregate-b",
                contributing_projects: &[ALPHA, BETA],
                min_group_size: Some(1),
                actor: "owner",
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(aggregate.included_projects, vec![BETA.to_string()]);
    assert_eq!(aggregate.excluded_projects, vec![ALPHA.to_string()]);
    let status = orch.semantic_backend_status().unwrap();
    assert_eq!(status.external_requests_issued, 0);

    let b_views: Vec<(&str, String)> = vec![
        (
            "records",
            format!("{:?}", orch.list_knowledge_records(BETA, 64).unwrap()),
        ),
        (
            "search-disabled",
            serde_json::to_string(&disabled_response).unwrap(),
        ),
        (
            "search-enabled",
            serde_json::to_string(&enabled_response).unwrap(),
        ),
        (
            "search-beta-term",
            serde_json::to_string(&beta_term_response).unwrap(),
        ),
        (
            "flags",
            format!("{:?}", orch.knowledge_flags(BETA).unwrap()),
        ),
        (
            "exclusions",
            format!(
                "{:?}",
                orch.database().list_knowledge_exclusions(BETA).unwrap()
            ),
        ),
        (
            "scopes",
            format!("{:?}", orch.list_index_scopes(BETA).unwrap()),
        ),
        (
            "freshness",
            format!("{:?}", orch.index_freshness(&beta_snapshot).unwrap()),
        ),
        (
            "preferences",
            format!("{:?}", orch.list_knowledge_preferences(BETA, 64).unwrap()),
        ),
        (
            "promotions",
            format!(
                "{:?}",
                orch.list_knowledge_promotion_requests(BETA, 64).unwrap()
            ),
        ),
        (
            "reviews",
            format!("{:?}", orch.list_knowledge_reviews(BETA, 64).unwrap()),
        ),
        (
            "quarantined",
            format!("{:?}", orch.list_quarantined_knowledge(BETA, 64).unwrap()),
        ),
        ("export", format!("{export_outcome:?}")),
        ("aggregate", format!("{aggregate:?}")),
        (
            "index-telemetry",
            format!(
                "{:?}",
                orch.list_knowledge_index_telemetry(BETA, 0, 16).unwrap()
            ),
        ),
        (
            "retrieval-telemetry",
            format!(
                "{:?}",
                orch.list_knowledge_retrieval_telemetry(BETA, 0, 16)
                    .unwrap()
            ),
        ),
        (
            "telemetry-summary",
            format!("{:?}", orch.knowledge_telemetry_summary(BETA).unwrap()),
        ),
        ("semantic-status", format!("{status:?}")),
    ];
    for (name, serialized) in &b_views {
        assert!(
            !serialized.contains(ALPHA_MARKER),
            "{name} leaked alpha marker"
        );
        assert!(!serialized.contains(CANARY), "{name} leaked canary");
        assert!(
            !serialized.contains("alpha-record"),
            "{name} leaked alpha record id"
        );
        assert!(
            !serialized.contains("alpha-task"),
            "{name} leaked alpha task id"
        );
        if *name != "aggregate" {
            assert!(
                !serialized.contains("project-alpha"),
                "{name} leaked alpha project id"
            );
        }
    }
    let beta_index_rows = orch.list_knowledge_index_telemetry(BETA, 0, 16).unwrap();
    assert_eq!(beta_index_rows.len(), 1);
    assert_eq!(beta_index_rows[0].project_id, BETA);
    assert_eq!(beta_index_rows[0].task_id.as_deref(), Some("beta-task"));
    assert_eq!(beta_index_rows[0].entry_count, 7);
    let beta_retrieval_rows = orch
        .list_knowledge_retrieval_telemetry(BETA, 0, 16)
        .unwrap();
    assert_eq!(beta_retrieval_rows.len(), 1);
    assert_eq!(beta_retrieval_rows[0].project_id, BETA);
    assert_eq!(beta_retrieval_rows[0].task_id.as_deref(), Some("beta-task"));
    assert_eq!(beta_retrieval_rows[0].returned_count, 1);
    let beta_summary = orch.knowledge_telemetry_summary(BETA).unwrap();
    assert_eq!(beta_summary.index_observation_count, 1);
    assert_eq!(beta_summary.retrieval_observation_count, 1);
    assert_eq!(beta_summary.index_entry_count_total, 7);
    assert_eq!(beta_summary.retrieval_returned_count_total, 1);
    let alpha_summary = orch.knowledge_telemetry_summary(ALPHA).unwrap();
    assert_eq!(alpha_summary.index_observation_count, 1);
    assert_eq!(alpha_summary.retrieval_observation_count, 1);
    assert_eq!(alpha_summary.index_entry_count_total, 5);
    assert_eq!(
        export_outcome
            .exported_records
            .iter()
            .map(|record| record.knowledge_id.as_str())
            .collect::<Vec<_>>(),
        vec!["beta-record"]
    );

    // Cross-project writes fail closed and deleting project B leaves A intact.
    assert_eq!(
        error_label(orch.get_knowledge_record(BETA, "alpha-record")),
        "knowledge_not_found"
    );
    assert_eq!(
        error_label(orch.delete_knowledge_record(
            BETA,
            "alpha-record",
            "owner",
            true,
            &clock,
            &redactor
        )),
        "knowledge_not_found"
    );
    assert_eq!(
        error_label(orch.request_knowledge_review(BETA, "alpha-record", &clock)),
        "knowledge_not_found"
    );
    let alpha_summary_before = orch.knowledge_telemetry_summary(ALPHA).unwrap();
    let deleted_b = orch
        .delete_project_knowledge(BETA, "owner", true, &clock, &redactor)
        .unwrap();
    assert_eq!(deleted_b.deleted_records, 1);
    assert!(orch.get_knowledge_record(ALPHA, "alpha-record").is_ok());
    assert_eq!(
        orch.knowledge_telemetry_summary(ALPHA).unwrap(),
        alpha_summary_before
    );
    assert_eq!(orch.list_index_scopes(ALPHA).unwrap().len(), 1);
    assert!(!db_contains(&db_path, CANARY));
}
