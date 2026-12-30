use std::path::{Path, PathBuf};

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_knowledge::{
    ExperienceDetails, ExperienceOutcome, KnowledgeFlag, KnowledgeLayer, KnowledgeOrigin,
    KnowledgeSource, MAX_EXPERIENCE_MAX_AGE_SECONDS, MemoryKind, ProjectFile, ProjectSnapshot,
    RetentionClass, RetrievalKind, RootCause, SearchRequest, SearchScope, Sensitivity,
    VerificationStatus,
};
use impkeeper_orchestrator::{
    ExperienceVerification, GlobalPromotionResolution, KnowledgeRecord, KnowledgeRecordDraft,
    Orchestrator, OrchestratorError,
};
use impkeeper_storage::{KNOWLEDGE_SCHEMA_REASON, StorageError};
use rusqlite::{Connection, params};
use serde_json::Value;

const PROJECT: &str = "project-alpha";
const BETA: &str = "project-beta";
const NOW: i64 = 1_800_000_000;
const CANARY: &str = "fixture-knowledge-canary-wp08";
const QUERY: &str = "retry handshake";

struct ChangingRedactor;

impl PayloadRedactor for ChangingRedactor {
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Ok(Value::String("changed".to_string()))
    }
}

fn open_fresh(dir: &Path) -> (Orchestrator, FixedClock, PathBuf) {
    let db_path = dir.join("experience.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch =
        Orchestrator::open(&db_path, &clock, &mut DeterministicRandom::new(17)).expect("open");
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

fn source(path: &str, revision: &str) -> KnowledgeSource {
    KnowledgeSource {
        path: path.to_string(),
        revision: revision.to_string(),
    }
}

fn details(outcome: ExperienceOutcome, root_cause: Option<RootCause>) -> ExperienceDetails {
    ExperienceDetails {
        outcome,
        root_cause,
        max_age_seconds: 3_600,
    }
}

fn snapshot(revision: &str, content: &str) -> ProjectSnapshot {
    snapshot_files(revision, &[("src/lib.rs", content)])
}

fn snapshot_files(revision: &str, files: &[(&str, &str)]) -> ProjectSnapshot {
    ProjectSnapshot {
        project_id: PROJECT.to_string(),
        branch: "main".to_string(),
        worktree: "main".to_string(),
        revision: revision.to_string(),
        files: files
            .iter()
            .map(|(path, content)| ProjectFile {
                path: (*path).to_string(),
                language: "rust".to_string(),
                content: (*content).to_string(),
                revision: revision.to_string(),
            })
            .collect(),
        pending_edits: vec![],
        explicit_exclusions: vec![],
    }
}

#[allow(clippy::too_many_arguments)]
fn experience_draft<'a>(
    project_id: &'a str,
    knowledge_id: &'a str,
    title: &'a str,
    content: &'a str,
    experience: Option<ExperienceDetails>,
    verification: VerificationStatus,
    sources: Vec<KnowledgeSource>,
    user_authored: bool,
) -> KnowledgeRecordDraft<'a> {
    KnowledgeRecordDraft {
        project_id,
        knowledge_id,
        layer: KnowledgeLayer::ProjectKnowledge,
        scope_id: if project_id == "global" {
            "global"
        } else {
            "project:project-alpha"
        },
        origin: KnowledgeOrigin::Explicit,
        memory_kind: MemoryKind::Experience,
        title,
        content,
        verification,
        confidence_percent: 90,
        sensitivity: Sensitivity::Internal,
        retention: RetentionClass::Project,
        sources,
        experience,
        user_authored,
        expires_at: None,
        authorized_change: true,
    }
}

fn search(project: &str, now: i64) -> SearchRequest {
    SearchRequest {
        scope: SearchScope {
            project_id: project.to_string(),
            task_id: None,
            phase: None,
            language: None,
            role: None,
        },
        query: QUERY.to_string(),
        kinds: vec![RetrievalKind::Decision],
        max_results: 16,
        token_budget: 8_192,
        metadata: Default::default(),
        recent_change_paths: vec![],
        semantic_enabled: false,
        include_global_memory: false,
        authorized_sensitive: false,
        now_unix_seconds: now,
    }
}

fn seed_promotion_request(path: &Path, knowledge_id: &str, request_id: &str) {
    let conn = Connection::open(path).unwrap();
    conn.execute(
        "INSERT INTO knowledge_promotion_requests
            (project_id, request_id, knowledge_id, target_knowledge_id, preference_id,
             origin, status, approval_ref, created_at, decided_at)
         VALUES (?1, ?2, ?3, ?4, NULL, 'explicit', 'pending', NULL, ?5, NULL)",
        params![
            PROJECT,
            request_id,
            knowledge_id,
            format!("global-{knowledge_id}"),
            NOW
        ],
    )
    .unwrap();
}

