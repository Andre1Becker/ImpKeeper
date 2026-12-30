use std::path::{Path, PathBuf};

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_knowledge::{
    FixtureSemanticScorer, KnowledgeFlag, KnowledgeLayer, KnowledgeOrigin, KnowledgeSource,
    MemoryKind, PreferenceAction, PreferenceSignal, RetentionClass, RetrievalKind, SearchRequest,
    SearchScope, Sensitivity, VerificationStatus,
};
use impkeeper_orchestrator::{
    GlobalPromotionResolution, KnowledgeRecordDraft, KnowledgeReviewResolution, Orchestrator,
    OrchestratorError, PreferenceCapture, PreferenceRow,
};
use impkeeper_storage::{KNOWLEDGE_SCHEMA_REASON, MIGRATIONS, StorageError};
use rusqlite::Connection;
use serde_json::Value;

const PROJECT: &str = "project-alpha";
const BETA: &str = "project-beta";
const NOW: i64 = 1_800_000_000;
const CANARY: &str = "fixture-knowledge-canary-wp08";

struct ChangingRedactor;

impl PayloadRedactor for ChangingRedactor {
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Ok(Value::String("changed".to_string()))
    }
}

struct EmptyTextRedactor;

impl PayloadRedactor for EmptyTextRedactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        let mut out = value.clone();
        if let Some(map) = out.as_object_mut() {
            for key in ["title", "text"] {
                if map.get(key).and_then(Value::as_str).is_some() {
                    map.insert(key.to_string(), Value::String(String::new()));
                }
            }
        }
        Ok(out)
    }
}

fn open_fresh(dir: &Path) -> (Orchestrator, FixedClock, PathBuf) {
    let db_path = dir.join("lifecycle.sqlite");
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
    scope_id: &'a str,
    title: &'a str,
    content: &'a str,
) -> KnowledgeRecordDraft<'a> {
    KnowledgeRecordDraft {
        project_id,
        knowledge_id,
        layer,
        scope_id,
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
        user_authored: true,
        expires_at: None,
        authorized_change: false,
    }
}

fn signal(text: &str, explicit: bool) -> PreferenceSignal {
    PreferenceSignal {
        text: text.to_string(),
        explicit,
        repetitions: 1,
    }
}

#[test]
fn memory_kinds_default_temporary_instruction_and_flags() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).unwrap();

    // All five non-experience memory kinds round-trip through save, get, list and search.
    for (index, kind) in [
        MemoryKind::Preference,
        MemoryKind::TemporaryInstruction,
        MemoryKind::Convention,
        MemoryKind::Procedure,
        MemoryKind::Fact,
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("kind-{index}");
        let layer = if kind == MemoryKind::TemporaryInstruction {
            KnowledgeLayer::TemporarySessionContext
        } else {
            KnowledgeLayer::ProjectKnowledge
        };
        let retention = if kind == MemoryKind::TemporaryInstruction {
            RetentionClass::Session
        } else {
            RetentionClass::Project
        };
        let saved = orch
            .save_knowledge_record(
                &KnowledgeRecordDraft {
                    retention,
                    memory_kind: kind,
                    ..draft(
                        PROJECT,
                        &id,
                        layer,
                        "scope-1",
                        "Kind record",
                        "kind distinct content",
                    )
                },
                &clock,
                &redactor,
            )
            .unwrap();
        assert_eq!(saved.memory_kind, kind);
        assert_eq!(
            orch.get_knowledge_record(PROJECT, &id).unwrap().memory_kind,
            kind
        );
    }
    let listed = orch.list_knowledge_records(PROJECT, 64).unwrap();
    assert_eq!(listed.len(), 5);
    let kinds: Vec<MemoryKind> = listed.iter().map(|record| record.memory_kind).collect();
    assert!(kinds.contains(&MemoryKind::Preference));
    assert!(kinds.contains(&MemoryKind::TemporaryInstruction));
    assert!(kinds.contains(&MemoryKind::Convention));
    assert!(kinds.contains(&MemoryKind::Procedure));
    assert!(kinds.contains(&MemoryKind::Fact));
    let searched = orch
        .search_project_knowledge(&request(PROJECT, "kind distinct content"), &[])
        .unwrap();
    let searched_ids: std::collections::BTreeSet<String> = searched
        .hits
        .iter()
        .filter_map(|hit| hit.knowledge_id.clone())
        .collect();
    for index in [0usize, 2, 3, 4] {
        assert!(
            searched_ids.contains(&format!("kind-{index}")),
            "kind-{index} searchable"
        );
    }
    assert!(!searched_ids.contains("kind-1"));

    // temporary_instruction is accepted only in temporary_session_context with
    // session retention; other layer or retention combinations fail closed.
    assert_eq!(
        error_label(orch.save_knowledge_record(
            &KnowledgeRecordDraft {
                memory_kind: MemoryKind::TemporaryInstruction,
                ..draft(
                    PROJECT,
                    "temp-bad-layer",
                    KnowledgeLayer::ProjectKnowledge,
                    "scope-1",
                    "Temp",
                    "temp instruction content"
                )
            },
            &clock,
            &redactor
        )),
        "knowledge_input"
    );
    assert_eq!(
        error_label(orch.save_knowledge_record(
            &KnowledgeRecordDraft {
                memory_kind: MemoryKind::TemporaryInstruction,
                ..draft(
                    PROJECT,
                    "temp-bad-retention",
                    KnowledgeLayer::TemporarySessionContext,
                    "scope-1",
                    "Temp",
                    "temp instruction content"
                )
            },
            &clock,
            &redactor
        )),
        "knowledge_input"
    );
    assert!(
        orch.get_knowledge_record(PROJECT, "temp-bad-layer")
            .is_err()
    );
    assert!(
        orch.get_knowledge_record(PROJECT, "temp-bad-retention")
            .is_err()
    );

    // Lifecycle records still produce deterministic duplicate, conflict, stale,
    // weak-provenance and contradiction flags.
    let flag_drafts: Vec<(&str, MemoryKind, VerificationStatus, &str, &str)> = vec![
        (
            "flag-same-a",
            MemoryKind::Convention,
            VerificationStatus::Verified,
            "Same title",
            "same body",
        ),
        (
            "flag-same-b",
            MemoryKind::Convention,
            VerificationStatus::Verified,
            "Same title",
            "same body",
        ),
        (
            "flag-same-c",
            MemoryKind::Convention,
            VerificationStatus::Verified,
            "Same title",
            "different body",
        ),
        (
            "flag-stale",
            MemoryKind::Fact,
            VerificationStatus::Stale,
            "Stale title",
            "stale body",
        ),
        (
            "flag-weak",
            MemoryKind::Procedure,
            VerificationStatus::Unverified,
            "Weak title",
            "weak body",
        ),
        (
            "flag-contradicted",
            MemoryKind::Fact,
            VerificationStatus::Contradicted,
            "Contra title",
            "contra body",
        ),
    ];
    for (id, kind, verification, title, content) in flag_drafts {
        orch.save_knowledge_record(
            &KnowledgeRecordDraft {
                memory_kind: kind,
                verification,
                origin: if id == "flag-weak" {
                    KnowledgeOrigin::Inferred
                } else {
                    KnowledgeOrigin::Explicit
                },
                sources: if id == "flag-weak" {
                    vec![]
                } else {
                    vec![KnowledgeSource {
                        path: "missing/path.rs".to_string(),
                        revision: "rev-1".to_string(),
                    }]
                },
                ..draft(
                    PROJECT,
                    id,
                    KnowledgeLayer::ProjectKnowledge,
                    "scope-1",
                    title,
                    content,
                )
            },
            &clock,
            &redactor,
        )
        .unwrap();
    }
    let flags = orch.knowledge_flags(PROJECT).unwrap();
    let kinds: std::collections::BTreeSet<KnowledgeFlag> =
        flags.iter().map(|flag| flag.flag).collect();
    for expected in [
        KnowledgeFlag::Duplicate,
        KnowledgeFlag::Conflict,
        KnowledgeFlag::StaleFact,
        KnowledgeFlag::WeakProvenance,
        KnowledgeFlag::BrokenReference,
        KnowledgeFlag::UnresolvedContradiction,
    ] {
        assert!(kinds.contains(&expected), "missing flag {expected:?}");
    }
    let flag_keys: Vec<(String, String, KnowledgeFlag)> = flags
        .iter()
        .map(|flag| {
            (
                flag.knowledge_id.clone(),
                flag.detail.to_string(),
                flag.flag,
            )
        })
        .collect();
    let mut sorted = flag_keys.clone();
    sorted
        .sort_by(|a, b| (a.0.as_str(), a.2, a.1.as_str()).cmp(&(b.0.as_str(), b.2, b.1.as_str())));
    // Duplicate and conflict flags attach to the later sorted record.
    assert!(flags.iter().any(|flag| {
        flag.knowledge_id == "flag-same-c" && flag.flag == KnowledgeFlag::Conflict
    }));
    assert!(flags.iter().any(|flag| {
        flag.knowledge_id == "flag-same-b" && flag.flag == KnowledgeFlag::Duplicate
    }));
    assert!(flags.iter().any(|flag| {
        flag.knowledge_id == "flag-stale" && flag.flag == KnowledgeFlag::StaleFact
    }));
    assert!(flags.iter().any(|flag| {
        flag.knowledge_id == "flag-contradicted"
            && flag.flag == KnowledgeFlag::UnresolvedContradiction
            && flag.detail == "verification_contradicted"
    }));
}

