use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_extensions::approval::{
    ExtensionApprovalBinding, activation_approval_binding, review_approval_binding,
};
use impkeeper_extensions::{InstallScope, parse_package_snapshot};
use impkeeper_knowledge::{
    KnowledgeLayer, KnowledgeOrigin, MemoryKind, ProjectFile, ProjectSnapshot, RetentionClass,
    RetrievalKind, SearchRequest, SearchScope, Sensitivity, VerificationStatus,
};
use impkeeper_orchestrator::{
    ActivationState, Availability, CatalogFilter, ExtensionActivationRequest, ExtensionAuthority,
    ExtensionInstallRequest, ExtensionKey, ExtensionReviewRequest, ExtensionScopeChange,
    InstallTarget, KnowledgeRecordDraft, KnowledgeReviewResolution, Orchestrator,
    OrchestratorError, ScopeContext, ScopeKind, ScopeRef, extension_approval_scope,
};
use impkeeper_security::approvals::{ApprovalStore, OwnerProof, reject_model_authority};
use impkeeper_storage::{
    ExtensionAdvisoryRequest, ExtensionAdvisoryScope, KNOWLEDGE_SCHEMA_REASON,
};
use rusqlite::Connection;
use serde_json::Value;

const ALPHA: &str = "project-alpha";
const BETA: &str = "project-beta";
const NOW: i64 = 1_800_000_000;
const EXT_CANARY: &str = "ALPHA-EXT-CANARY-0001";
const RECORD_CANARY: &str = "fixture-knowledge-canary-d2";
const BETA_RECORD_CANARY: &str = "fixture-beta-canary-d2";
const QUARANTINED_CANARY: &str = "fixture-quarantined-canary-d2";
const SKILL_ALPHA: &str = include_str!("../../../fixtures/extensions/skill_alpha.json");
const REVOCATION_ALPHA: &str = include_str!("../../../fixtures/extensions/revocation_alpha.json");

struct ChangingRedactor;

impl PayloadRedactor for ChangingRedactor {
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Ok(Value::String("changed".to_string()))
    }
}

fn open_fresh(dir: &Path, name: &str) -> (Orchestrator, FixedClock, PathBuf) {
    let db_path = dir.join(name);
    let clock = FixedClock::new(NOW);
    let mut orch =
        Orchestrator::open(&db_path, &clock, &mut DeterministicRandom::new(23)).expect("open");
    orch.database_mut().migrate(&clock).expect("migrate");
    (orch, clock, db_path)
}

fn extension_approvals() -> &'static ApprovalStore {
    static STORE: OnceLock<ApprovalStore> = OnceLock::new();
    STORE.get_or_init(|| ApprovalStore::new(Box::new(FixedClock::new(NOW))))
}

fn approved_extension_approval(binding: &ExtensionApprovalBinding) -> String {
    let store = extension_approvals();
    let scope = extension_approval_scope(binding);
    let id = store.submit(scope.clone(), None, false).expect("submit");
    let principal = reject_model_authority("owner").expect("owner");
    let proof = OwnerProof::from_authenticated_session(&principal, "test-session", NOW);
    store
        .approve(&id, &scope, "owner", Some(&proof))
        .expect("approve");
    id
}

fn extension_authority() -> ExtensionAuthority<'static> {
    ExtensionAuthority::new(extension_approvals())
}

fn error_label<T>(result: Result<T, OrchestratorError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected refusal"),
        Err(error) => error.label(),
    }
}

fn snap(text: &str) -> impkeeper_orchestrator::PackageSnapshot {
    parse_package_snapshot(text).expect("fixture snapshot")
}