#[test]
fn experience_shapes_validation_global_promotion_and_canary_redaction() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::new([CANARY]).unwrap();

    // All three Q281 shapes store project-scoped with evidence references.
    let verified_solution = orch
        .save_knowledge_record(
            &experience_draft(
                PROJECT,
                "exp-solution",
                &format!("retry handshake solution {CANARY}"),
                &format!("verified retry handshake fix {CANARY}"),
                Some(details(ExperienceOutcome::VerifiedSolution, None)),
                VerificationStatus::Verified,
                vec![source(&format!("src/{CANARY}.rs"), "r1")],
                false,
            ),
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(verified_solution.memory_kind, MemoryKind::Experience);
    assert_eq!(
        verified_solution.experience.as_ref().unwrap().outcome,
        ExperienceOutcome::VerifiedSolution
    );
    assert!(verified_solution.title.contains("[REDACTED]"));
    assert!(!verified_solution.title.contains(CANARY));
    assert!(!verified_solution.sources[0].path.contains(CANARY));
    assert!(!db_contains(&db_path, CANARY));
    let stored = orch.get_knowledge_record(PROJECT, "exp-solution").unwrap();
    assert_eq!(stored.experience, verified_solution.experience);
    assert_eq!(stored.sources, verified_solution.sources);

    let failed_approach = orch
        .save_knowledge_record(
            &experience_draft(
                PROJECT,
                "exp-failed",
                "retry handshake failed approach",
                "inferred retry handshake approach failed",
                Some(details(ExperienceOutcome::FailedApproach, None)),
                VerificationStatus::Verified,
                vec![source("src/lib.rs", "r1")],
                false,
            ),
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(
        failed_approach.experience.as_ref().unwrap().outcome,
        ExperienceOutcome::FailedApproach
    );

    let root_cause = orch
        .save_knowledge_record(
            &experience_draft(
                PROJECT,
                "exp-root",
                "retry handshake root cause",
                "root cause of retry handshake timeout",
                Some(details(
                    ExperienceOutcome::RootCause,
                    Some(RootCause::Compression),
                )),
                VerificationStatus::Unverified,
                vec![source("src/lib.rs", "r1")],
                true,
            ),
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(
        root_cause.experience.as_ref().unwrap().root_cause,
        Some(RootCause::Compression)
    );
    let listed = orch.list_knowledge_records(PROJECT, 16).unwrap();
    assert_eq!(listed.len(), 3);

    // Fail-closed shape and bound validation with no rows written.
    let cases: Vec<KnowledgeRecordDraft<'_>> = vec![
        experience_draft(
            PROJECT,
            "bad-missing-details",
            "bad",
            "bad",
            None,
            VerificationStatus::Verified,
            vec![source("src/lib.rs", "r1")],
            false,
        ),
        experience_draft(
            PROJECT,
            "bad-root-missing",
            "bad",
            "bad",
            Some(details(ExperienceOutcome::RootCause, None)),
            VerificationStatus::Verified,
            vec![source("src/lib.rs", "r1")],
            false,
        ),
        experience_draft(
            PROJECT,
            "bad-root-on-solution",
            "bad",
            "bad",
            Some(details(
                ExperienceOutcome::VerifiedSolution,
                Some(RootCause::Tool),
            )),
            VerificationStatus::Verified,
            vec![source("src/lib.rs", "r1")],
            false,
        ),
        experience_draft(
            PROJECT,
            "bad-zero-age",
            "bad",
            "bad",
            Some(ExperienceDetails {
                outcome: ExperienceOutcome::VerifiedSolution,
                root_cause: None,
                max_age_seconds: 0,
            }),
            VerificationStatus::Verified,
            vec![source("src/lib.rs", "r1")],
            false,
        ),
        experience_draft(
            PROJECT,
            "bad-large-age",
            "bad",
            "bad",
            Some(ExperienceDetails {
                outcome: ExperienceOutcome::VerifiedSolution,
                root_cause: None,
                max_age_seconds: MAX_EXPERIENCE_MAX_AGE_SECONDS + 1,
            }),
            VerificationStatus::Verified,
            vec![source("src/lib.rs", "r1")],
            false,
        ),
        experience_draft(
            PROJECT,
            "bad-no-evidence",
            "bad",
            "bad",
            Some(details(ExperienceOutcome::VerifiedSolution, None)),
            VerificationStatus::Verified,
            vec![],
            false,
        ),
    ];
    for draft in &cases {
        assert_eq!(
            error_label(orch.save_knowledge_record(draft, &clock, &redactor)),
            "knowledge_input"
        );
    }
    let fact_with_experience = KnowledgeRecordDraft {
        memory_kind: MemoryKind::Fact,
        experience: Some(details(ExperienceOutcome::VerifiedSolution, None)),
        ..experience_draft(
            PROJECT,
            "bad-fact-experience",
            "bad",
            "bad",
            Some(details(ExperienceOutcome::VerifiedSolution, None)),
            VerificationStatus::Verified,
            vec![source("src/lib.rs", "r1")],
            false,
        )
    };
    assert_eq!(
        error_label(orch.save_knowledge_record(&fact_with_experience, &clock, &redactor)),
        "knowledge_input"
    );
    let wrong_layer = KnowledgeRecordDraft {
        layer: KnowledgeLayer::TemporarySessionContext,
        retention: RetentionClass::Session,
        ..experience_draft(
            PROJECT,
            "bad-layer",
            "bad",
            "bad",
            Some(details(ExperienceOutcome::VerifiedSolution, None)),
            VerificationStatus::Verified,
            vec![source("src/lib.rs", "r1")],
            false,
        )
    };
    assert_eq!(
        error_label(orch.save_knowledge_record(&wrong_layer, &clock, &redactor)),
        "knowledge_input"
    );
    let direct_global = KnowledgeRecordDraft {
        project_id: "global",
        scope_id: "global",
        layer: KnowledgeLayer::GlobalMemory,
        sources: vec![],
        experience: Some(details(ExperienceOutcome::VerifiedSolution, None)),
        ..experience_draft(
            "global",
            "bad-global",
            "bad",
            "bad",
            Some(details(ExperienceOutcome::VerifiedSolution, None)),
            VerificationStatus::Verified,
            vec![],
            false,
        )
    };
    assert_eq!(
        error_label(orch.save_knowledge_record(&direct_global, &clock, &redactor)),
        "knowledge_experience_project_scoped"
    );
    assert_eq!(orch.list_knowledge_records(PROJECT, 16).unwrap().len(), 3);

    // Global promotion requires approval and strips project source facts.
    seed_promotion_request(&db_path, "exp-solution", "req-exp");
    assert_eq!(
        error_label(orch.resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-exp",
                decision: "approve",
                approval_ref: None,
                authorized_change: true,
            },
            &clock,
            &redactor,
        )),
        "knowledge_global_promotion_requires_approval"
    );
    assert!(
        orch.list_knowledge_promotion_requests(PROJECT, 16)
            .unwrap()
            .iter()
            .any(|request| request.request_id == "req-exp" && request.status == "pending")
    );
    assert_eq!(
        error_label(orch.get_knowledge_record("global", "global-exp-solution")),
        "knowledge_not_found"
    );
    let promoted = orch
        .resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-exp",
                decision: "approve",
                approval_ref: Some("approval-exp"),
                authorized_change: true,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(promoted.label, "global_promotion_approved");
    let global = promoted.global_record.expect("global record");
    assert_eq!(global.project_id, "global");
    assert_eq!(global.scope_id, "global");
    assert_eq!(global.layer, KnowledgeLayer::GlobalMemory);
    assert_eq!(global.memory_kind, MemoryKind::Experience);
    assert!(global.sources.is_empty());
    assert_eq!(global.experience, verified_solution.experience);
    let reread = orch
        .get_knowledge_record("global", "global-exp-solution")
        .unwrap();
    assert!(reread.sources.is_empty());
    assert_eq!(reread.experience, verified_solution.experience);
    assert_eq!(orch.list_knowledge_records(BETA, 16).unwrap().len(), 0);
}