#[test]
fn preference_capture_flow_repetition_and_opt_in() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).unwrap();

    // Ignore stores only the preference row and writes no knowledge record.
    let ignore = orch
        .capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-ignore",
                knowledge_id: "pref-ignore-record",
                title: "Ignore me",
                signal: signal("prefer quiet output please", false),
                action: PreferenceAction::Ignore,
                promotion_request_id: None,
                target_knowledge_id: None,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(ignore.status, "ignored");
    assert_eq!(ignore.label, "preference_ignored");
    assert!(!ignore.wrote_knowledge_record);
    assert!(ignore.knowledge_id.is_none());
    assert!(
        orch.get_knowledge_record(PROJECT, "pref-ignore-record")
            .is_err()
    );

    // Save for this project writes a project-scoped preference record.
    let project = orch
        .capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-project",
                knowledge_id: "pref-project-record",
                title: "Tab style",
                signal: signal("prefer tabs over spaces", true),
                action: PreferenceAction::SaveForProject,
                promotion_request_id: None,
                target_knowledge_id: None,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(project.status, "saved_for_project");
    assert_eq!(project.label, "preference_saved_for_project");
    assert!(project.wrote_knowledge_record);
    assert_eq!(project.repetitions, 1);
    let record = orch
        .get_knowledge_record(PROJECT, "pref-project-record")
        .unwrap();
    assert_eq!(record.layer, KnowledgeLayer::ProjectKnowledge);
    assert_eq!(record.scope_id, format!("project:{PROJECT}"));
    assert_eq!(record.memory_kind, MemoryKind::Preference);
    assert_eq!(record.origin, KnowledgeOrigin::Explicit);
    assert_eq!(record.content, "prefer tabs over spaces");
    assert!(
        orch.list_knowledge_promotion_requests(PROJECT, 64)
            .unwrap()
            .is_empty()
    );

    // Repetition increments the counter and never changes scope or promotes.
    let repeat = orch
        .capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-project",
                knowledge_id: "pref-project-record",
                title: "Tab style",
                signal: signal("prefer tabs over spaces", true),
                action: PreferenceAction::SaveForProject,
                promotion_request_id: None,
                target_knowledge_id: None,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(repeat.repetitions, 2);
    assert_eq!(repeat.status, "saved_for_project");
    assert_eq!(
        orch.get_knowledge_record(PROJECT, "pref-project-record")
            .unwrap()
            .layer,
        KnowledgeLayer::ProjectKnowledge
    );
    assert!(
        orch.list_knowledge_promotion_requests(PROJECT, 64)
            .unwrap()
            .is_empty()
    );
    // A later inferred repetition never downgrades an explicit origin.
    let inferred_repeat = orch
        .capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-project",
                knowledge_id: "pref-project-record",
                title: "Tab style",
                signal: signal("prefer tabs over spaces", false),
                action: PreferenceAction::SaveForProject,
                promotion_request_id: None,
                target_knowledge_id: None,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(inferred_repeat.repetitions, 3);
    assert_eq!(inferred_repeat.status, "saved_for_project");
    let explicit_record = orch
        .get_knowledge_record(PROJECT, "pref-project-record")
        .unwrap();
    assert_eq!(explicit_record.origin, KnowledgeOrigin::Explicit);
    assert!(explicit_record.user_authored);
    let explicit_pref = orch
        .list_knowledge_preferences(PROJECT, 64)
        .unwrap()
        .into_iter()
        .find(|row| row.preference_id == "pref-project")
        .unwrap();
    assert_eq!(explicit_pref.origin, KnowledgeOrigin::Explicit);
    assert!(explicit_pref.explicit);
    assert_eq!(explicit_pref.repetitions, 3);

    // A later opt-in after Ignore creates the project record.
    let opt_in = orch
        .capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-ignore",
                knowledge_id: "pref-ignore-record",
                title: "Quiet output",
                signal: signal("prefer quiet output please", true),
                action: PreferenceAction::SaveForProject,
                promotion_request_id: None,
                target_knowledge_id: None,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(opt_in.repetitions, 2);
    assert!(opt_in.wrote_knowledge_record);
    assert_eq!(opt_in.status, "saved_for_project");
    assert!(
        orch.get_knowledge_record(PROJECT, "pref-ignore-record")
            .is_ok()
    );

    // Ignore after a saved record leaves the record and status untouched.
    let ignore_later = orch
        .capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-project",
                knowledge_id: "pref-project-record",
                title: "Tab style",
                signal: signal("prefer tabs over spaces", true),
                action: PreferenceAction::Ignore,
                promotion_request_id: None,
                target_knowledge_id: None,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(ignore_later.status, "saved_for_project");
    assert_eq!(ignore_later.repetitions, 4);
    assert!(!ignore_later.wrote_knowledge_record);
    assert!(
        orch.get_knowledge_record(PROJECT, "pref-project-record")
            .is_ok()
    );

    // Save globally writes the project record plus a pending promotion request
    // and leaves global memory unchanged.
    let global = orch
        .capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-global",
                knowledge_id: "pref-global-record",
                title: "Always explain",
                signal: signal("always explain risky steps", false),
                action: PreferenceAction::SaveGlobally,
                promotion_request_id: Some("req-global"),
                target_knowledge_id: Some("global-pref"),
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(global.status, "pending_global_promotion");
    assert_eq!(global.label, "preference_global_requested");
    assert!(global.wrote_knowledge_record);
    let source = orch
        .get_knowledge_record(PROJECT, "pref-global-record")
        .unwrap();
    assert_eq!(source.origin, KnowledgeOrigin::Inferred);
    assert!(!source.user_authored);
    assert!(orch.get_knowledge_record("global", "global-pref").is_err());
    let requests = orch.list_knowledge_promotion_requests(PROJECT, 64).unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].request_id, "req-global");
    assert_eq!(requests[0].status, "pending");
    assert_eq!(requests[0].origin, KnowledgeOrigin::Inferred);
    assert_eq!(requests[0].preference_id.as_deref(), Some("pref-global"));

    // Repetition of the global capture keeps the single pending request.
    let global_repeat = orch
        .capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-global",
                knowledge_id: "pref-global-record",
                title: "Always explain",
                signal: signal("always explain risky steps", false),
                action: PreferenceAction::SaveGlobally,
                promotion_request_id: Some("req-global"),
                target_knowledge_id: Some("global-pref"),
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(global_repeat.repetitions, 2);
    assert_eq!(global_repeat.status, "pending_global_promotion");
    assert_eq!(
        orch.list_knowledge_promotion_requests(PROJECT, 64)
            .unwrap()
            .len(),
        1
    );
    assert!(orch.get_knowledge_record("global", "global-pref").is_err());

    // Undetected signals, missing promotion ids and invalid limits fail closed.
    assert_eq!(
        error_label(orch.capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-bad",
                knowledge_id: "pref-bad-record",
                title: "Nope",
                signal: signal("hello world notes", true),
                action: PreferenceAction::SaveForProject,
                promotion_request_id: None,
                target_knowledge_id: None,
            },
            &clock,
            &redactor
        )),
        "knowledge_input"
    );
    assert_eq!(
        error_label(orch.capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-missing",
                knowledge_id: "pref-missing-record",
                title: "Missing ids",
                signal: signal("prefer missing ids", true),
                action: PreferenceAction::SaveGlobally,
                promotion_request_id: None,
                target_knowledge_id: None,
            },
            &clock,
            &redactor
        )),
        "knowledge_input"
    );
    assert_eq!(
        storage_label(orch.database().list_knowledge_preferences(PROJECT, 0)),
        "knowledge_input"
    );
    assert_eq!(
        storage_label(
            orch.database()
                .list_knowledge_promotion_requests(PROJECT, 65)
        ),
        "knowledge_input"
    );
    // Ignore still validates its title and text shape.
    assert_eq!(
        error_label(orch.capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-bad-title",
                knowledge_id: "pref-bad-title-record",
                title: "",
                signal: signal("prefer valid signal text", true),
                action: PreferenceAction::Ignore,
                promotion_request_id: None,
                target_knowledge_id: None,
            },
            &clock,
            &redactor
        )),
        "knowledge_input"
    );
    // Redaction that empties title/text fails closed for every action.
    assert_eq!(
        error_label(orch.capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-empty-redact",
                knowledge_id: "pref-empty-record",
                title: "Empty redact",
                signal: signal("prefer non-empty text", true),
                action: PreferenceAction::SaveForProject,
                promotion_request_id: None,
                target_knowledge_id: None,
            },
            &clock,
            &EmptyTextRedactor
        )),
        "knowledge_redaction"
    );
    assert!(
        orch.get_knowledge_record(PROJECT, "pref-empty-record")
            .is_err()
    );
    assert_eq!(
        error_label(orch.capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-bad-redact",
                knowledge_id: "pref-bad-record",
                title: "Bad redact",
                signal: signal("prefer redacted shape", true),
                action: PreferenceAction::SaveForProject,
                promotion_request_id: None,
                target_knowledge_id: None,
            },
            &clock,
            &ChangingRedactor
        )),
        "knowledge_redaction"
    );
    // A capture cannot overwrite an unrelated user-authored record.
    orch.save_knowledge_record(
        &draft(
            PROJECT,
            "taken-record",
            KnowledgeLayer::ProjectKnowledge,
            "scope-1",
            "Taken",
            "user authored taken content",
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    assert_eq!(
        error_label(orch.capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-taken",
                knowledge_id: "taken-record",
                title: "Taken preference",
                signal: signal("prefer taking records", true),
                action: PreferenceAction::SaveForProject,
                promotion_request_id: None,
                target_knowledge_id: None,
            },
            &clock,
            &redactor
        )),
        "knowledge_change_authorization_required"
    );
    assert_eq!(
        orch.get_knowledge_record(PROJECT, "taken-record")
            .unwrap()
            .content,
        "user authored taken content"
    );
    assert!(
        orch.list_knowledge_preferences(PROJECT, 64)
            .unwrap()
            .iter()
            .all(|row| row.preference_id != "pref-taken")
    );
    // A late preference-row insert failure rolls back the project record.
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER fail_preference_insert BEFORE INSERT ON knowledge_preferences
         BEGIN SELECT RAISE(ABORT, 'injected_preference_failure'); END;",
    )
    .unwrap();
    drop(raw);
    assert!(
        orch.capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-rollback",
                knowledge_id: "pref-rollback-record",
                title: "Rollback preference",
                signal: signal("prefer rollback safety", true),
                action: PreferenceAction::SaveForProject,
                promotion_request_id: None,
                target_knowledge_id: None,
            },
            &clock,
            &redactor
        )
        .is_err()
    );
    assert!(
        orch.get_knowledge_record(PROJECT, "pref-rollback-record")
            .is_err()
    );
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch("DROP TRIGGER fail_preference_insert;")
        .unwrap();
    drop(raw);
    assert!(
        orch.list_knowledge_preferences(PROJECT, 64)
            .unwrap()
            .iter()
            .all(|row| row.preference_id != "pref-rollback")
    );
    let preferences: Vec<PreferenceRow> = orch.list_knowledge_preferences(PROJECT, 64).unwrap();
    assert_eq!(preferences.len(), 3);
    assert!(
        preferences
            .windows(2)
            .all(|pair| { pair[0].preference_id.as_str() < pair[1].preference_id.as_str() })
    );
    assert!(
        orch.get_knowledge_record(PROJECT, "pref-bad-record")
            .is_err()
    );

    // A canary in the signal text is stored redacted and never reaches DB bytes.
    let redacted = orch
        .capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-canary",
                knowledge_id: "pref-canary-record",
                title: "Canary preference",
                signal: signal(&format!("prefer token {CANARY} handling"), true),
                action: PreferenceAction::SaveForProject,
                promotion_request_id: None,
                target_knowledge_id: None,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(redacted.wrote_knowledge_record);
    let canary_record = orch
        .get_knowledge_record(PROJECT, "pref-canary-record")
        .unwrap();
    assert!(canary_record.content.contains("[REDACTED]"));
    assert!(!canary_record.content.contains(CANARY));
    let canary_pref = orch
        .list_knowledge_preferences(PROJECT, 64)
        .unwrap()
        .into_iter()
        .find(|row| row.preference_id == "pref-canary")
        .unwrap();
    assert!(!canary_pref.text.contains(CANARY));
    assert!(!db_contains(&db_path, CANARY));
}