fn project_key(extension_id: &'static str, version: &'static str) -> ExtensionKey<'static> {
    ExtensionKey {
        scope: InstallScope::Project,
        extension_id,
        version,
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
    title: &'a str,
    content: &'a str,
) -> KnowledgeRecordDraft<'a> {
    KnowledgeRecordDraft {
        project_id,
        knowledge_id,
        layer: KnowledgeLayer::ProjectKnowledge,
        scope_id: "project:scope",
        origin: KnowledgeOrigin::Explicit,
        memory_kind: MemoryKind::Fact,
        title,
        content,
        verification: VerificationStatus::Verified,
        confidence_percent: 90,
        sensitivity: Sensitivity::Internal,
        retention: RetentionClass::Project,
        sources: vec![],
        experience: None,
        user_authored: true,
        expires_at: None,
        authorized_change: false,
    }
}

fn snapshot(project: &str) -> ProjectSnapshot {
    ProjectSnapshot {
        project_id: project.to_string(),
        branch: "main".to_string(),
        worktree: "main".to_string(),
        revision: "r1".to_string(),
        files: vec![ProjectFile {
            path: "src/lib.rs".to_string(),
            language: "rust".to_string(),
            content: "fn retry_handshake() {}\n".to_string(),
            revision: "r1".to_string(),
        }],
        pending_edits: vec![],
        explicit_exclusions: vec![],
    }
}

fn install_project(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    project: &str,
    snapshot: &impkeeper_orchestrator::PackageSnapshot,
) {
    orch.install_extension_package(
        &ExtensionInstallRequest {
            target: InstallTarget::Project(project),
            snapshot,
            actor: "owner",
        },
        clock,
        &Redactor::empty(),
    )
    .expect("install");
}

fn review(orch: &mut Orchestrator, clock: &FixedClock, project: &str, key: ExtensionKey<'_>) {
    let digest = orch
        .get_extension_install(project, &key)
        .expect("install visible")
        .permission_digest;
    let approval_ref = approved_extension_approval(&review_approval_binding(
        project,
        key.extension_id,
        key.version,
        key.scope.as_str(),
        &digest,
    ));
    orch.review_extension_permissions(
        &ExtensionReviewRequest {
            project_id: project,
            key,
            permission_digest: &digest,
            approval_ref: &approval_ref,
            actor: "owner",
        },
        &extension_authority(),
        clock,
        &Redactor::empty(),
    )
    .expect("review");
}

fn activate_at(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    project: &str,
    key: ExtensionKey<'_>,
    scope: ScopeRef,
) -> Result<impkeeper_orchestrator::ExtensionActivationRecord, OrchestratorError> {
    let digest = orch
        .get_extension_install(project, &key)
        .map(|record| record.permission_digest)
        .unwrap_or_default();
    let approval_ref = approved_extension_approval(&activation_approval_binding(
        project,
        key.extension_id,
        key.version,
        key.scope.as_str(),
        scope.kind.as_str(),
        &scope.id,
        &digest,
    ));
    orch.activate_extension(
        &ExtensionActivationRequest {
            project_id: project,
            key,
            scope,
            approval_ref: Some(&approval_ref),
            actor: "owner",
        },
        &extension_authority(),
        clock,
        &Redactor::empty(),
    )
}

fn change<'a>(
    project: &'a str,
    key: ExtensionKey<'a>,
    scope: ScopeRef,
) -> ExtensionScopeChange<'a> {
    ExtensionScopeChange {
        project_id: project,
        key,
        scope,
        actor: "owner",
    }
}

fn skill_ready(orch: &mut Orchestrator, clock: &FixedClock, project: &str) {
    install_project(orch, clock, project, &snap(SKILL_ALPHA));
    review(orch, clock, project, project_key("alpha-review", "1.0.0"));
}

fn audit_count(orch: &Orchestrator, project: &str) -> usize {
    orch.list_extension_audit(project, 0, 256).unwrap().len()
}