#[test]
fn verification_contradiction_flag_and_unverified_retrieval_exclusion() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _) = open_fresh(dir.path());
    let redactor = Redactor::empty();
    let snap = snapshot("r1", "fn retry_handshake() {}");
    orch.index_project_snapshot(&snap, &clock, &redactor)
        .unwrap();

    let unverified = orch
        .save_knowledge_record(
            &experience_draft(
                PROJECT,
                "exp-unverified",
                "retry handshake candidate",
                "retry handshake unverified advice",
                Some(details(ExperienceOutcome::VerifiedSolution, None)),
                VerificationStatus::Unverified,
                vec![source("src/lib.rs", "r1")],
                false,
            ),
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(unverified.verification, VerificationStatus::Unverified);
    let verified = orch
        .save_knowledge_record(
            &experience_draft(
                PROJECT,
                "exp-verified",
                "retry handshake verified",
                "retry handshake verified advice",
                Some(details(ExperienceOutcome::VerifiedSolution, None)),
                VerificationStatus::Verified,
                vec![source("src/lib.rs", "r1")],
                false,
            ),
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(verified.verification, VerificationStatus::Verified);

    // Unverified experience is kept and listable but never returned.
    let response = orch
        .search_project_knowledge(&search(PROJECT, NOW), &[])
        .unwrap();
    assert_eq!(response.hits.len(), 1);
    assert_eq!(
        response.hits[0].knowledge_id.as_deref(),
        Some("exp-verified")
    );
    assert_eq!(response.skipped_unverified_experience_count, 1);
    assert_eq!(response.skipped_stale_experience_count, 0);
    assert_eq!(orch.list_knowledge_records(PROJECT, 16).unwrap().len(), 2);

    // Verification requires evidence, a valid decision, an experience record,
    // authorization for user-authored records and fail-closed redaction.
    let non_experience = KnowledgeRecordDraft {
        knowledge_id: "fact-1",
        memory_kind: MemoryKind::Fact,
        experience: None,
        ..experience_draft(
            PROJECT,
            "fact-1",
            "fact",
            "plain fact content",
            None,
            VerificationStatus::Verified,
            vec![source("src/lib.rs", "r1")],
            false,
        )
    };
    orch.save_knowledge_record(&non_experience, &clock, &redactor)
        .unwrap();
    assert_eq!(
        error_label(orch.resolve_experience_verification(
            &ExperienceVerification {
                project_id: PROJECT,
                knowledge_id: "fact-1",
                decision: "verify",
                evidence: vec![source("src/lib.rs", "r1")],
                actor: "owner",
                authorized_change: true,
            },
            &clock,
            &redactor,
        )),
        "knowledge_experience_required"
    );
    assert_eq!(
        error_label(orch.resolve_experience_verification(
            &ExperienceVerification {
                project_id: PROJECT,
                knowledge_id: "exp-unverified",
                decision: "maybe",
                evidence: vec![source("src/lib.rs", "r1")],
                actor: "owner",
                authorized_change: true,
            },
            &clock,
            &redactor,
        )),
        "knowledge_input"
    );
    assert_eq!(
        error_label(orch.resolve_experience_verification(
            &ExperienceVerification {
                project_id: PROJECT,
                knowledge_id: "exp-unverified",
                decision: "verify",
                evidence: vec![],
                actor: "owner",
                authorized_change: true,
            },
            &clock,
            &redactor,
        )),
        "knowledge_input"
    );
    assert_eq!(
        error_label(orch.resolve_experience_verification(
            &ExperienceVerification {
                project_id: PROJECT,
                knowledge_id: "exp-unverified",
                decision: "verify",
                evidence: vec![source("src/lib.rs", "r1")],
                actor: "owner",
                authorized_change: true,
            },
            &clock,
            &ChangingRedactor,
        )),
        "knowledge_redaction"
    );
    assert_eq!(
        orch.get_knowledge_record(PROJECT, "exp-unverified")
            .unwrap()
            .verification,
        VerificationStatus::Unverified
    );

    // Verify with fresh evidence: stored, read back, and now returned.
    let verified_again = orch
        .resolve_experience_verification(
            &ExperienceVerification {
                project_id: PROJECT,
                knowledge_id: "exp-unverified",
                decision: "verify",
                evidence: vec![source("src/lib.rs", "r1")],
                actor: "owner",
                authorized_change: true,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(verified_again.verification, VerificationStatus::Verified);
    assert_eq!(verified_again.revision, 2);
    assert_eq!(
        orch.get_knowledge_record(PROJECT, "exp-unverified")
            .unwrap()
            .verification,
        VerificationStatus::Verified
    );
    let response = orch
        .search_project_knowledge(&search(PROJECT, NOW), &[])
        .unwrap();
    assert_eq!(response.hits.len(), 2);
    assert_eq!(response.skipped_unverified_experience_count, 0);

    // Contradiction uses the existing flag and excludes the record again.
    let contradicted = orch
        .resolve_experience_verification(
            &ExperienceVerification {
                project_id: PROJECT,
                knowledge_id: "exp-verified",
                decision: "contradict",
                evidence: vec![source("src/lib.rs", "r1")],
                actor: "owner",
                authorized_change: true,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(contradicted.verification, VerificationStatus::Contradicted);
    let flags = orch.knowledge_flags(PROJECT).unwrap();
    assert!(flags.iter().any(|flag| {
        flag.knowledge_id == "exp-verified"
            && flag.flag == KnowledgeFlag::UnresolvedContradiction
            && flag.detail == "verification_contradicted"
    }));
    let response = orch
        .search_project_knowledge(&search(PROJECT, NOW), &[])
        .unwrap();
    assert_eq!(response.hits.len(), 1);
    assert_eq!(
        response.hits[0].knowledge_id.as_deref(),
        Some("exp-unverified")
    );
    assert_eq!(response.skipped_unverified_experience_count, 1);
    let resolved = orch
        .resolve_experience_verification(
            &ExperienceVerification {
                project_id: PROJECT,
                knowledge_id: "exp-verified",
                decision: "verify",
                evidence: vec![source("src/lib.rs", "r1")],
                actor: "owner",
                authorized_change: true,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(resolved.verification, VerificationStatus::Verified);
    assert!(!orch.knowledge_flags(PROJECT).unwrap().iter().any(|flag| {
        flag.knowledge_id == "exp-verified" && flag.flag == KnowledgeFlag::UnresolvedContradiction
    }));

    // User-authored experience requires authorized_change.
    let user_authored = orch
        .save_knowledge_record(
            &experience_draft(
                PROJECT,
                "exp-user",
                "retry handshake user",
                "retry handshake user content",
                Some(details(ExperienceOutcome::FailedApproach, None)),
                VerificationStatus::Unverified,
                vec![source("src/lib.rs", "r1")],
                true,
            ),
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(user_authored.user_authored);
    assert_eq!(
        error_label(orch.resolve_experience_verification(
            &ExperienceVerification {
                project_id: PROJECT,
                knowledge_id: "exp-user",
                decision: "verify",
                evidence: vec![source("src/lib.rs", "r1")],
                actor: "owner",
                authorized_change: false,
            },
            &clock,
            &redactor,
        )),
        "knowledge_change_authorization_required"
    );
}

#[test]
fn source_revision_change_and_age_expiry_mark_stale_and_stop_retrieval() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _) = open_fresh(dir.path());
    let redactor = Redactor::empty();
    let snap_r1 = snapshot("r1", "fn retry_handshake() { v1 }");
    orch.index_project_snapshot(&snap_r1, &clock, &redactor)
        .unwrap();
    let record = orch
        .save_knowledge_record(
            &experience_draft(
                PROJECT,
                "exp-source",
                "retry handshake source",
                "retry handshake source valid",
                Some(details(ExperienceOutcome::VerifiedSolution, None)),
                VerificationStatus::Verified,
                vec![source("src/lib.rs", "r1")],
                false,
            ),
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(record.verification, VerificationStatus::Verified);

    // Positive control: matching source revision and young age stay valid.
    let response = orch
        .search_project_knowledge(&search(PROJECT, NOW), &[])
        .unwrap();
    assert_eq!(response.hits.len(), 1);
    let decay = orch
        .apply_experience_decay(PROJECT, &clock, &redactor)
        .unwrap();
    assert!(decay.marked_stale.is_empty());
    assert!(decay.source_invalidated.is_empty());
    assert!(decay.age_expired.is_empty());
    assert_eq!(decay.unchanged, 1);
    assert_eq!(
        orch.get_knowledge_record(PROJECT, "exp-source")
            .unwrap()
            .verification,
        VerificationStatus::Verified
    );

    // Source revision change: retrieval skips it immediately, decay persists stale.
    let snap_r2 = snapshot("r2", "fn retry_handshake() { v2 }");
    orch.index_project_snapshot(&snap_r2, &clock, &redactor)
        .unwrap();
    let response = orch
        .search_project_knowledge(&search(PROJECT, NOW), &[])
        .unwrap();
    assert!(response.hits.is_empty());
    assert_eq!(response.skipped_stale_experience_count, 1);
    let decay = orch
        .apply_experience_decay(PROJECT, &clock, &redactor)
        .unwrap();
    assert_eq!(decay.marked_stale, vec!["exp-source".to_string()]);
    assert_eq!(decay.source_invalidated, vec!["exp-source".to_string()]);
    assert!(decay.age_expired.is_empty());
    assert_eq!(decay.unchanged, 0);
    let stale = orch.get_knowledge_record(PROJECT, "exp-source").unwrap();
    assert_eq!(stale.verification, VerificationStatus::Stale);
    assert_eq!(stale.revision, 2);
    assert!(orch.knowledge_flags(PROJECT).unwrap().iter().any(|flag| {
        flag.knowledge_id == "exp-source"
            && flag.flag == KnowledgeFlag::StaleFact
            && flag.detail == "verification_stale"
    }));
    assert_eq!(orch.list_knowledge_records(PROJECT, 16).unwrap().len(), 1);
    let response = orch
        .search_project_knowledge(&search(PROJECT, NOW), &[])
        .unwrap();
    assert!(response.hits.is_empty());
    assert_eq!(response.skipped_stale_experience_count, 1);

    // Age expiry at the injected clock with the current source revision.
    let fresh = KnowledgeRecordDraft {
        experience: Some(ExperienceDetails {
            outcome: ExperienceOutcome::FailedApproach,
            root_cause: None,
            max_age_seconds: 3_600,
        }),
        ..experience_draft(
            PROJECT,
            "exp-age",
            "retry handshake age",
            "retry handshake age valid",
            None,
            VerificationStatus::Verified,
            vec![source("src/lib.rs", "r2")],
            false,
        )
    };
    orch.save_knowledge_record(&fresh, &clock, &redactor)
        .unwrap();
    let before = orch
        .search_project_knowledge(&search(PROJECT, NOW + 3_599), &[])
        .unwrap();
    assert_eq!(before.hits.len(), 1);
    assert_eq!(before.hits[0].knowledge_id.as_deref(), Some("exp-age"));
    let at_expiry = orch
        .search_project_knowledge(&search(PROJECT, NOW + 3_600), &[])
        .unwrap();
    assert!(at_expiry.hits.is_empty());
    assert_eq!(at_expiry.skipped_stale_experience_count, 2);
    let later = FixedClock::new(NOW + 3_600);
    let decay = orch
        .apply_experience_decay(PROJECT, &later, &redactor)
        .unwrap();
    assert_eq!(decay.marked_stale, vec!["exp-age".to_string()]);
    assert!(decay.source_invalidated.is_empty());
    assert_eq!(decay.age_expired, vec!["exp-age".to_string()]);
    assert_eq!(
        orch.get_knowledge_record(PROJECT, "exp-age")
            .unwrap()
            .verification,
        VerificationStatus::Stale
    );
    // Decay is project-scoped and refuses the reserved global project id.
    assert_eq!(
        error_label(orch.apply_experience_decay("global", &clock, &redactor)),
        "knowledge_identity"
    );
}

#[test]
fn deletion_removes_experience_and_derived_retrieval_access() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::empty();
    let snap = snapshot("r1", "fn retry_handshake() {}");
    orch.index_project_snapshot(&snap, &clock, &redactor)
        .unwrap();
    let marker = "ephemeral-delete-marker";
    let saved: KnowledgeRecord = orch
        .save_knowledge_record(
            &experience_draft(
                PROJECT,
                "exp-delete",
                "retry handshake delete",
                &format!("retry handshake {marker}"),
                Some(details(ExperienceOutcome::VerifiedSolution, None)),
                VerificationStatus::Verified,
                vec![source("src/lib.rs", "r1")],
                true,
            ),
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(saved.user_authored);
    let response = orch
        .search_project_knowledge(&search(PROJECT, NOW), &[])
        .unwrap();
    assert_eq!(response.hits.len(), 1);
    assert_eq!(response.hits[0].knowledge_id.as_deref(), Some("exp-delete"));

    // Unauthorized deletion refuses and leaves retrieval access unchanged.
    assert_eq!(
        error_label(orch.delete_knowledge_record(
            PROJECT,
            "exp-delete",
            "owner",
            false,
            &clock,
            &redactor,
        )),
        "knowledge_delete_authorization_required"
    );
    let response = orch
        .search_project_knowledge(&search(PROJECT, NOW), &[])
        .unwrap();
    assert_eq!(response.hits.len(), 1);

    let deletion = orch
        .delete_knowledge_record(PROJECT, "exp-delete", "owner", true, &clock, &redactor)
        .unwrap();
    assert_eq!(deletion.knowledge_id, "exp-delete");
    assert_eq!(
        error_label(orch.get_knowledge_record(PROJECT, "exp-delete")),
        "knowledge_not_found"
    );
    assert!(orch.list_knowledge_records(PROJECT, 16).unwrap().is_empty());
    let response = orch
        .search_project_knowledge(&search(PROJECT, NOW), &[])
        .unwrap();
    assert!(response.hits.is_empty());
    assert_eq!(response.skipped_stale_experience_count, 0);
    assert_eq!(response.skipped_unverified_experience_count, 0);
    assert_eq!(
        count_query(&db_path, "SELECT COUNT(*) FROM knowledge_records"),
        0
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_deletion_log WHERE knowledge_id = 'exp-delete'"
        ),
        1
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM knowledge_records WHERE content LIKE '%ephemeral-delete-marker%'"
        ),
        0
    );
    assert_eq!(
        count_query(
            &db_path,
            "SELECT COUNT(*) FROM project_index_entries WHERE content LIKE '%ephemeral-delete-marker%'"
        ),
        0
    );
}

#[test]
fn schema_49_fails_closed_and_schema_50_upgrade_preserves_rows() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("upgrade.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    {
        let mut orch =
            Orchestrator::open(&db_path, &clock, &mut DeterministicRandom::new(19)).unwrap();
        orch.database_mut().migrate(&clock).unwrap();
        let fact = KnowledgeRecordDraft {
            knowledge_id: "legacy-fact",
            memory_kind: MemoryKind::Fact,
            experience: None,
            ..experience_draft(
                PROJECT,
                "legacy-fact",
                "legacy fact",
                "legacy fact content",
                None,
                VerificationStatus::Verified,
                vec![source("src/lib.rs", "r1")],
                false,
            )
        };
        orch.save_knowledge_record(&fact, &clock, &redactor)
            .unwrap();
    }
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute(
            "DELETE FROM schema_migrations WHERE version IN (50, 51)",
            [],
        )
        .unwrap();
        conn.execute("DROP TABLE telemetry_retention_schedules", [])
            .unwrap();
    }
    let mut orch =
        Orchestrator::from_database(impkeeper_storage::Database::open(&db_path).unwrap());
    assert_eq!(orch.database().schema_version().unwrap(), 49);
    assert_eq!(
        storage_label(orch.database().has_knowledge_schema()),
        KNOWLEDGE_SCHEMA_REASON
    );
    assert_eq!(
        error_label(orch.get_knowledge_record(PROJECT, "legacy-fact")),
        KNOWLEDGE_SCHEMA_REASON
    );
    let applied = orch.database_mut().migrate(&clock).unwrap();
    assert_eq!(applied.len(), 2);
    assert_eq!(applied[0].version, 50);
    assert_eq!(applied[0].name, "0050_knowledge_experience");
    assert!(orch.database().has_knowledge_schema().unwrap());
    let fact = orch.get_knowledge_record(PROJECT, "legacy-fact").unwrap();
    assert_eq!(fact.memory_kind, MemoryKind::Fact);
    assert_eq!(fact.title, "legacy fact");
    assert!(fact.experience.is_none());
}

#[test]
fn verification_redacts_title_content_and_evidence_and_enforces_evidence_bounds() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _) = open_fresh(dir.path());
    let redactor = Redactor::empty();
    let snap = snapshot("r1", "fn retry_handshake() {}");
    orch.index_project_snapshot(&snap, &clock, &redactor)
        .unwrap();

    // Evidence upper bound: 16 accepted on save, 17 refused with no row written.
    let sixteen: Vec<KnowledgeSource> = (0..16)
        .map(|index| source(&format!("src/f{index}.rs"), "r1"))
        .collect();
    let seventeen: Vec<KnowledgeSource> = (0..17)
        .map(|index| source(&format!("src/f{index}.rs"), "r1"))
        .collect();
    let saved = orch
        .save_knowledge_record(
            &experience_draft(
                PROJECT,
                "exp-bounds",
                "retry handshake bounds",
                "retry handshake bounds content",
                Some(details(ExperienceOutcome::VerifiedSolution, None)),
                VerificationStatus::Unverified,
                sixteen.clone(),
                false,
            ),
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(saved.sources.len(), 16);
    assert_eq!(
        error_label(orch.save_knowledge_record(
            &experience_draft(
                PROJECT,
                "exp-too-many",
                "retry handshake too many",
                "retry handshake too many content",
                Some(details(ExperienceOutcome::VerifiedSolution, None)),
                VerificationStatus::Unverified,
                seventeen.clone(),
                false,
            ),
            &clock,
            &redactor,
        )),
        "knowledge_input"
    );
    assert_eq!(orch.list_knowledge_records(PROJECT, 64).unwrap().len(), 1);

    // Verification accepts 16 evidence references and refuses 17 with no change.
    let verified = orch
        .resolve_experience_verification(
            &ExperienceVerification {
                project_id: PROJECT,
                knowledge_id: "exp-bounds",
                decision: "verify",
                evidence: sixteen.clone(),
                actor: "owner",
                authorized_change: true,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(verified.verification, VerificationStatus::Verified);
    assert_eq!(verified.sources, sixteen);
    assert_eq!(
        error_label(orch.resolve_experience_verification(
            &ExperienceVerification {
                project_id: PROJECT,
                knowledge_id: "exp-bounds",
                decision: "contradict",
                evidence: seventeen,
                actor: "owner",
                authorized_change: true,
            },
            &clock,
            &redactor,
        )),
        "knowledge_input"
    );
    let reread = orch.get_knowledge_record(PROJECT, "exp-bounds").unwrap();
    assert_eq!(reread.verification, VerificationStatus::Verified);
    assert_eq!(reread.sources, sixteen);
    assert_eq!(reread.revision, 2);

    // Verification may redact title, content and evidence and stores the redacted values.
    orch.save_knowledge_record(
        &experience_draft(
            PROJECT,
            "exp-redact",
            "retry handshake redact title",
            "retry handshake redact content",
            Some(details(ExperienceOutcome::FailedApproach, None)),
            VerificationStatus::Unverified,
            vec![source("src/lib.rs", "r1")],
            false,
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    let redacting = Redactor::new(["handshake"]).unwrap();
    let redacted = orch
        .resolve_experience_verification(
            &ExperienceVerification {
                project_id: PROJECT,
                knowledge_id: "exp-redact",
                decision: "verify",
                evidence: vec![source("src/retry-handshake.rs", "r2")],
                actor: "owner",
                authorized_change: true,
            },
            &clock,
            &redacting,
        )
        .unwrap();
    assert_eq!(redacted.verification, VerificationStatus::Verified);
    assert!(redacted.title.contains("[REDACTED]"));
    assert!(!redacted.title.contains("handshake"));
    assert!(redacted.content.contains("[REDACTED]"));
    assert!(!redacted.content.contains("handshake"));
    assert_eq!(redacted.sources.len(), 1);
    assert_eq!(redacted.sources[0].path, "src/retry-[REDACTED].rs");
    assert_eq!(redacted.sources[0].revision, "r2");
    assert_eq!(redacted.revision, 2);
    let stored = orch.get_knowledge_record(PROJECT, "exp-redact").unwrap();
    assert_eq!(stored.title, redacted.title);
    assert_eq!(stored.content, redacted.content);
    assert_eq!(stored.sources, redacted.sources);
}

#[test]
fn decay_prefers_source_invalidation_covers_absent_path_and_leaves_other_rows_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::empty();
    let snap_both = snapshot_files(
        "r1",
        &[
            ("src/lib.rs", "fn retry_handshake() { lib }"),
            ("src/extra.rs", "fn helper() {}"),
        ],
    );
    orch.index_project_snapshot(&snap_both, &clock, &redactor)
        .unwrap();

    let both = orch
        .save_knowledge_record(
            &experience_draft(
                PROJECT,
                "exp-both",
                "retry handshake both",
                "retry handshake both content",
                Some(details(ExperienceOutcome::VerifiedSolution, None)),
                VerificationStatus::Verified,
                vec![source("src/extra.rs", "r1")],
                false,
            ),
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(both.verification, VerificationStatus::Verified);
    orch.save_knowledge_record(
        &experience_draft(
            PROJECT,
            "exp-valid",
            "retry handshake valid",
            "retry handshake valid content",
            Some(ExperienceDetails {
                outcome: ExperienceOutcome::VerifiedSolution,
                root_cause: None,
                max_age_seconds: 7_200,
            }),
            VerificationStatus::Verified,
            vec![source("src/lib.rs", "r1")],
            false,
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    let fact = KnowledgeRecordDraft {
        knowledge_id: "fact-plain",
        memory_kind: MemoryKind::Fact,
        experience: None,
        ..experience_draft(
            PROJECT,
            "fact-plain",
            "plain unrelated",
            "plain unrelated fact",
            None,
            VerificationStatus::Verified,
            vec![source("src/lib.rs", "r1")],
            false,
        )
    };
    orch.save_knowledge_record(&fact, &clock, &redactor)
        .unwrap();
    orch.save_knowledge_record(
        &experience_draft(
            BETA,
            "exp-beta",
            "retry handshake beta",
            "retry handshake beta content",
            Some(ExperienceDetails {
                outcome: ExperienceOutcome::FailedApproach,
                root_cause: None,
                max_age_seconds: 10,
            }),
            VerificationStatus::Verified,
            vec![source("src/lib.rs", "r1")],
            false,
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    seed_promotion_request(&db_path, "exp-valid", "req-valid");
    let promoted = orch
        .resolve_global_promotion(
            &GlobalPromotionResolution {
                project_id: PROJECT,
                request_id: "req-valid",
                decision: "approve",
                approval_ref: Some("approval-valid"),
                authorized_change: true,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(promoted.global_record.is_some());
    // Global experience carries empty evidence and has no verification transition.
    for verification in [
        ExperienceVerification {
            project_id: "global",
            knowledge_id: "global-exp-valid",
            decision: "verify",
            evidence: vec![],
            actor: "owner",
            authorized_change: true,
        },
        ExperienceVerification {
            project_id: "global",
            knowledge_id: "global-exp-valid",
            decision: "contradict",
            evidence: vec![source("src/lib.rs", "r1")],
            actor: "owner",
            authorized_change: true,
        },
    ] {
        assert_eq!(
            error_label(orch.resolve_experience_verification(&verification, &clock, &redactor)),
            "knowledge_input"
        );
    }

    // Re-index without src/extra.rs: the referenced path is absent, not just revised.
    let snap_lib_only = snapshot_files("r1", &[("src/lib.rs", "fn retry_handshake() { lib }")]);
    orch.index_project_snapshot(&snap_lib_only, &clock, &redactor)
        .unwrap();

    // Retrieval skips source-invalid/expired experience before decay runs, including
    // an age-expired global experience once global memory is explicitly included.
    let response = orch
        .search_project_knowledge(&search(PROJECT, NOW + 3_600), &[])
        .unwrap();
    assert_eq!(response.hits.len(), 1);
    assert_eq!(response.hits[0].knowledge_id.as_deref(), Some("exp-valid"));
    assert_eq!(response.skipped_stale_experience_count, 1);
    let mut global_request = search(PROJECT, NOW + 3_600);
    global_request.include_global_memory = true;
    let with_global = orch.search_project_knowledge(&global_request, &[]).unwrap();
    let mut global_hits: Vec<String> = with_global
        .hits
        .iter()
        .filter_map(|hit| hit.knowledge_id.clone())
        .collect();
    global_hits.sort();
    assert_eq!(global_hits, vec!["exp-valid", "global-exp-valid"]);
    assert_eq!(with_global.skipped_stale_experience_count, 1);
    // A global experience has no source references and is excluded at age.
    let mut aged_global_request = search(PROJECT, NOW + 7_200);
    aged_global_request.include_global_memory = true;
    let aged_global = orch
        .search_project_knowledge(&aged_global_request, &[])
        .unwrap();
    assert!(aged_global.hits.is_empty());
    assert_eq!(aged_global.skipped_stale_experience_count, 3);

    let tables = [
        "events",
        "knowledge_records",
        "knowledge_deletion_log",
        "project_index_entries",
        "project_index_state",
        "knowledge_exclusions",
        "knowledge_preferences",
        "knowledge_promotion_requests",
        "knowledge_review_requests",
        "knowledge_retention_policies",
        "knowledge_boundary_settings",
        "knowledge_export_audit",
        "knowledge_index_telemetry",
        "knowledge_retrieval_telemetry",
    ];
    let before_counts: Vec<i64> = tables
        .iter()
        .map(|table| count_query(&db_path, &format!("SELECT COUNT(*) FROM {table}")))
        .collect();
    let before_valid = orch.get_knowledge_record(PROJECT, "exp-valid").unwrap();
    let before_fact = orch.get_knowledge_record(PROJECT, "fact-plain").unwrap();
    let before_beta = orch.get_knowledge_record(BETA, "exp-beta").unwrap();
    let before_global = orch
        .get_knowledge_record("global", "global-exp-valid")
        .unwrap();

    let later = FixedClock::new(NOW + 3_600);
    let decay = orch
        .apply_experience_decay(PROJECT, &later, &redactor)
        .unwrap();
    assert_eq!(decay.decayed_at, NOW + 3_600);
    // Both triggers apply to exp-both; source invalidation takes precedence.
    assert_eq!(decay.marked_stale, vec!["exp-both".to_string()]);
    assert_eq!(decay.source_invalidated, vec!["exp-both".to_string()]);
    assert!(decay.age_expired.is_empty());
    assert_eq!(decay.unchanged, 1);
    let stale = orch.get_knowledge_record(PROJECT, "exp-both").unwrap();
    assert_eq!(stale.verification, VerificationStatus::Stale);
    assert_eq!(stale.revision, 2);
    assert_eq!(stale.updated_at, NOW + 3_600);
    // Valid experience, other kinds, other projects and global stay untouched.
    assert_eq!(
        orch.get_knowledge_record(PROJECT, "exp-valid").unwrap(),
        before_valid
    );
    assert_eq!(
        orch.get_knowledge_record(PROJECT, "fact-plain").unwrap(),
        before_fact
    );
    assert_eq!(
        orch.get_knowledge_record(BETA, "exp-beta").unwrap(),
        before_beta
    );
    assert_eq!(
        orch.get_knowledge_record("global", "global-exp-valid")
            .unwrap(),
        before_global
    );
    // Decay writes no other row or event.
    let after_counts: Vec<i64> = tables
        .iter()
        .map(|table| count_query(&db_path, &format!("SELECT COUNT(*) FROM {table}")))
        .collect();
    assert_eq!(before_counts, after_counts);
}

#[test]
fn tampered_experience_columns_fail_closed_on_decode() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path());
    let redactor = Redactor::empty();
    let fact = KnowledgeRecordDraft {
        knowledge_id: "fact-plain",
        memory_kind: MemoryKind::Fact,
        experience: None,
        ..experience_draft(
            PROJECT,
            "fact-plain",
            "plain fact",
            "plain fact content",
            None,
            VerificationStatus::Verified,
            vec![source("src/lib.rs", "r1")],
            false,
        )
    };
    orch.save_knowledge_record(&fact, &clock, &redactor)
        .unwrap();
    let solution = orch
        .save_knowledge_record(
            &experience_draft(
                PROJECT,
                "exp-solution",
                "retry handshake solution",
                "retry handshake solution content",
                Some(details(ExperienceOutcome::VerifiedSolution, None)),
                VerificationStatus::Verified,
                vec![source("src/lib.rs", "r1")],
                false,
            ),
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(
        orch.get_knowledge_record(PROJECT, "fact-plain")
            .unwrap()
            .title,
        "plain fact"
    );
    assert_eq!(
        orch.get_knowledge_record(PROJECT, "exp-solution")
            .unwrap()
            .experience,
        solution.experience
    );

    let conn = Connection::open(&db_path).unwrap();
    // Experience columns on a non-experience kind fail closed.
    conn.execute(
        "UPDATE knowledge_records
         SET experience_outcome = 'verified_solution', experience_max_age_seconds = 3600
         WHERE project_id = ?1 AND knowledge_id = 'fact-plain'",
        params![PROJECT],
    )
    .unwrap();
    assert_eq!(
        error_label(orch.get_knowledge_record(PROJECT, "fact-plain")),
        "knowledge_stored"
    );
    assert_eq!(
        error_label(orch.list_knowledge_records(PROJECT, 64)),
        "knowledge_stored"
    );
    conn.execute(
        "UPDATE knowledge_records
         SET experience_outcome = NULL, experience_max_age_seconds = NULL
         WHERE project_id = ?1 AND knowledge_id = 'fact-plain'",
        params![PROJECT],
    )
    .unwrap();
    assert_eq!(
        orch.get_knowledge_record(PROJECT, "fact-plain")
            .unwrap()
            .title,
        "plain fact"
    );

    // A root-cause token paired with a non-root-cause outcome fails closed.
    conn.execute(
        "UPDATE knowledge_records SET experience_root_cause = 'tool'
         WHERE project_id = ?1 AND knowledge_id = 'exp-solution'",
        params![PROJECT],
    )
    .unwrap();
    assert_eq!(
        error_label(orch.get_knowledge_record(PROJECT, "exp-solution")),
        "knowledge_stored"
    );
    conn.execute(
        "UPDATE knowledge_records SET experience_root_cause = NULL
         WHERE project_id = ?1 AND knowledge_id = 'exp-solution'",
        params![PROJECT],
    )
    .unwrap();
    assert_eq!(
        orch.get_knowledge_record(PROJECT, "exp-solution")
            .unwrap()
            .experience,
        solution.experience
    );

    // A root-cause outcome without its cause fails closed.
    conn.execute(
        "UPDATE knowledge_records
         SET experience_outcome = 'root_cause', experience_root_cause = NULL
         WHERE project_id = ?1 AND knowledge_id = 'exp-solution'",
        params![PROJECT],
    )
    .unwrap();
    assert_eq!(
        error_label(orch.get_knowledge_record(PROJECT, "exp-solution")),
        "knowledge_stored"
    );
}