#[test]
fn global_promotion_approval_decline_origin_and_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).unwrap();

    // Prepare an inferred global-promotion request.
    orch.capture_preference(
        &PreferenceCapture {
            project_id: PROJECT,
            preference_id: "pref-global",
            knowledge_id: "pref-global-record",
            title: "Always explain",
            signal: signal("always explain risky steps", false),
            action: PreferenceAction::SaveGlobally,
            promotion_request_id: Some("req-global"),
            target_knowledge_id: Some("global-pref"),
        },
        &clock,
        &redactor,
    )
    .unwrap();

    // Approval without a valid approval reference leaves the request pending
    // and global memory unchanged.
    assert_eq!(
        error_label(orch.resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-global",
                decision: "approve",
                approval_ref: None,
                authorized_change: false,
            },
            &clock,
            &redactor,
        )),
        "knowledge_global_promotion_requires_approval"
    );
    assert_eq!(
        error_label(orch.resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-global",
                decision: "approve",
                approval_ref: Some("bad token"),
                authorized_change: false,
            },
            &clock,
            &redactor,
        )),
        "knowledge_global_promotion_requires_approval"
    );
    assert!(orch.get_knowledge_record("global", "global-pref").is_err());
    assert_eq!(
        orch.list_knowledge_promotion_requests(PROJECT, 64).unwrap()[0].status,
        "pending"
    );

    // A mid-transaction failure on the request update rolls back the global
    // record write.
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER fail_promotion_update BEFORE UPDATE ON knowledge_promotion_requests
         BEGIN SELECT RAISE(ABORT, 'injected_promotion_failure'); END;",
    )
    .unwrap();
    drop(raw);
    let failed = orch.resolve_global_promotion(
        &GlobalPromotionResolution {
            project_id: PROJECT,
            request_id: "req-global",
            decision: "approve",
            approval_ref: Some("approval-1"),
            authorized_change: false,
        },
        &clock,
        &redactor,
    );
    assert!(failed.is_err());
    assert!(orch.get_knowledge_record("global", "global-pref").is_err());
    assert_eq!(
        orch.list_knowledge_promotion_requests(PROJECT, 64).unwrap()[0].status,
        "pending"
    );
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch("DROP TRIGGER fail_promotion_update;")
        .unwrap();
    drop(raw);

    // Approval with a valid approval reference writes the persistent global
    // record and preserves the inferred origin and memory kind.
    let approved = orch
        .resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-global",
                decision: "approve",
                approval_ref: Some("approval-1"),
                authorized_change: false,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(approved.approved);
    assert_eq!(approved.status, "approved");
    assert_eq!(approved.label, "global_promotion_approved");
    let global = orch.get_knowledge_record("global", "global-pref").unwrap();
    assert_eq!(global.layer, KnowledgeLayer::GlobalMemory);
    assert_eq!(global.scope_id, "global");
    assert_eq!(global.memory_kind, MemoryKind::Preference);
    assert_eq!(global.origin, KnowledgeOrigin::Inferred);
    assert_eq!(global.retention, RetentionClass::Persistent);
    assert!(!global.user_authored);
    assert_eq!(global.confidence_percent, 50);
    assert_eq!(global.sensitivity, Sensitivity::Internal);
    assert_eq!(global.verification, VerificationStatus::Unverified);
    assert!(global.sources.is_empty());
    assert_eq!(global.title, "Always explain");
    assert_eq!(global.content, "always explain risky steps");
    assert_eq!(
        orch.list_knowledge_promotion_requests(PROJECT, 64).unwrap()[0].status,
        "approved"
    );
    let pref = orch
        .list_knowledge_preferences(PROJECT, 64)
        .unwrap()
        .into_iter()
        .find(|row| row.preference_id == "pref-global")
        .unwrap();
    assert_eq!(pref.status, "saved_globally");

    // Already-resolved requests fail closed.
    assert_eq!(
        error_label(orch.resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-global",
                decision: "approve",
                approval_ref: Some("approval-1"),
                authorized_change: false,
            },
            &clock,
            &redactor,
        )),
        "knowledge_promotion_already_resolved"
    );
    assert_eq!(
        error_label(orch.resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-missing",
                decision: "approve",
                approval_ref: Some("approval-1"),
                authorized_change: false,
            },
            &clock,
            &redactor,
        )),
        "knowledge_promotion_not_found"
    );

    // A request id is bound to one preference, knowledge id, target and origin.
    orch.capture_preference(
        &PreferenceCapture {
            project_id: PROJECT,
            preference_id: "pref-link-a",
            knowledge_id: "pref-link-record",
            title: "Link A",
            signal: signal("always link requests once", false),
            action: PreferenceAction::SaveGlobally,
            promotion_request_id: Some("req-link"),
            target_knowledge_id: Some("global-link"),
        },
        &clock,
        &redactor,
    )
    .unwrap();
    assert_eq!(
        error_label(orch.capture_preference(
            &PreferenceCapture {
                project_id: PROJECT,
                preference_id: "pref-link-b",
                knowledge_id: "pref-link-record",
                title: "Link B",
                signal: signal("always link requests once", false),
                action: PreferenceAction::SaveGlobally,
                promotion_request_id: Some("req-link"),
                target_knowledge_id: Some("global-link"),
            },
            &clock,
            &redactor
        )),
        "knowledge_input"
    );
    assert!(
        orch.list_knowledge_preferences(PROJECT, 64)
            .unwrap()
            .iter()
            .all(|row| row.preference_id != "pref-link-b")
    );
    // A redactor that changes the promotion payload fails closed.
    orch.capture_preference(
        &PreferenceCapture {
            project_id: PROJECT,
            preference_id: "pref-redact",
            knowledge_id: "pref-redact-record",
            title: "Redact promotion",
            signal: signal("always redact promotion payload", true),
            action: PreferenceAction::SaveGlobally,
            promotion_request_id: Some("req-redact"),
            target_knowledge_id: Some("global-redact"),
        },
        &clock,
        &redactor,
    )
    .unwrap();
    let sensitive_redactor = Redactor::new(["approval-secret"]).unwrap();
    assert_eq!(
        error_label(orch.resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-redact",
                decision: "approve",
                approval_ref: Some("approval-secret"),
                authorized_change: false,
            },
            &clock,
            &sensitive_redactor
        )),
        "knowledge_redaction"
    );
    assert!(
        orch.get_knowledge_record("global", "global-redact")
            .is_err()
    );
    assert_eq!(
        orch.list_knowledge_promotion_requests(PROJECT, 64)
            .unwrap()
            .iter()
            .find(|row| row.request_id == "req-redact")
            .unwrap()
            .status,
        "pending"
    );

    // Decline leaves records and global memory untouched and stays declined.
    orch.capture_preference(
        &PreferenceCapture {
            project_id: PROJECT,
            preference_id: "pref-decline",
            knowledge_id: "pref-decline-record",
            title: "Never guess",
            signal: signal("never guess credentials", true),
            action: PreferenceAction::SaveGlobally,
            promotion_request_id: Some("req-decline"),
            target_knowledge_id: Some("global-decline"),
        },
        &clock,
        &redactor,
    )
    .unwrap();
    let declined = orch
        .resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-decline",
                decision: "decline",
                approval_ref: None,
                authorized_change: false,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(!declined.approved);
    assert_eq!(declined.status, "declined");
    assert_eq!(declined.label, "global_promotion_declined");
    assert!(
        orch.get_knowledge_record("global", "global-decline")
            .is_err()
    );
    assert!(
        orch.get_knowledge_record(PROJECT, "pref-decline-record")
            .is_ok()
    );
    let declined_row = orch
        .list_knowledge_preferences(PROJECT, 64)
        .unwrap()
        .into_iter()
        .find(|row| row.preference_id == "pref-decline")
        .unwrap();
    assert_eq!(declined_row.status, "declined");
    assert_eq!(
        error_label(orch.resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-decline",
                decision: "approve",
                approval_ref: Some("approval-2"),
                authorized_change: false,
            },
            &clock,
            &redactor,
        )),
        "knowledge_promotion_already_resolved"
    );

    // Declining with an approval reference or an invalid decision is refused.
    orch.capture_preference(
        &PreferenceCapture {
            project_id: PROJECT,
            preference_id: "pref-third",
            knowledge_id: "pref-third-record",
            title: "Prefer concise",
            signal: signal("prefer concise answers", true),
            action: PreferenceAction::SaveGlobally,
            promotion_request_id: Some("req-third"),
            target_knowledge_id: Some("global-third"),
        },
        &clock,
        &redactor,
    )
    .unwrap();
    assert_eq!(
        error_label(orch.resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-third",
                decision: "decline",
                approval_ref: Some("approval-3"),
                authorized_change: false,
            },
            &clock,
            &redactor,
        )),
        "knowledge_input"
    );
    assert_eq!(
        error_label(orch.resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-third",
                decision: "maybe",
                approval_ref: None,
                authorized_change: false,
            },
            &clock,
            &redactor,
        )),
        "knowledge_input"
    );

    // Promoting a temporary instruction is refused.
    orch.save_knowledge_record(
        &KnowledgeRecordDraft {
            layer: KnowledgeLayer::TemporarySessionContext,
            retention: RetentionClass::Session,
            memory_kind: MemoryKind::TemporaryInstruction,
            authorized_change: true,
            ..draft(
                PROJECT,
                "pref-third-record",
                KnowledgeLayer::TemporarySessionContext,
                "scope-1",
                "Temp",
                "temporary instruction content",
            )
        },
        &clock,
        &redactor,
    )
    .unwrap();
    assert_eq!(
        error_label(orch.resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-third",
                decision: "approve",
                approval_ref: Some("approval-4"),
                authorized_change: true,
            },
            &clock,
            &redactor,
        )),
        "knowledge_temporary_instruction"
    );
    assert!(orch.get_knowledge_record("global", "global-third").is_err());

    // Replacing a user-authored global record requires authorization.
    orch.save_knowledge_record(
        &draft(
            "global",
            "global-owned",
            KnowledgeLayer::GlobalMemory,
            "global",
            "Owned global",
            "user owned global content",
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    orch.capture_preference(
        &PreferenceCapture {
            project_id: PROJECT,
            preference_id: "pref-owned",
            knowledge_id: "pref-owned-record",
            title: "Owned preference",
            signal: signal("prefer owned global target", true),
            action: PreferenceAction::SaveGlobally,
            promotion_request_id: Some("req-owned"),
            target_knowledge_id: Some("global-owned"),
        },
        &clock,
        &redactor,
    )
    .unwrap();
    assert_eq!(
        error_label(orch.resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-owned",
                decision: "approve",
                approval_ref: Some("approval-5"),
                authorized_change: false,
            },
            &clock,
            &redactor,
        )),
        "knowledge_change_authorization_required"
    );
    assert_eq!(
        orch.get_knowledge_record("global", "global-owned")
            .unwrap()
            .content,
        "user owned global content"
    );
    let replaced = orch
        .resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-owned",
                decision: "approve",
                approval_ref: Some("approval-5"),
                authorized_change: true,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(replaced.approved);
    assert_eq!(
        orch.get_knowledge_record("global", "global-owned")
            .unwrap()
            .content,
        "prefer owned global target"
    );
    assert!(!db_contains(&db_path, CANARY));
}