#[test]
fn extension_content_loads_only_for_an_active_scope_after_scoped_retrieval() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db_path) = open_fresh(dir.path(), "activation.sqlite");
    let redactor = Redactor::empty();
    let request = request(ALPHA, "retry handshake");
    let context = ScopeContext::project(ALPHA);
    let key = project_key("alpha-review", "1.0.0");
    orch.save_knowledge_record(
        &draft(
            ALPHA,
            "retry-policy",
            "Retry policy",
            &format!("retry handshake guidance {RECORD_CANARY}"),
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    skill_ready(&mut orch, &clock, ALPHA);

    // Installed and reviewed but not active: knowledge is returned, extension content is not.
    let inactive = orch
        .search_project_knowledge_with_activated_extension(
            &request,
            &[],
            &context,
            &key,
            "agent-runner",
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(inactive.retrieval.hits.len(), 1);
    assert!(inactive.retrieval.hits[0].excerpt.contains(RECORD_CANARY));
    assert!(inactive.extension.is_none());
    assert_eq!(inactive.withheld_reason, Some("extension_not_active"));
    assert!(!format!("{inactive:?}").contains(EXT_CANARY));
    assert_eq!(
        orch.list_extension_catalog(&context, &CatalogFilter::default())
            .unwrap()[0]
            .availability,
        Availability::Inactive
    );
    let audit = orch.list_extension_audit(ALPHA, 0, 64).unwrap();
    assert!(
        audit
            .iter()
            .any(|row| row.decision == "refusal" && row.reason == "extension_not_active")
    );
    assert!(!format!("{audit:?}").contains(EXT_CANARY));

    // Active project scope: the same retrieval plus the extension instructions.
    activate_at(&mut orch, &clock, ALPHA, key, ScopeRef::project(ALPHA)).unwrap();
    let active = orch
        .search_project_knowledge_with_activated_extension(
            &request,
            &[],
            &context,
            &key,
            "agent-runner",
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(active.retrieval.hits.len(), 1);
    assert!(active.retrieval.hits[0].excerpt.contains(RECORD_CANARY));
    let loaded = active.extension.expect("active extension content");
    assert!(loaded.instructions.contains(EXT_CANARY));
    assert_eq!(active.withheld_reason, None);
    let audit = orch.list_extension_audit(ALPHA, 0, 64).unwrap();
    assert!(
        audit
            .iter()
            .any(|row| row.decision == "load" && row.reason == "ok")
    );
    assert!(!format!("{audit:?}").contains(EXT_CANARY));
}

#[test]
fn quarantine_review_and_index_rebuild_keep_exclusions_and_never_index_extension_body() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path(), "quarantine-rebuild.sqlite");
    let redactor = Redactor::empty();
    let key = project_key("alpha-review", "1.0.0");
    skill_ready(&mut orch, &clock, ALPHA);
    activate_at(&mut orch, &clock, ALPHA, key, ScopeRef::project(ALPHA)).unwrap();
    orch.save_knowledge_record(
        &draft(
            ALPHA,
            "retry-policy",
            "Retry policy",
            &format!("retry handshake guidance {RECORD_CANARY}"),
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    let raw = Connection::open(&db_path).unwrap();
    raw.execute(
        "INSERT INTO knowledge_records
            (project_id, knowledge_id, layer, scope_id, origin, title, content,
             verification, confidence_percent, sensitivity, retention, revision,
             sources, user_authored, created_at, updated_at, expires_at, memory_kind)
         VALUES (?1, 'misplaced', 'global_memory', 'scope-1', 'explicit',
                 'Misplaced', ?2, 'verified', 90, 'internal',
                 'persistent', 1, '[]', 1, 100, 100, NULL, 'fact')",
        rusqlite::params![ALPHA, format!("retry handshake {QUARANTINED_CANARY}")],
    )
    .unwrap();
    drop(raw);
    let review_row = orch
        .request_knowledge_review(ALPHA, "misplaced", &clock)
        .unwrap();
    assert_eq!(review_row.reason, "misplaced_project_data");
    orch.resolve_knowledge_review(
        &KnowledgeReviewResolution {
            project_id: ALPHA,
            review_id: "misplaced",
            decision: "confirmed_misplaced",
            actor: "owner",
            authorized: false,
        },
        &clock,
        &redactor,
    )
    .unwrap();

    orch.index_project_snapshot(&snapshot(ALPHA), &clock, &redactor)
        .unwrap();
    let rebuilt = orch
        .rebuild_project_index(&snapshot(ALPHA), &clock, &redactor)
        .unwrap();
    assert_eq!(rebuilt.knowledge_records_preserved, 2);
    let result = orch
        .search_project_knowledge_with_activated_extension(
            &request(ALPHA, "retry handshake"),
            &[],
            &ScopeContext::project(ALPHA),
            &key,
            "agent-runner",
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(result.retrieval.quarantined_count, 1);
    assert!(
        result
            .retrieval
            .hits
            .iter()
            .all(|hit| hit.knowledge_id.as_deref() != Some("misplaced"))
    );
    assert!(!format!("{:?}", result.retrieval).contains(QUARANTINED_CANARY));
    assert!(
        result
            .retrieval
            .hits
            .iter()
            .any(|hit| hit.excerpt.contains(RECORD_CANARY))
    );
    assert!(
        result
            .extension
            .as_ref()
            .expect("active extension")
            .instructions
            .contains(EXT_CANARY)
    );
    assert_eq!(orch.list_quarantined_knowledge(ALPHA, 64).unwrap().len(), 1);
    let raw = Connection::open(&db_path).unwrap();
    let indexed_extension_body: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM project_index_entries
             WHERE content LIKE '%' || ?1 || '%'",
            [EXT_CANARY],
            |row| row.get(0),
        )
        .unwrap();
    let indexed_quarantined: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM project_index_entries
             WHERE content LIKE '%' || ?1 || '%'",
            [QUARANTINED_CANARY],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(indexed_extension_body, 0);
    assert_eq!(indexed_quarantined, 0);
    // Project beta has no record from alpha's rebuild or scope.
    let beta = orch
        .search_project_knowledge(&request(BETA, "retry handshake"), &[])
        .unwrap();
    assert!(beta.hits.is_empty());
    assert!(!format!("{beta:?}").contains(EXT_CANARY));
    assert!(!format!("{beta:?}").contains(RECORD_CANARY));
}

#[test]
fn revoked_scope_and_advisory_revocation_return_zero_extension_content() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db_path) = open_fresh(dir.path(), "revoked-scope.sqlite");
    let redactor = Redactor::empty();
    let key = project_key("alpha-review", "1.0.0");
    let request = request(ALPHA, "retry handshake");
    orch.save_knowledge_record(
        &draft(
            ALPHA,
            "retry-policy",
            "Retry policy",
            &format!("retry handshake guidance {RECORD_CANARY}"),
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    skill_ready(&mut orch, &clock, ALPHA);
    let agent_ctx = ScopeContext::project(ALPHA).with_agent("agent-1");
    activate_at(
        &mut orch,
        &clock,
        ALPHA,
        key,
        ScopeRef::new(ScopeKind::Agent, "agent-1"),
    )
    .unwrap();

    // Positive control: the narrower active scope loads content.
    let active = orch
        .search_project_knowledge_with_activated_extension(
            &request,
            &[],
            &agent_ctx,
            &key,
            "agent-runner",
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(
        active
            .extension
            .as_ref()
            .expect("agent-scoped extension")
            .instructions
            .contains(EXT_CANARY)
    );

    // A revoked broader scope beats the narrower active scope: zero content.
    orch.revoke_extension(
        &change(ALPHA, key, ScopeRef::project(ALPHA)),
        &clock,
        &redactor,
    )
    .unwrap();
    let denied = orch
        .search_project_knowledge_with_activated_extension(
            &request,
            &[],
            &agent_ctx,
            &key,
            "agent-runner",
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(denied.retrieval.hits.len(), 1);
    assert!(denied.extension.is_none());
    assert_eq!(denied.withheld_reason, Some("extension_not_active"));
    assert!(!format!("{denied:?}").contains(EXT_CANARY));
    assert_eq!(
        orch.list_extension_catalog(&agent_ctx, &CatalogFilter::default())
            .unwrap()[0]
            .availability,
        Availability::Denied
    );
    assert_eq!(
        error_label(activate_at(
            &mut orch,
            &clock,
            ALPHA,
            key,
            ScopeRef::new(ScopeKind::Task, "task-1")
        )),
        "extension_scope_restricted"
    );

    // Advisory revocation (quarantine) also withholds an active extension body.
    let (mut revoked, revoked_clock, revoked_path) =
        open_fresh(dir.path(), "advisory-revocation.sqlite");
    let revoked_key = project_key("alpha-review", "1.0.0");
    skill_ready(&mut revoked, &revoked_clock, ALPHA);
    activate_at(
        &mut revoked,
        &revoked_clock,
        ALPHA,
        revoked_key,
        ScopeRef::project(ALPHA),
    )
    .unwrap();
    let positive = revoked
        .search_project_knowledge_with_activated_extension(
            &request,
            &[],
            &ScopeContext::project(ALPHA),
            &revoked_key,
            "agent-runner",
            &revoked_clock,
            &redactor,
        )
        .unwrap();
    assert!(positive.extension.is_some());
    revoked
        .record_extension_advisory(
            &ExtensionAdvisoryRequest {
                scope: ExtensionAdvisoryScope::Project(ALPHA),
                definition_json: REVOCATION_ALPHA,
                actor: "owner",
            },
            &revoked_clock,
            &redactor,
        )
        .unwrap();
    let quarantined = revoked
        .search_project_knowledge_with_activated_extension(
            &request,
            &[],
            &ScopeContext::project(ALPHA),
            &revoked_key,
            "agent-runner",
            &revoked_clock,
            &redactor,
        )
        .unwrap();
    assert!(quarantined.extension.is_none());
    assert_eq!(quarantined.withheld_reason, Some("extension_not_active"));
    assert!(!format!("{quarantined:?}").contains(EXT_CANARY));
    assert_eq!(
        revoked
            .list_extension_activations(ALPHA, 64)
            .unwrap()
            .first()
            .map(|row| row.state),
        Some(ActivationState::Active)
    );
    assert!(db_contains(&revoked_path, EXT_CANARY));
}

#[test]
fn cross_project_canaries_never_reach_beta_output_or_beta_database() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path(), "cross-project.sqlite");
    let redactor = Redactor::empty();
    let key = project_key("alpha-review", "1.0.0");
    skill_ready(&mut orch, &clock, ALPHA);
    activate_at(&mut orch, &clock, ALPHA, key, ScopeRef::project(ALPHA)).unwrap();
    orch.save_knowledge_record(
        &draft(
            ALPHA,
            "alpha-record",
            "Alpha retry",
            &format!("retry handshake alpha {RECORD_CANARY}"),
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    orch.save_knowledge_record(
        &draft(
            BETA,
            "beta-record",
            "Beta retry",
            &format!("retry handshake beta {BETA_RECORD_CANARY}"),
        ),
        &clock,
        &redactor,
    )
    .unwrap();

    // Positive control in project alpha: both canaries appear in alpha's output.
    let alpha = orch
        .search_project_knowledge_with_activated_extension(
            &request(ALPHA, "retry handshake"),
            &[],
            &ScopeContext::project(ALPHA),
            &key,
            "agent-runner",
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(
        alpha
            .retrieval
            .hits
            .iter()
            .any(|hit| hit.excerpt.contains(RECORD_CANARY))
    );
    assert!(
        alpha
            .extension
            .as_ref()
            .expect("alpha extension")
            .instructions
            .contains(EXT_CANARY)
    );

    // Project beta sees only its own knowledge and cannot address alpha's install.
    let beta = orch
        .search_project_knowledge(&request(BETA, "retry handshake"), &[])
        .unwrap();
    assert_eq!(beta.hits.len(), 1);
    assert!(beta.hits[0].excerpt.contains(BETA_RECORD_CANARY));
    let beta_rendered = format!("{beta:?}");
    assert!(!beta_rendered.contains(RECORD_CANARY));
    assert!(!beta_rendered.contains(EXT_CANARY));
    assert_eq!(
        error_label(orch.search_project_knowledge_with_activated_extension(
            &request(BETA, "retry handshake"),
            &[],
            &ScopeContext::project(BETA),
            &key,
            "agent-runner",
            &clock,
            &redactor,
        )),
        "extension_not_found"
    );
    // The install-visibility pre-check runs before any body handling: a
    // changing redactor never turns the foreign key into `extension_redaction`.
    assert_eq!(
        error_label(orch.search_project_knowledge_with_activated_extension(
            &request(BETA, "retry handshake"),
            &[],
            &ScopeContext::project(BETA),
            &key,
            "agent-runner",
            &clock,
            &ChangingRedactor,
        )),
        "extension_not_found"
    );
    let beta_rendered = format!("{:?}", orch.list_extension_installs(BETA, 64).unwrap());
    assert!(!beta_rendered.contains(EXT_CANARY));
    // Derive a beta-only view from the shared database: copy it, remove project
    // alpha's rows and vacuum. The copy carries alpha's canaries before removal
    // (positive control on the same file) and none afterwards, while beta's own
    // record stays present.
    let beta_view_path = dir.path().join("beta-view.sqlite");
    Connection::open(&db_path)
        .unwrap()
        .execute(
            "VACUUM INTO ?1",
            [beta_view_path.to_string_lossy().as_ref()],
        )
        .unwrap();
    assert!(db_contains(&beta_view_path, EXT_CANARY));
    assert!(db_contains(&beta_view_path, RECORD_CANARY));
    let view = Connection::open(&beta_view_path).unwrap();
    for statement in [
        "DELETE FROM knowledge_records WHERE project_id = 'project-alpha'",
        "DELETE FROM knowledge_review_requests WHERE project_id = 'project-alpha'",
        "DELETE FROM extension_audit WHERE project_id = 'project-alpha'",
        "DELETE FROM extension_activations WHERE project_id = 'project-alpha'",
        "DELETE FROM extension_reviews WHERE project_id = 'project-alpha'",
        "DELETE FROM extension_files WHERE install_seq IN \
         (SELECT install_seq FROM extension_installs WHERE project_id = 'project-alpha')",
        "DELETE FROM extension_installs WHERE project_id = 'project-alpha'",
    ] {
        view.execute_batch(statement).unwrap();
    }
    view.execute_batch("VACUUM").unwrap();
    drop(view);
    assert!(!db_contains(&beta_view_path, EXT_CANARY));
    assert!(!db_contains(&beta_view_path, RECORD_CANARY));
    assert!(db_contains(&beta_view_path, BETA_RECORD_CANARY));
    assert!(db_contains(&db_path, EXT_CANARY));
    assert!(db_contains(&db_path, RECORD_CANARY));
}

#[test]
fn fail_closed_refusals_return_no_partial_content_or_load_audit() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path(), "refusals.sqlite");
    let redactor = Redactor::empty();
    let key = project_key("alpha-review", "1.0.0");
    skill_ready(&mut orch, &clock, ALPHA);
    activate_at(&mut orch, &clock, ALPHA, key, ScopeRef::project(ALPHA)).unwrap();
    orch.save_knowledge_record(
        &draft(
            ALPHA,
            "alpha-record",
            "Alpha retry",
            &format!("retry handshake {RECORD_CANARY}"),
        ),
        &clock,
        &redactor,
    )
    .unwrap();
    let before_audit = audit_count(&orch, ALPHA);

    // Scope agreement: context project or task must match the search scope.
    assert_eq!(
        error_label(orch.search_project_knowledge_with_activated_extension(
            &request(ALPHA, "retry handshake"),
            &[],
            &ScopeContext::project(BETA),
            &key,
            "agent-runner",
            &clock,
            &redactor,
        )),
        "extension_scope_invalid"
    );
    let mut task_request = request(ALPHA, "retry handshake");
    task_request.scope.task_id = Some("task-1".to_string());
    assert_eq!(
        error_label(orch.search_project_knowledge_with_activated_extension(
            &task_request,
            &[],
            &ScopeContext::project(ALPHA),
            &key,
            "agent-runner",
            &clock,
            &redactor,
        )),
        "extension_scope_invalid"
    );
    let task_context = ScopeContext::project(ALPHA).with_task("task-1");
    let task_ok = orch
        .search_project_knowledge_with_activated_extension(
            &task_request,
            &[],
            &task_context,
            &key,
            "agent-runner",
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(task_ok.extension.is_some());
    let after_task_audit = audit_count(&orch, ALPHA);

    // Identity validation before extension loading.
    let bad_project = request("bad project!", "retry handshake");
    assert_eq!(
        error_label(orch.search_project_knowledge_with_activated_extension(
            &bad_project,
            &[],
            &ScopeContext::project(BETA),
            &key,
            "agent-runner",
            &clock,
            &redactor,
        )),
        "knowledge_identity"
    );
    assert_eq!(
        error_label(orch.search_project_knowledge_with_activated_extension(
            &request(ALPHA, "retry handshake"),
            &[],
            &ScopeContext::project(ALPHA),
            &key,
            "bad actor!",
            &clock,
            &redactor,
        )),
        "extension_identity"
    );
    // Fail-closed redaction refuses without writing a load audit row.
    assert_eq!(
        error_label(orch.search_project_knowledge_with_activated_extension(
            &request(ALPHA, "retry handshake"),
            &[],
            &ScopeContext::project(ALPHA),
            &key,
            "agent-runner",
            &clock,
            &ChangingRedactor,
        )),
        "extension_redaction"
    );
    assert_eq!(audit_count(&orch, ALPHA), after_task_audit);
    assert!(before_audit < after_task_audit);
    let audit = orch.list_extension_audit(ALPHA, 0, 64).unwrap();
    assert!(!format!("{audit:?}").contains(EXT_CANARY));
    assert!(!format!("{audit:?}").contains(RECORD_CANARY));

    // Knowledge schema refusal runs before any extension content load.
    let (mut broken, broken_clock, broken_path) = open_fresh(dir.path(), "broken-schema.sqlite");
    skill_ready(&mut broken, &broken_clock, ALPHA);
    activate_at(
        &mut broken,
        &broken_clock,
        ALPHA,
        key,
        ScopeRef::project(ALPHA),
    )
    .unwrap();
    let raw = Connection::open(&broken_path).unwrap();
    raw.execute_batch("ALTER TABLE knowledge_records RENAME TO broken_knowledge_records;")
        .unwrap();
    drop(raw);
    assert_eq!(
        error_label(broken.search_project_knowledge_with_activated_extension(
            &request(ALPHA, "retry handshake"),
            &[],
            &ScopeContext::project(ALPHA),
            &key,
            "agent-runner",
            &broken_clock,
            &redactor,
        )),
        KNOWLEDGE_SCHEMA_REASON
    );
    let broken_audit = broken.list_extension_audit(ALPHA, 0, 64).unwrap();
    assert!(broken_audit.iter().all(|row| row.decision != "load"));
    assert!(!format!("{broken_audit:?}").contains(EXT_CANARY));
    assert!(db_contains(&db_path, EXT_CANARY));
}