#[test]
fn sensitive_review_restriction_reclassify_delete_and_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).unwrap();

    // Saving sensitive and restricted records auto-opens pending reviews.
    let sensitive = orch
        .save_knowledge_record(
            &KnowledgeRecordDraft {
                sensitivity: Sensitivity::Sensitive,
                ..draft(
                    PROJECT,
                    "sensitive-entry",
                    KnowledgeLayer::ProjectKnowledge,
                    "scope-1",
                    "Sensitive note",
                    "sensitive body with token marker",
                )
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(sensitive.sensitivity, Sensitivity::Sensitive);
    let restricted = orch
        .save_knowledge_record(
            &KnowledgeRecordDraft {
                sensitivity: Sensitivity::Restricted,
                ..draft(
                    PROJECT,
                    "restricted-entry",
                    KnowledgeLayer::ProjectKnowledge,
                    "scope-1",
                    "Restricted note",
                    "restricted body content",
                )
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(restricted.sensitivity, Sensitivity::Restricted);

    let reviews = orch.list_knowledge_reviews(PROJECT, 64).unwrap();
    assert_eq!(reviews.len(), 2);
    assert_eq!(reviews[0].review_id, "restricted-entry");
    assert_eq!(reviews[0].target_kind, "sensitive_entry");
    assert_eq!(reviews[0].reason, "sensitivity_restricted");
    assert_eq!(reviews[0].status, "pending");
    assert_eq!(reviews[1].review_id, "sensitive-entry");
    assert_eq!(reviews[1].reason, "sensitivity_sensitive");
    assert_eq!(
        storage_label(orch.database().list_knowledge_reviews(PROJECT, 0)),
        "knowledge_input"
    );
    assert_eq!(
        storage_label(orch.database().list_knowledge_reviews(PROJECT, 65)),
        "knowledge_input"
    );
    assert!(orch.list_knowledge_reviews(BETA, 64).unwrap().is_empty());

    // request_knowledge_review classifies sensitive and restricted records.
    let sensitive_review = orch
        .request_knowledge_review(PROJECT, "sensitive-entry", &clock)
        .unwrap();
    assert_eq!(sensitive_review.target_kind, "sensitive_entry");
    assert_eq!(sensitive_review.reason, "sensitivity_sensitive");
    assert_eq!(sensitive_review.status, "pending");
    let restricted_review = orch
        .request_knowledge_review(PROJECT, "restricted-entry", &clock)
        .unwrap();
    assert_eq!(restricted_review.target_kind, "sensitive_entry");
    assert_eq!(restricted_review.reason, "sensitivity_restricted");

    // Re-saving a pending sensitive record keeps one row, preserves created_at
    // and bumps revision and updated_at with the injected clock.
    clock.advance(10);
    orch.save_knowledge_record(
        &KnowledgeRecordDraft {
            sensitivity: Sensitivity::Sensitive,
            authorized_change: true,
            ..draft(
                PROJECT,
                "sensitive-entry",
                KnowledgeLayer::ProjectKnowledge,
                "scope-1",
                "Sensitive note",
                "sensitive body updated",
            )
        },
        &clock,
        &redactor,
    )
    .unwrap();
    let reviews = orch.list_knowledge_reviews(PROJECT, 64).unwrap();
    assert_eq!(reviews.len(), 2);
    assert_eq!(
        reviews
            .iter()
            .find(|row| row.review_id == "sensitive-entry")
            .unwrap()
            .created_at,
        NOW
    );
    let resaved = orch
        .get_knowledge_record(PROJECT, "sensitive-entry")
        .unwrap();
    assert_eq!(resaved.revision, 2);
    assert_eq!(resaved.created_at, NOW);
    assert_eq!(resaved.updated_at, NOW + 10);
    assert_eq!(
        orch.get_knowledge_record(PROJECT, "restricted-entry")
            .unwrap()
            .updated_at,
        NOW
    );

    // Search skips sensitive records unless authorized and restricted always.
    let skipped = orch
        .search_project_knowledge(&request(PROJECT, "sensitive body"), &[])
        .unwrap();
    assert_eq!(skipped.skipped_sensitive_count, 1);
    assert_eq!(skipped.skipped_restricted_count, 1);
    assert!(skipped.hits.iter().all(|hit| hit.knowledge_id.is_none()));
    let authorized = orch
        .search_project_knowledge(
            &SearchRequest {
                authorized_sensitive: true,
                ..request(PROJECT, "sensitive body")
            },
            &[],
        )
        .unwrap();
    assert_eq!(authorized.skipped_sensitive_count, 0);
    assert_eq!(authorized.skipped_restricted_count, 1);
    assert!(
        authorized
            .hits
            .iter()
            .any(|hit| { hit.knowledge_id.as_deref() == Some("sensitive-entry") })
    );
    assert!(
        authorized
            .hits
            .iter()
            .all(|hit| { hit.knowledge_id.as_deref() != Some("restricted-entry") })
    );

    // keep_restricted closes the review and leaves the record unchanged.
    let before = orch
        .get_knowledge_record(PROJECT, "sensitive-entry")
        .unwrap();
    let kept = orch
        .resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "sensitive-entry",
                decision: "keep_restricted",
                actor: "owner",
                authorized: false,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(kept.status, "closed");
    assert_eq!(kept.decision, "keep_restricted");
    assert!(!kept.record_deleted);
    assert_eq!(kept.record, None);
    let after = orch
        .get_knowledge_record(PROJECT, "sensitive-entry")
        .unwrap();
    assert_eq!(after, before);

    // Authorization, mismatch, repeated and missing reviews fail closed.
    assert_eq!(
        error_label(orch.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "restricted-entry",
                decision: "delete_entry",
                actor: "owner",
                authorized: false,
            },
            &clock,
            &redactor
        )),
        "knowledge_delete_authorization_required"
    );
    assert_eq!(
        error_label(orch.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "restricted-entry",
                decision: "confirmed_misplaced",
                actor: "owner",
                authorized: false,
            },
            &clock,
            &redactor
        )),
        "knowledge_review_decision_mismatch"
    );
    assert_eq!(
        error_label(orch.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "sensitive-entry",
                decision: "keep_restricted",
                actor: "owner",
                authorized: false,
            },
            &clock,
            &redactor
        )),
        "knowledge_review_already_resolved"
    );
    assert_eq!(
        error_label(orch.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "missing-review",
                decision: "keep_restricted",
                actor: "owner",
                authorized: false,
            },
            &clock,
            &redactor
        )),
        "knowledge_review_not_found"
    );
    assert_eq!(
        error_label(orch.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "restricted-entry",
                decision: "bogus",
                actor: "owner",
                authorized: false,
            },
            &clock,
            &redactor
        )),
        "knowledge_input"
    );
    // A redactor changing the review actor identity fails closed.
    let actor_redactor = Redactor::new(["owner"]).unwrap();
    assert_eq!(
        error_label(orch.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "restricted-entry",
                decision: "reclassify_internal",
                actor: "owner",
                authorized: true,
            },
            &clock,
            &actor_redactor
        )),
        "knowledge_redaction"
    );
    assert_eq!(
        orch.list_knowledge_reviews(PROJECT, 64)
            .unwrap()
            .into_iter()
            .find(|row| row.review_id == "restricted-entry")
            .unwrap()
            .status,
        "pending"
    );

    // reclassify_internal requires authorization for user-authored records and
    // then makes the record retrievable without authorized_sensitive.
    assert_eq!(
        error_label(orch.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "restricted-entry",
                decision: "reclassify_internal",
                actor: "owner",
                authorized: false,
            },
            &clock,
            &redactor
        )),
        "knowledge_change_authorization_required"
    );
    // Roll back a reclassification on a late review-update failure.
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER fail_review_close BEFORE UPDATE ON knowledge_review_requests
         BEGIN SELECT RAISE(ABORT, 'injected_review_failure'); END;",
    )
    .unwrap();
    drop(raw);
    assert!(
        orch.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "restricted-entry",
                decision: "reclassify_internal",
                actor: "owner",
                authorized: true,
            },
            &clock,
            &redactor
        )
        .is_err()
    );
    let unchanged = orch
        .get_knowledge_record(PROJECT, "restricted-entry")
        .unwrap();
    assert_eq!(unchanged.sensitivity, Sensitivity::Restricted);
    assert_eq!(unchanged.revision, 1);
    assert_eq!(unchanged.updated_at, NOW);
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch("DROP TRIGGER fail_review_close;")
        .unwrap();
    drop(raw);
    clock.advance(5);
    let reclassified = orch
        .resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "restricted-entry",
                decision: "reclassify_internal",
                actor: "owner",
                authorized: true,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(reclassified.status, "closed");
    assert_eq!(reclassified.decision, "reclassify_internal");
    let record = reclassified.record.expect("updated record");
    assert_eq!(record.sensitivity, Sensitivity::Internal);
    assert_eq!(record.revision, 2);
    assert_eq!(record.updated_at, NOW + 15);
    let stored = orch
        .get_knowledge_record(PROJECT, "restricted-entry")
        .unwrap();
    assert_eq!(stored.sensitivity, Sensitivity::Internal);
    assert_eq!(stored.revision, 2);
    assert_eq!(stored.updated_at, NOW + 15);
    let visible = orch
        .search_project_knowledge(&request(PROJECT, "restricted body"), &[])
        .unwrap();
    assert!(
        visible
            .hits
            .iter()
            .any(|hit| { hit.knowledge_id.as_deref() == Some("restricted-entry") })
    );

    // Re-open the closed sensitive review with a fresh sensitive save, then
    // prove delete_entry rollback on a late deletion-log failure and succeed.
    orch.save_knowledge_record(
        &KnowledgeRecordDraft {
            sensitivity: Sensitivity::Sensitive,
            authorized_change: true,
            ..draft(
                PROJECT,
                "sensitive-entry",
                KnowledgeLayer::ProjectKnowledge,
                "scope-1",
                "Sensitive note",
                "sensitive body updated again",
            )
        },
        &clock,
        &redactor,
    )
    .unwrap();
    let reopened = orch
        .list_knowledge_reviews(PROJECT, 64)
        .unwrap()
        .into_iter()
        .find(|row| row.review_id == "sensitive-entry")
        .unwrap();
    assert_eq!(reopened.status, "pending");
    assert_eq!(reopened.created_at, NOW + 15);
    assert_eq!(
        error_label(orch.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "sensitive-entry",
                decision: "delete_entry",
                actor: "owner",
                authorized: false,
            },
            &clock,
            &redactor
        )),
        "knowledge_delete_authorization_required"
    );
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER fail_deletion_log BEFORE INSERT ON knowledge_deletion_log
         BEGIN SELECT RAISE(ABORT, 'injected_deletion_failure'); END;",
    )
    .unwrap();
    drop(raw);
    assert!(
        orch.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "sensitive-entry",
                decision: "delete_entry",
                actor: "owner",
                authorized: true,
            },
            &clock,
            &redactor
        )
        .is_err()
    );
    assert!(
        orch.get_knowledge_record(PROJECT, "sensitive-entry")
            .is_ok()
    );
    assert_eq!(
        orch.list_knowledge_reviews(PROJECT, 64)
            .unwrap()
            .into_iter()
            .find(|row| row.review_id == "sensitive-entry")
            .unwrap()
            .status,
        "pending"
    );
    let raw = Connection::open(&db_path).unwrap();
    let log_before: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM knowledge_deletion_log
             WHERE project_id = ?1 AND knowledge_id = 'sensitive-entry'",
            [PROJECT],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(log_before, 0);
    raw.execute_batch("DROP TRIGGER fail_deletion_log;")
        .unwrap();
    drop(raw);
    let deleted = orch
        .resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "sensitive-entry",
                decision: "delete_entry",
                actor: "owner",
                authorized: true,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(deleted.record_deleted);
    let log = deleted.deletion.expect("deletion log");
    assert_eq!(log.knowledge_id, "sensitive-entry");
    assert_eq!(log.actor, "owner");
    assert!(log.authorized);
    assert!(
        orch.get_knowledge_record(PROJECT, "sensitive-entry")
            .is_err()
    );
    let raw = Connection::open(&db_path).unwrap();
    let count: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM knowledge_deletion_log
             WHERE project_id = ?1 AND knowledge_id = 'sensitive-entry'",
            [PROJECT],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 1);
    drop(raw);

    // Direct deletion of a sensitive record closes its pending review instead
    // of leaving it permanently pending.
    let mut direct_draft = draft(
        PROJECT,
        "sensitive-direct",
        KnowledgeLayer::ProjectKnowledge,
        "scope-1",
        "Direct sensitive",
        "direct sensitive body",
    );
    direct_draft.sensitivity = Sensitivity::Sensitive;
    direct_draft.user_authored = false;
    orch.save_knowledge_record(&direct_draft, &clock, &redactor)
        .unwrap();
    assert_eq!(
        orch.list_knowledge_reviews(PROJECT, 64)
            .unwrap()
            .into_iter()
            .find(|row| row.review_id == "sensitive-direct")
            .unwrap()
            .status,
        "pending"
    );
    orch.delete_knowledge_record(
        PROJECT,
        "sensitive-direct",
        "owner",
        false,
        &clock,
        &redactor,
    )
    .unwrap();
    let closed_direct = orch
        .list_knowledge_reviews(PROJECT, 64)
        .unwrap()
        .into_iter()
        .find(|row| row.review_id == "sensitive-direct")
        .unwrap();
    assert_eq!(closed_direct.status, "closed");
    assert_eq!(closed_direct.decision.as_deref(), Some("delete_entry"));
    assert_eq!(
        error_label(orch.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "sensitive-direct",
                decision: "keep_restricted",
                actor: "owner",
                authorized: false,
            },
            &clock,
            &redactor
        )),
        "knowledge_review_already_resolved"
    );

    // A late review-row insert failure rolls back the sensitive record save.
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER fail_review_insert BEFORE INSERT ON knowledge_review_requests
         BEGIN SELECT RAISE(ABORT, 'injected_review_insert_failure'); END;",
    )
    .unwrap();
    drop(raw);
    let mut rollback_draft = draft(
        PROJECT,
        "sensitive-rollback",
        KnowledgeLayer::ProjectKnowledge,
        "scope-1",
        "Sensitive rollback",
        "sensitive rollback body",
    );
    rollback_draft.sensitivity = Sensitivity::Sensitive;
    assert!(
        orch.save_knowledge_record(&rollback_draft, &clock, &redactor)
            .is_err()
    );
    assert!(
        orch.get_knowledge_record(PROJECT, "sensitive-rollback")
            .is_err()
    );
    let raw = Connection::open(&db_path).unwrap();
    let review_count: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM knowledge_review_requests
             WHERE project_id = ?1 AND review_id = 'sensitive-rollback'",
            [PROJECT],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(review_count, 0);
    raw.execute_batch("DROP TRIGGER fail_review_insert;")
        .unwrap();
    drop(raw);
    assert!(!db_contains(&db_path, CANARY));
}

#[test]
fn quarantine_review_and_cross_project_isolation() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).unwrap();

    // A misplaced global-memory row is quarantined from scoped retrieval.
    let raw = Connection::open(&db_path).unwrap();
    raw.execute(
        "INSERT INTO knowledge_records
            (project_id, knowledge_id, layer, scope_id, origin, title, content,
             verification, confidence_percent, sensitivity, retention, revision,
             sources, user_authored, created_at, updated_at, expires_at, memory_kind)
         VALUES (?1, 'misplaced-global', 'global_memory', 'scope-1', 'explicit',
                 'Misplaced row', 'misplaced body alpha-only', 'verified', 90, 'internal',
                 'persistent', 1, '[]', 1, 100, 100, NULL, 'fact')",
        [PROJECT],
    )
    .unwrap();
    drop(raw);

    let quarantined = orch.list_quarantined_knowledge(PROJECT, 64).unwrap();
    assert_eq!(quarantined.len(), 1);
    assert_eq!(quarantined[0].record.knowledge_id, "misplaced-global");
    assert_eq!(quarantined[0].reason, "misplaced_project_data");
    assert!(
        orch.list_quarantined_knowledge(BETA, 64)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        storage_label(orch.database().list_quarantined_knowledge(PROJECT, 0)),
        "knowledge_input"
    );
    assert_eq!(
        storage_label(orch.database().list_quarantined_knowledge(PROJECT, 65)),
        "knowledge_input"
    );
    let alpha_search = orch
        .search_project_knowledge(&request(PROJECT, "misplaced body"), &[])
        .unwrap();
    assert_eq!(alpha_search.quarantined_count, 1);
    assert!(
        alpha_search
            .hits
            .iter()
            .all(|hit| { hit.knowledge_id.as_deref() != Some("misplaced-global") })
    );
    let beta_search = orch
        .search_project_knowledge(&request(BETA, "misplaced body alpha-only"), &[])
        .unwrap();
    assert!(beta_search.hits.is_empty());
    assert_eq!(beta_search.quarantined_count, 0);

    // request_knowledge_review classifies the row and fails closed on ordinary
    // records.
    orch.save_knowledge_record(
        &draft(
            PROJECT,
            "ordinary",
            KnowledgeLayer::ProjectKnowledge,
            "scope-1",
            "Ordinary",
            "ordinary content",
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    assert_eq!(
        error_label(orch.request_knowledge_review(PROJECT, "ordinary", &clock)),
        "knowledge_review_not_required"
    );
    assert_eq!(
        error_label(orch.request_knowledge_review(PROJECT, "missing", &clock)),
        "knowledge_not_found"
    );
    let review = orch
        .request_knowledge_review(PROJECT, "misplaced-global", &clock)
        .unwrap();
    assert_eq!(review.target_kind, "quarantined_record");
    assert_eq!(review.reason, "misplaced_project_data");
    assert_eq!(review.status, "pending");
    assert_eq!(review.review_id, "misplaced-global");

    // confirmed_misplaced closes the review and leaves the row quarantined.
    let confirmed = orch
        .resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "misplaced-global",
                decision: "confirmed_misplaced",
                actor: "owner",
                authorized: false,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(confirmed.status, "closed");
    assert_eq!(confirmed.decision, "confirmed_misplaced");
    assert!(!confirmed.record_deleted);
    assert_eq!(
        orch.list_quarantined_knowledge(PROJECT, 64).unwrap().len(),
        1
    );

    // deleted_misplaced requires authorization for user-authored rows and rolls
    // back atomically on a late deletion-log failure.
    let review = orch
        .request_knowledge_review(PROJECT, "misplaced-global", &clock)
        .unwrap();
    assert_eq!(review.status, "pending");
    assert_eq!(
        error_label(orch.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "misplaced-global",
                decision: "deleted_misplaced",
                actor: "owner",
                authorized: false,
            },
            &clock,
            &redactor,
        )),
        "knowledge_delete_authorization_required"
    );
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER fail_quarantine_log BEFORE INSERT ON knowledge_deletion_log
         BEGIN SELECT RAISE(ABORT, 'injected_deletion_failure'); END;",
    )
    .unwrap();
    drop(raw);
    assert!(
        orch.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "misplaced-global",
                decision: "deleted_misplaced",
                actor: "owner",
                authorized: true,
            },
            &clock,
            &redactor,
        )
        .is_err()
    );
    assert_eq!(
        orch.list_quarantined_knowledge(PROJECT, 64).unwrap().len(),
        1
    );
    assert_eq!(
        orch.list_knowledge_reviews(PROJECT, 64).unwrap()[0].status,
        "pending"
    );
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch("DROP TRIGGER fail_quarantine_log;")
        .unwrap();
    drop(raw);
    let deleted = orch
        .resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "misplaced-global",
                decision: "deleted_misplaced",
                actor: "owner",
                authorized: true,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(deleted.record_deleted);
    assert_eq!(
        deleted.deletion.unwrap().layer,
        KnowledgeLayer::GlobalMemory
    );
    assert!(
        orch.list_quarantined_knowledge(PROJECT, 64)
            .unwrap()
            .is_empty()
    );
    let raw = Connection::open(&db_path).unwrap();
    let log_count: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM knowledge_deletion_log
             WHERE project_id = ?1 AND knowledge_id = 'misplaced-global'",
            [PROJECT],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(log_count, 1);
    drop(raw);
    // Cross-project probe: project B never sees project A's records or canary.
    let probe = orch
        .search_project_knowledge(
            &SearchRequest {
                include_global_memory: true,
                ..request(BETA, "ordinary content")
            },
            &[],
        )
        .unwrap();
    assert!(probe.hits.is_empty());
    assert_eq!(probe.quarantined_count, 0);
    assert!(!db_contains(&db_path, CANARY));
}

fn build_schema_22_db(path: &Path) {
    let raw = Connection::open(path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 22) {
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
         VALUES ('project-alpha', 'old-rule', 'project_knowledge', 'owner', 1, 90);",
    )
    .unwrap();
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

#[test]
fn schema_22_gate_partial_and_drift_gate_fail_closed_and_upgrade_preserves_rows() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("legacy22.sqlite");
    build_schema_22_db(&db_path);
    let before_derived = {
        let raw = Connection::open(&db_path).unwrap();
        let record_old = dump_rows(
            &raw,
            "SELECT project_id, knowledge_id, layer, scope_id, origin, title, content, verification, confidence_percent, sensitivity, retention, revision, sources, user_authored, created_at, updated_at, expires_at FROM knowledge_records WHERE project_id = 'project-alpha' AND knowledge_id = 'legacy-rule'",
        );
        let state = dump_rows(
            &raw,
            "SELECT project_id, branch, worktree, revision, updated_at FROM project_index_state ORDER BY project_id, branch, worktree",
        );
        let entries = dump_rows(
            &raw,
            "SELECT project_id, branch, worktree, entry_id, path, content, citation FROM project_index_entries ORDER BY entry_id",
        );
        let exclusions = dump_rows(
            &raw,
            "SELECT project_id, branch, worktree, path, reason, updated_at FROM knowledge_exclusions ORDER BY path",
        );
        let log = dump_rows(
            &raw,
            "SELECT project_id, knowledge_id, layer, actor, authorized, deleted_at FROM knowledge_deletion_log ORDER BY deleted_at, knowledge_id",
        );
        (record_old, state, entries, exclusions, log)
    };
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::new([CANARY]).unwrap();
    let mut orch =
        Orchestrator::from_database(impkeeper_storage::Database::open(&db_path).unwrap());

    // Schema 22 fails closed for every table-backed knowledge API.
    assert_eq!(
        storage_label(orch.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
    let capture = PreferenceCapture {
        project_id: PROJECT,
        preference_id: "pref-schema",
        knowledge_id: "pref-schema-record",
        title: "Schema preference",
        signal: signal("prefer schema gating", true),
        action: PreferenceAction::SaveForProject,
        promotion_request_id: None,
        target_knowledge_id: None,
    };
    let probe_snapshot = impkeeper_knowledge::ProjectSnapshot {
        project_id: PROJECT.to_string(),
        branch: "main".to_string(),
        worktree: "main".to_string(),
        revision: "rev-probe".to_string(),
        files: vec![],
        pending_edits: vec![],
        explicit_exclusions: vec![],
    };
    let schema_calls: Vec<&'static str> = vec![
        error_label(orch.save_knowledge_record(
            &draft(
                PROJECT,
                "schema-probe",
                KnowledgeLayer::ProjectKnowledge,
                "scope-1",
                "Probe",
                "probe content",
            ),
            &clock,
            &redactor,
        )),
        error_label(orch.get_knowledge_record(PROJECT, "legacy-rule")),
        error_label(orch.list_knowledge_records(PROJECT, 64)),
        error_label(orch.delete_knowledge_record(
            PROJECT,
            "legacy-rule",
            "owner",
            true,
            &clock,
            &redactor,
        )),
        error_label(orch.index_project_snapshot(&probe_snapshot, &clock, &redactor)),
        error_label(orch.rebuild_project_index(&probe_snapshot, &clock, &redactor)),
        error_label(orch.index_freshness(&probe_snapshot)),
        error_label(orch.list_index_scopes(PROJECT)),
        error_label(orch.prune_index_scope(PROJECT, "main", "main")),
        error_label(orch.search_project_knowledge(&request(PROJECT, "legacy"), &[])),
        error_label(orch.search_project_knowledge_with_scorer(
            &request(PROJECT, "legacy"),
            &[],
            Some(&FixtureSemanticScorer),
        )),
        error_label(orch.knowledge_flags(PROJECT)),
        error_label(orch.capture_preference(&capture, &clock, &redactor)),
        error_label(orch.list_knowledge_preferences(PROJECT, 64)),
        error_label(orch.list_knowledge_promotion_requests(PROJECT, 64)),
        error_label(orch.resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-schema",
                decision: "approve",
                approval_ref: Some("approval-1"),
                authorized_change: false,
            },
            &clock,
            &redactor,
        )),
        error_label(orch.request_knowledge_review(PROJECT, "legacy-rule", &clock)),
        error_label(orch.list_knowledge_reviews(PROJECT, 64)),
        error_label(orch.list_quarantined_knowledge(PROJECT, 64)),
        error_label(orch.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "legacy-rule",
                decision: "keep_restricted",
                actor: "owner",
                authorized: false,
            },
            &clock,
            &redactor,
        )),
    ];
    assert!(
        schema_calls
            .iter()
            .all(|label| *label == KNOWLEDGE_SCHEMA_REASON)
    );
    assert_eq!(
        storage_label(orch.database().list_knowledge_exclusions(PROJECT)),
        KNOWLEDGE_SCHEMA_REASON
    );

    // Upgrade applies migrations 0023 and 0024 and preserves every legacy row
    // with memory_kind defaulted to fact.
    let applied = orch.database_mut().migrate(&clock).unwrap();
    assert_eq!(applied.len(), 29);
    assert_eq!(applied[0].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[1].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[2].name, "0025_knowledge_telemetry");
    assert_eq!(applied[3].name, "0026_extensions");
    assert_eq!(applied[5].name, "0028_extension_workers");
    assert_eq!(applied[6].version, 29);
    assert_eq!(applied[6].name, "0029_extension_hooks_workflows");
    assert_eq!(orch.database().schema_version().unwrap(), 51);
    let preserved = orch.get_knowledge_record(PROJECT, "legacy-rule").unwrap();
    assert_eq!(preserved.memory_kind, MemoryKind::Fact);
    assert_eq!(preserved.content, "legacy rule content");
    assert!(orch.database().has_knowledge_schema().unwrap());
    {
        let raw = Connection::open(&db_path).unwrap();
        let after = (
            dump_rows(
                &raw,
                "SELECT project_id, knowledge_id, layer, scope_id, origin, title, content, verification, confidence_percent, sensitivity, retention, revision, sources, user_authored, created_at, updated_at, expires_at FROM knowledge_records WHERE project_id = 'project-alpha' AND knowledge_id = 'legacy-rule'",
            ),
            dump_rows(
                &raw,
                "SELECT project_id, branch, worktree, revision, updated_at FROM project_index_state ORDER BY project_id, branch, worktree",
            ),
            dump_rows(
                &raw,
                "SELECT project_id, branch, worktree, entry_id, path, content, citation FROM project_index_entries ORDER BY entry_id",
            ),
            dump_rows(
                &raw,
                "SELECT project_id, branch, worktree, path, reason, updated_at FROM knowledge_exclusions ORDER BY path",
            ),
            dump_rows(
                &raw,
                "SELECT project_id, knowledge_id, layer, actor, authorized, deleted_at FROM knowledge_deletion_log ORDER BY deleted_at, knowledge_id",
            ),
        );
        assert_eq!(before_derived, after);
        let memory_kind: String = raw
            .query_row(
                "SELECT memory_kind FROM knowledge_records WHERE project_id = 'project-alpha' AND knowledge_id = 'legacy-rule'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(memory_kind, "fact");
        for table in [
            "knowledge_preferences",
            "knowledge_promotion_requests",
            "knowledge_review_requests",
        ] {
            let count: i64 = raw
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(count, 0, "{table} backfilled");
        }
    }
    // New APIs work on the upgraded database and the preference capture path
    // is no longer schema-gated.
    let outcome = orch
        .capture_preference(&capture, &clock, &redactor)
        .unwrap();
    assert!(outcome.wrote_knowledge_record);

    // Partial table set fails closed.
    let partial_path = dir.path().join("partial.sqlite");
    {
        let raw = Connection::open(&partial_path).unwrap();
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
        raw.execute_batch("DROP TABLE knowledge_review_requests;")
            .unwrap();
    }
    let mut partial =
        Orchestrator::from_database(impkeeper_storage::Database::open(&partial_path).unwrap());
    assert_eq!(
        storage_label(partial.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(partial.list_knowledge_reviews(PROJECT, 64)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(partial.resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-partial",
                decision: "approve",
                approval_ref: Some("approval-1"),
                authorized_change: false,
            },
            &clock,
            &redactor,
        )),
        KNOWLEDGE_SCHEMA_REASON
    );

    assert_eq!(
        error_label(partial.list_knowledge_promotion_requests(PROJECT, 64)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(partial.list_quarantined_knowledge(PROJECT, 64)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(partial.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "legacy-rule",
                decision: "confirmed_misplaced",
                actor: "owner",
                authorized: false,
            },
            &clock,
            &redactor,
        )),
        KNOWLEDGE_SCHEMA_REASON
    );

    // Drifted columns fail closed.
    let drift_path = dir.path().join("drift.sqlite");
    {
        let raw = Connection::open(&drift_path).unwrap();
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
        raw.execute_batch("ALTER TABLE knowledge_preferences ADD COLUMN extra TEXT;")
            .unwrap();
    }
    let mut drift =
        Orchestrator::from_database(impkeeper_storage::Database::open(&drift_path).unwrap());
    assert_eq!(
        storage_label(drift.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drift.list_knowledge_preferences(PROJECT, 64)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drift.list_quarantined_knowledge(PROJECT, 64)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drift.request_knowledge_review(PROJECT, "legacy-rule", &clock)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drift.resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-drift",
                decision: "decline",
                approval_ref: None,
                authorized_change: false,
            },
            &clock,
            &redactor,
        )),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drift.list_knowledge_reviews(PROJECT, 64)),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(drift.resolve_knowledge_review(
            &KnowledgeReviewResolution {
                project_id: PROJECT,
                review_id: "legacy-rule",
                decision: "keep_restricted",
                actor: "owner",
                authorized: false,
            },
            &clock,
            &redactor,
        )),
        KNOWLEDGE_SCHEMA_REASON
    );
}
