use std::collections::BTreeSet;

use impkeeper_knowledge::{
    ExclusionReason, FixtureSemanticScorer, IndexEntryKind, InvalidationReason, KnowledgeLayer,
    KnowledgeOrigin, KnowledgeRecord, KnowledgeSource, MEMORY_KIND_ORDER, MemoryKind,
    MetadataFilter, PreferenceAction, PreferenceSignal, ProjectSnapshot, RETRIEVAL_KIND_ORDER,
    RetrievalKind, SearchRequest, SearchScope, Sensitivity, VerificationStatus,
    build_project_index, check_knowledge_change_authorized, compute_invalidation,
    detect_knowledge_flags, detect_preference, evaluate_global_promotion, exclusion_reason,
    extract_imports, extract_symbols, parse_project_snapshot, preference_target, search_knowledge,
    search_knowledge_with_scorer, symbol_impact, validate_knowledge_record,
    validate_project_snapshot,
};

const ALPHA_SOURCE: &str = include_str!("../../../fixtures/knowledge/project_alpha.json");
const BETA_SOURCE: &str = include_str!("../../../fixtures/knowledge/project_beta.json");
const ALPHA_NEXT_SOURCE: &str = include_str!("../../../fixtures/knowledge/project_alpha_next.json");
const ALPHA_WORKTREE_SOURCE: &str =
    include_str!("../../../fixtures/knowledge/project_alpha_worktree.json");
const CANARY: &str = "fixture-knowledge-canary-wp08";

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

fn snapshot(files: &[(&str, &str, &str)], pending: &[&str]) -> ProjectSnapshot {
    ProjectSnapshot {
        project_id: "project-x".to_string(),
        branch: "main".to_string(),
        worktree: "main".to_string(),
        revision: "rev-1".to_string(),
        files: files
            .iter()
            .map(
                |(path, language, content)| impkeeper_knowledge::ProjectFile {
                    path: (*path).to_string(),
                    language: (*language).to_string(),
                    content: (*content).to_string(),
                    revision: "r1".to_string(),
                },
            )
            .collect(),
        pending_edits: pending.iter().map(|path| (*path).to_string()).collect(),
        explicit_exclusions: vec![],
    }
}

fn search_request(project_id: &str, query: &str) -> SearchRequest {
    SearchRequest {
        scope: SearchScope {
            project_id: project_id.to_string(),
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
        ],
        max_results: 8,
        token_budget: 4_096,
        metadata: MetadataFilter::default(),
        recent_change_paths: vec![],
        semantic_enabled: false,
        include_global_memory: false,
        authorized_sensitive: false,
        now_unix_seconds: 1_000,
    }
}

fn record(project: &str, id: &str, title: &str, content: &str) -> KnowledgeRecord {
    KnowledgeRecord {
        project_id: project.to_string(),
        knowledge_id: id.to_string(),
        layer: KnowledgeLayer::ProjectKnowledge,
        scope_id: format!("project:{project}"),
        origin: KnowledgeOrigin::Explicit,
        memory_kind: impkeeper_knowledge::MemoryKind::Fact,
        title: title.to_string(),
        content: content.to_string(),
        verification: VerificationStatus::Verified,
        confidence_percent: 90,
        sensitivity: Sensitivity::Internal,
        retention: impkeeper_knowledge::RetentionClass::Project,
        revision: 1,
        sources: vec![KnowledgeSource {
            path: "src/lib.rs".to_string(),
            revision: "a1".to_string(),
        }],
        experience: None,
        user_authored: true,
        created_at: 100,
        updated_at: 100,
        expires_at: None,
    }
}

#[test]
fn embedded_fixtures_parse_and_exclusions_cover_defaults() {
    let alpha = alpha();
    let beta = beta();
    let next = alpha_next();
    validate_project_snapshot(&alpha).expect("alpha valid");
    validate_project_snapshot(&beta).expect("beta valid");
    validate_project_snapshot(&next).expect("next valid");
    let build = build_project_index(&alpha).expect("alpha index");
    let reasons: BTreeSet<ExclusionReason> = build
        .exclusions
        .iter()
        .map(|exclusion| exclusion.reason)
        .collect();
    for reason in [
        ExclusionReason::Generated,
        ExclusionReason::Dependency,
        ExclusionReason::Cache,
        ExclusionReason::Sensitive,
        ExclusionReason::Explicit,
    ] {
        assert!(reasons.contains(&reason), "missing exclusion {reason:?}");
    }
    assert!(
        build
            .exclusions
            .iter()
            .any(|exclusion| exclusion.path == "secrets/credentials.txt"
                && exclusion.reason == ExclusionReason::Sensitive)
    );
    let serialized = serde_json::to_string(&build).expect("serialize build");
    assert!(!serialized.contains(CANARY));
    assert!(ALPHA_SOURCE.contains(CANARY));
    assert!(!serialized.contains("generated by fixture tool"));
    assert!(!serialized.contains("cached build output"));
    assert!(
        build
            .entries
            .iter()
            .any(|entry| entry.path == "src/lib.rs" && entry.kind == IndexEntryKind::File)
    );
    assert_eq!(
        exclusion_reason(".env", &[]),
        Some(ExclusionReason::Sensitive)
    );
    assert_eq!(
        exclusion_reason("target/debug/app", &[]),
        Some(ExclusionReason::Cache)
    );
    assert_eq!(
        exclusion_reason("vendor/crate/lib.rs", &[]),
        Some(ExclusionReason::Dependency)
    );
    assert_eq!(
        exclusion_reason("src/schema.generated.rs", &[]),
        Some(ExclusionReason::Generated)
    );
    assert_eq!(
        exclusion_reason("docs/drafts/plan.md", &["docs/drafts/".to_string()]),
        Some(ExclusionReason::Explicit)
    );
    assert_eq!(exclusion_reason("src/lib.rs", &[]), None);
}

#[test]
fn snapshot_validation_fails_closed() {
    let mut bad = snapshot(&[("src/lib.rs", "rust", "pub fn ok() {}")], &[]);
    bad.files[0].path = "../escape.rs".to_string();
    assert_eq!(
        validate_project_snapshot(&bad).unwrap_err().label(),
        "knowledge_input"
    );
    let mut bad = snapshot(&[("src/lib.rs", "rust", "pub fn ok() {}")], &[]);
    bad.files.push(impkeeper_knowledge::ProjectFile {
        path: "src/lib.rs".to_string(),
        language: "rust".to_string(),
        content: "pub fn dup() {}".to_string(),
        revision: "r2".to_string(),
    });
    assert_eq!(
        validate_project_snapshot(&bad).unwrap_err().label(),
        "knowledge_input"
    );
    let mut bad = snapshot(&[("src/lib.rs", "rust", "pub fn ok() {}\0")], &[]);
    assert_eq!(
        validate_project_snapshot(&bad).unwrap_err().label(),
        "knowledge_input"
    );
    bad.files[0].content = "pub fn ok() {}".to_string();
    bad.branch = "bad branch!".to_string();
    assert_eq!(
        validate_project_snapshot(&bad).unwrap_err().label(),
        "knowledge_input"
    );
    let unknown = BETA_SOURCE.replace("\"project_id\"", "\"unexpected\": true, \"project_id\"");
    assert_eq!(
        parse_project_snapshot(&unknown).unwrap_err().label(),
        "knowledge_input"
    );
}

#[test]
fn symbol_extraction_and_conservative_unknown() {
    let rust = "use crate::x::Y;\npub fn resolve_report(input: &str) -> u32 { 1 }\npub struct Report {\n    pub detail: String,\n}\npub enum State { Ready }\npub trait Codec {}\nimpl Report {}\npub const LIMIT: u32 = 4;\n";
    let symbols = extract_symbols("rust", rust);
    let names: Vec<(&str, &str)> = symbols
        .iter()
        .map(|symbol| (symbol.kind.as_str(), symbol.name.as_str()))
        .collect();
    assert!(names.contains(&("function", "resolve_report")));
    assert!(names.contains(&("struct", "Report")));
    assert!(names.contains(&("enum", "State")));
    assert!(names.contains(&("trait", "Codec")));
    assert!(names.contains(&("impl", "Report")));
    assert!(names.contains(&("const", "LIMIT")));
    assert_eq!(
        extract_imports("rust", rust),
        vec!["use crate::x::Y;".to_string()]
    );
    let python = "import os\nfrom pathlib import Path\nasync def run():\n    pass\nclass Worker:\n    pass\n";
    let py_symbols = extract_symbols("python", python);
    assert!(py_symbols.iter().any(|symbol| symbol.name == "run"));
    assert!(py_symbols.iter().any(|symbol| symbol.name == "Worker"));
    assert_eq!(extract_imports("python", python).len(), 2);
    let js = "import { x } from './x.js';\nexport async function load() {}\nexport class Store {}\nconst helper = (a) => a;\n";
    let js_symbols = extract_symbols("javascript", js);
    assert!(js_symbols.iter().any(|symbol| symbol.name == "load"));
    assert!(js_symbols.iter().any(|symbol| symbol.name == "Store"));
    assert!(js_symbols.iter().any(|symbol| symbol.name == "helper"));
    assert_eq!(extract_imports("javascript", js).len(), 1);
    let markdown = "# Title\n\n## Details\n";
    let md_symbols = extract_symbols("markdown", markdown);
    assert_eq!(md_symbols.len(), 2);
    assert_eq!(md_symbols[1].kind, "section");
    assert_eq!(md_symbols[1].name, "Details");
    assert!(extract_symbols("unknown-custom", "fn hidden() {}").is_empty());
    assert!(extract_imports("unknown-custom", "use hidden;").is_empty());
}

#[test]
fn symbol_impact_summary_is_scoped_and_sourced() {
    let alpha_build = build_project_index(&alpha()).expect("alpha index");
    let beta_build = build_project_index(&beta()).expect("beta index");
    let mut all = alpha_build.entries.clone();
    all.extend(beta_build.entries.clone());
    let impact = symbol_impact(&all, "project-alpha", "resolve_report").expect("impact");
    assert_eq!(impact.definitions.len(), 1);
    assert_eq!(impact.definitions[0].path, "src/lib.rs");
    assert!(
        impact
            .references
            .iter()
            .any(|reference| reference.path == "src/report.rs")
    );
    assert!(
        impact
            .tests
            .iter()
            .any(|reference| reference.path == "tests/report_test.rs")
    );
    assert!(impact.reference_count >= 3);
    assert!(
        impact
            .imports
            .iter()
            .any(|import| import.contains("resolve_report"))
    );
    assert!(
        impact
            .diagnostics
            .iter()
            .any(|line| line.contains("error: fixture assertion failed"))
    );
    assert!(impact.changed_files.is_empty());
    let next_build = build_project_index(&alpha_next()).expect("next index");
    let next_impact =
        symbol_impact(&next_build.entries, "project-alpha", "resolve_report").expect("impact");
    assert!(
        next_impact
            .changed_files
            .contains(&"src/lib.rs".to_string())
    );
    let beta_impact = symbol_impact(&all, "project-beta", "resolve_report").expect("beta impact");
    assert!(beta_impact.definitions.is_empty());
    assert_eq!(beta_impact.reference_count, 0);
}

#[test]
fn scope_before_search_and_cross_project_canary_never_leaks() {
    let mut alpha_build = build_project_index(&alpha()).expect("alpha index");
    let beta_build = build_project_index(&beta()).expect("beta index");
    let mut poisoned = alpha_build.entries[0].clone();
    poisoned.entry_id = "file:src/canary_note.md".to_string();
    poisoned.path = "src/canary_note.md".to_string();
    poisoned.content = format!("project alpha marker {CANARY}");
    poisoned.content_sha256 = "0".repeat(64);
    poisoned.citation = "src/canary_note.md:1".to_string();
    alpha_build.entries.push(poisoned);
    let mut all = alpha_build.entries.clone();
    all.extend(beta_build.entries.clone());
    let request = search_request("project-beta", CANARY);
    let response = search_knowledge(&all, &[], &request, &[]).expect("beta search");
    assert!(response.hits.is_empty());
    assert!(response.quarantined_count >= 1);
    assert_eq!(response.external_requests_issued, 0);
    let serialized = serde_json::to_string(&response).expect("serialize");
    assert!(!serialized.contains(CANARY));
    let mut missing_scope = request.clone();
    missing_scope.scope.project_id = String::new();
    assert_eq!(
        search_knowledge(&all, &[], &missing_scope, &[])
            .unwrap_err()
            .label(),
        "knowledge_scope_missing"
    );
    let alpha_request = search_request("project-alpha", CANARY);
    let alpha_response = search_knowledge(&all, &[], &alpha_request, &[]).expect("alpha search");
    assert!(
        alpha_response
            .hits
            .iter()
            .any(|hit| hit.path.as_deref() == Some("src/canary_note.md"))
    );
    let beta_only = search_request("project-beta", "beta entry");
    let beta_response = search_knowledge(&all, &[], &beta_only, &[]).expect("beta search");
    assert!(
        beta_response
            .hits
            .iter()
            .all(|hit| hit.project_id == "project-beta")
    );
    assert!(
        beta_response
            .hits
            .iter()
            .all(|hit| hit.path.as_deref() != Some("src/lib.rs"))
    );
}

#[test]
fn retrieval_combines_modes_dedups_and_budgets() {
    let alpha_build = build_project_index(&alpha()).expect("alpha index");
    let mut all_kinds = search_request("project-alpha", "resolve_report");
    all_kinds.kinds = RETRIEVAL_KIND_ORDER
        .into_iter()
        .filter(|kind| *kind != RetrievalKind::Semantic)
        .collect();
    let response = search_knowledge(&alpha_build.entries, &[], &all_kinds, &[]).expect("search");
    assert!(!response.hits.is_empty());
    assert!(
        response
            .hits
            .iter()
            .all(|hit| hit.project_id == "project-alpha")
    );
    let lib_hit = response
        .hits
        .iter()
        .find(|hit| hit.path.as_deref() == Some("src/lib.rs"))
        .expect("lib hit");
    assert!(lib_hit.matched_kinds.contains(&RetrievalKind::FullText));
    assert!(lib_hit.citation.starts_with("src/lib.rs"));
    let symbol_hit = response
        .hits
        .iter()
        .find(|hit| hit.symbol.as_deref() == Some("resolve_report"))
        .expect("symbol hit");
    assert!(symbol_hit.matched_kinds.contains(&RetrievalKind::Symbol));
    assert!(response.estimated_tokens > 0);
    assert_eq!(response.external_requests_issued, 0);
    assert_eq!(response.label, "fixture_estimate");

    let mut duplicate_entries = alpha_build.entries.clone();
    duplicate_entries.push(alpha_build.entries[0].clone());
    let dedup = search_knowledge(&duplicate_entries, &[], &all_kinds, &[]).expect("dedup");
    assert!(dedup.deduplicated_count >= 1);
    let occurrences = dedup
        .hits
        .iter()
        .filter(|hit| hit.entry_id.as_deref() == Some(alpha_build.entries[0].entry_id.as_str()))
        .count();
    assert_eq!(occurrences, 1);

    let mut tight = all_kinds.clone();
    tight.max_results = 1;
    tight.token_budget = 64;
    let limited = search_knowledge(&alpha_build.entries, &[], &tight, &[]).expect("limited");
    assert_eq!(limited.hits.len(), 1);
    assert!(limited.result_limit_reached);
    let mut budget_only = all_kinds.clone();
    budget_only.query = "report".to_string();
    budget_only.max_results = 32;
    budget_only.token_budget = 64;
    let budget_limited =
        search_knowledge(&alpha_build.entries, &[], &budget_only, &[]).expect("budget");
    assert!(budget_limited.budget_exhausted);
    assert!(budget_limited.estimated_tokens <= 64);

    let mut invalid = all_kinds.clone();
    invalid.kinds = vec![RetrievalKind::FullText, RetrievalKind::FullText];
    assert_eq!(
        search_knowledge(&alpha_build.entries, &[], &invalid, &[])
            .unwrap_err()
            .label(),
        "knowledge_input"
    );
}

#[test]
fn semantic_mode_requires_injected_scorer_and_stays_local() {
    let alpha_build = build_project_index(&alpha()).expect("alpha index");
    let mut request = search_request("project-alpha", "report recovery");
    request.kinds = vec![RetrievalKind::Semantic, RetrievalKind::FullText];
    let disabled = search_knowledge(&alpha_build.entries, &[], &request, &[]).expect("disabled");
    assert!(
        disabled
            .skipped_modes
            .iter()
            .any(|mode| mode.kind == RetrievalKind::Semantic && mode.reason == "semantic_disabled")
    );
    assert!(
        disabled
            .hits
            .iter()
            .all(|hit| !hit.matched_kinds.contains(&RetrievalKind::Semantic))
    );
    assert_eq!(disabled.semantic_label, "disabled");
    request.semantic_enabled = true;
    let missing =
        search_knowledge(&alpha_build.entries, &[], &request, &[]).expect("missing scorer");
    assert!(missing.skipped_modes.iter().any(|mode| {
        mode.kind == RetrievalKind::Semantic && mode.reason == "semantic_scorer_missing"
    }));
    assert!(
        missing
            .hits
            .iter()
            .all(|hit| !hit.matched_kinds.contains(&RetrievalKind::Semantic))
    );
    assert_eq!(missing.semantic_label, "semantic_unavailable");
    let scorer = FixtureSemanticScorer;
    let enabled =
        search_knowledge_with_scorer(&alpha_build.entries, &[], &request, &[], Some(&scorer))
            .expect("enabled");
    assert!(enabled.skipped_modes.is_empty());
    assert_eq!(enabled.semantic_label, "fixture_semantic_scorer");
    assert_eq!(enabled.external_requests_issued, 0);
    assert!(
        enabled
            .hits
            .iter()
            .any(|hit| hit.matched_kinds.contains(&RetrievalKind::Semantic))
    );
}

#[test]
fn metadata_filters_and_record_restrictions_apply() {
    let alpha_build = build_project_index(&alpha()).expect("alpha index");
    let mut request = search_request("project-alpha", "report");
    request.metadata = MetadataFilter {
        language: Some("markdown".to_string()),
        path_prefix: Some("docs/".to_string()),
        branch: None,
        worktree: None,
        tests_only: false,
        changed_only: false,
        pending_edit_only: false,
    };
    let filtered = search_knowledge(&alpha_build.entries, &[], &request, &[]).expect("filtered");
    assert!(!filtered.hits.is_empty());
    assert!(filtered.hits.iter().all(|hit| {
        hit.path
            .as_deref()
            .is_some_and(|path| path.starts_with("docs/"))
    }));
    let mut tests_only = search_request("project-alpha", "resolve report");
    tests_only.metadata.tests_only = true;
    let tests_response =
        search_knowledge(&alpha_build.entries, &[], &tests_only, &[]).expect("tests");
    assert!(
        tests_response
            .hits
            .iter()
            .all(|hit| hit.path.as_deref() == Some("tests/report_test.rs"))
    );
    let mut changed = search_request("project-alpha", "report recovery");
    changed.recent_change_paths = vec!["docs/report.md".to_string()];
    let changed_response =
        search_knowledge(&alpha_build.entries, &[], &changed, &[]).expect("changed");
    assert!(changed_response.hits.iter().any(|hit| {
        hit.path.as_deref() == Some("docs/report.md")
            && hit.matched_kinds.contains(&RetrievalKind::RecentChange)
    }));

    let mut decision = record(
        "project-alpha",
        "decision-1",
        "Decision: report recovery",
        "The report recovery decision is documented.",
    );
    decision.sources = vec![KnowledgeSource {
        path: "docs/report.md".to_string(),
        revision: "a6".to_string(),
    }];
    let mut sensitive = record(
        "project-alpha",
        "decision-2",
        "Decision: report sensitive",
        "Sensitive report recovery guidance.",
    );
    sensitive.sensitivity = Sensitivity::Sensitive;
    let mut restricted = record(
        "project-alpha",
        "decision-3",
        "Decision: report restricted",
        "Restricted report recovery guidance.",
    );
    restricted.sensitivity = Sensitivity::Restricted;
    let mut expired = record(
        "project-alpha",
        "decision-4",
        "Decision: report expired",
        "Expired report recovery guidance.",
    );
    expired.expires_at = Some(500);
    let mut global = record(
        "global",
        "global-1",
        "Decision: global report preference",
        "Global report recovery preference.",
    );
    global.layer = KnowledgeLayer::GlobalMemory;
    global.scope_id = "global".to_string();
    let mut request = search_request("project-alpha", "report recovery guidance");
    request.kinds = vec![RetrievalKind::Decision, RetrievalKind::FullText];
    let response = search_knowledge(
        &alpha_build.entries,
        &[
            decision.clone(),
            sensitive,
            restricted,
            expired,
            global.clone(),
        ],
        &request,
        &[],
    )
    .expect("records");
    assert!(
        response
            .hits
            .iter()
            .any(|hit| hit.knowledge_id.as_deref() == Some("decision-1"))
    );
    assert!(
        response
            .hits
            .iter()
            .all(|hit| hit.knowledge_id.as_deref() != Some("decision-2"))
    );
    assert!(
        response
            .hits
            .iter()
            .all(|hit| hit.knowledge_id.as_deref() != Some("decision-3"))
    );
    assert!(
        response
            .hits
            .iter()
            .all(|hit| hit.knowledge_id.as_deref() != Some("decision-4"))
    );
    assert!(
        response
            .hits
            .iter()
            .all(|hit| hit.knowledge_id.as_deref() != Some("global-1"))
    );
    assert_eq!(response.skipped_expired_count, 1);
    assert_eq!(response.skipped_sensitive_count, 1);
    assert_eq!(response.skipped_restricted_count, 1);
    assert_eq!(response.skipped_global_count, 1);
    request.authorized_sensitive = true;
    request.include_global_memory = true;
    let mut sensitive_record = record(
        "project-alpha",
        "decision-sensitive",
        "Decision: report sensitive",
        "Sensitive report recovery guidance.",
    );
    sensitive_record.sensitivity = Sensitivity::Sensitive;
    let mut restricted_record = record(
        "project-alpha",
        "decision-restricted",
        "Decision: report restricted",
        "Restricted report recovery guidance.",
    );
    restricted_record.sensitivity = Sensitivity::Restricted;
    let expanded = search_knowledge(
        &alpha_build.entries,
        &[decision, global, sensitive_record, restricted_record],
        &request,
        &[],
    )
    .expect("expanded");
    assert!(
        expanded
            .hits
            .iter()
            .any(|hit| hit.knowledge_id.as_deref() == Some("global-1"))
    );
    assert!(
        expanded
            .hits
            .iter()
            .any(|hit| hit.knowledge_id.as_deref() == Some("decision-sensitive"))
    );
    assert!(
        expanded
            .hits
            .iter()
            .all(|hit| hit.knowledge_id.as_deref() != Some("decision-restricted"))
    );
    assert_eq!(expanded.skipped_restricted_count, 1);
    assert_eq!(expanded.skipped_sensitive_count, 0);
}

#[test]
fn invalidation_reasons_rename_and_stale_replacement() {
    let alpha = alpha();
    let next = alpha_next();
    let build = build_project_index(&alpha).expect("alpha index");
    let invalidation = compute_invalidation(&build.entries, &next).expect("invalidation");
    let by_path: std::collections::BTreeMap<&str, &impkeeper_knowledge::InvalidationRecord> =
        invalidation
            .records
            .iter()
            .map(|record| (record.path.as_str(), record))
            .collect();
    assert_eq!(
        by_path["src/lib.rs"].reason,
        InvalidationReason::HashChanged
    );
    assert_eq!(
        by_path["docs/report.md"].reason,
        InvalidationReason::HashChanged
    );
    assert_eq!(
        by_path["src/legacy_renamed.rs"].reason,
        InvalidationReason::Renamed
    );
    assert_eq!(
        by_path["src/legacy_renamed.rs"].previous_path.as_deref(),
        Some("src/legacy.rs")
    );
    assert_eq!(
        by_path["src/new_feature.rs"].reason,
        InvalidationReason::Created
    );
    assert_eq!(
        by_path["src/removed.rs"].reason,
        InvalidationReason::Deleted
    );
    assert_eq!(
        by_path["README.md"].reason,
        InvalidationReason::RevisionChanged
    );
    assert_eq!(
        by_path["docs/notes.md"].reason,
        InvalidationReason::PendingEdit
    );
    assert_eq!(
        by_path["config/ui.json"].reason,
        InvalidationReason::LanguageChanged
    );
    assert!(invalidation.replaced_stale >= 5);
    assert!(
        invalidation
            .records
            .iter()
            .all(|record| record.path != "src/legacy.rs")
    );

    let next_build = build_project_index(&next).expect("next index");
    let old_lib = build
        .entries
        .iter()
        .find(|entry| entry.entry_id == "file:src/lib.rs")
        .expect("old lib");
    let new_lib = next_build
        .entries
        .iter()
        .find(|entry| entry.entry_id == "file:src/lib.rs")
        .expect("new lib");
    assert_ne!(old_lib.content_sha256, new_lib.content_sha256);
    assert!(
        next_build
            .entries
            .iter()
            .all(|entry| entry.content_sha256 != old_lib.content_sha256)
    );
    assert!(next_build.entries.iter().any(|entry| {
        entry.path == "docs/report.md"
            && entry
                .content
                .contains("Updated documentation replaces the stale index entry.")
    }));
    let next_again = build_project_index(&next).expect("rebuild deterministic");
    assert_eq!(next_build, next_again);
}

#[test]
fn worktree_change_is_reported_when_branch_is_unchanged() {
    let first = snapshot(&[("src/lib.rs", "rust", "pub fn stable() {}")], &[]);
    let mut second = first.clone();
    second.worktree = "wt-2".to_string();
    let build = build_project_index(&first).expect("first index");
    let invalidation = compute_invalidation(&build.entries, &second).expect("worktree");
    assert_eq!(invalidation.records.len(), 1);
    assert_eq!(
        invalidation.records[0].reason,
        InvalidationReason::WorktreeChanged
    );
    let mut unchanged = first.clone();
    unchanged.revision = "rev-2".to_string();
    let mut branch_changed = first.clone();
    branch_changed.branch = "feature".to_string();
    let branch_invalidation =
        compute_invalidation(&build.entries, &branch_changed).expect("branch");
    assert_eq!(branch_invalidation.records.len(), 1);
    assert_eq!(
        branch_invalidation.records[0].reason,
        InvalidationReason::BranchChanged
    );
    let stable = compute_invalidation(&build.entries, &unchanged).expect("unchanged");
    assert_eq!(stable.unchanged_count, 1);
    assert!(stable.records.is_empty());
    assert_eq!(stable.replaced_stale, 0);
}

#[test]
fn flags_cover_all_five_categories() {
    let alpha_build = build_project_index(&alpha()).expect("alpha index");
    let paths: Vec<String> = alpha_build
        .entries
        .iter()
        .filter(|entry| entry.kind == IndexEntryKind::File)
        .map(|entry| entry.path.clone())
        .collect();
    let mut duplicate_a = record("project-alpha", "a1", "Decision: same", "same content");
    duplicate_a.sources = vec![KnowledgeSource {
        path: "missing/path.md".to_string(),
        revision: "r1".to_string(),
    }];
    let duplicate_b = record("project-alpha", "a2", "decision:  SAME", "same content");
    let mut conflict = record("project-alpha", "a3", "Decision: same", "different content");
    conflict.sources = vec![KnowledgeSource {
        path: "src/lib.rs".to_string(),
        revision: "a1".to_string(),
    }];
    let mut stale = record("project-alpha", "a4", "Decision: stale", "stale fact");
    stale.verification = VerificationStatus::Stale;
    let mut weak = record("project-alpha", "a5", "Decision: weak", "weak provenance");
    weak.origin = KnowledgeOrigin::Inferred;
    weak.verification = VerificationStatus::Unverified;
    weak.sources = vec![];
    let flags = detect_knowledge_flags(&[duplicate_a, duplicate_b, conflict, stale, weak], &paths);
    let kinds: BTreeSet<impkeeper_knowledge::KnowledgeFlag> =
        flags.iter().map(|flag| flag.flag).collect();
    assert!(kinds.contains(&impkeeper_knowledge::KnowledgeFlag::Duplicate));
    assert!(kinds.contains(&impkeeper_knowledge::KnowledgeFlag::Conflict));
    assert!(kinds.contains(&impkeeper_knowledge::KnowledgeFlag::StaleFact));
    assert!(kinds.contains(&impkeeper_knowledge::KnowledgeFlag::WeakProvenance));
    assert!(kinds.contains(&impkeeper_knowledge::KnowledgeFlag::BrokenReference));
    assert!(flags.iter().any(|flag| flag.knowledge_id == "a1"
        && flag.flag == impkeeper_knowledge::KnowledgeFlag::BrokenReference));
    let sorted = {
        let mut copy = flags.clone();
        copy.sort_by(|a, b| {
            (
                a.project_id.as_str(),
                a.knowledge_id.as_str(),
                a.flag,
                a.detail,
            )
                .cmp(&(
                    b.project_id.as_str(),
                    b.knowledge_id.as_str(),
                    b.flag,
                    b.detail,
                ))
        });
        copy
    };
    assert_eq!(flags, sorted);
}

#[test]
fn preferences_offer_scopes_and_repetition_never_promotes() {
    let signal = PreferenceSignal {
        text: "Prefer concise fixture commit messages".to_string(),
        explicit: true,
        repetitions: 7,
    };
    let decision = detect_preference(&signal).expect("preference");
    assert!(decision.detected);
    assert!(decision.explicit);
    assert_eq!(
        decision.actions,
        vec![
            PreferenceAction::SaveGlobally,
            PreferenceAction::SaveForProject,
            PreferenceAction::Ignore
        ]
    );
    assert_eq!(decision.default_action, PreferenceAction::Ignore);
    let not_preference = detect_preference(&PreferenceSignal {
        text: "The report recovery flow completes".to_string(),
        explicit: false,
        repetitions: 0,
    })
    .expect("no preference");
    assert!(!not_preference.detected);
    assert_eq!(
        detect_preference(&PreferenceSignal {
            text: "  ".to_string(),
            explicit: true,
            repetitions: 0,
        })
        .unwrap_err()
        .label(),
        "knowledge_input"
    );
    assert_eq!(
        preference_target(PreferenceAction::Ignore, "project-alpha").expect("ignore"),
        None
    );
    let (layer, scope) = preference_target(PreferenceAction::SaveForProject, "project-alpha")
        .expect("project")
        .expect("target");
    assert_eq!(layer, KnowledgeLayer::ProjectKnowledge);
    assert_eq!(scope, "project:project-alpha");
    let (layer, scope) = preference_target(PreferenceAction::SaveGlobally, "project-alpha")
        .expect("global")
        .expect("target");
    assert_eq!(layer, KnowledgeLayer::GlobalMemory);
    assert_eq!(scope, "global");

    let mut preference = record(
        "project-alpha",
        "preference-1",
        "Preference: concise commits",
        "Prefer concise fixture commit messages",
    );
    preference.origin = KnowledgeOrigin::Inferred;
    let refused = evaluate_global_promotion(&preference, None, 7).expect("refused promotion");
    assert!(!refused.allowed);
    assert_eq!(
        refused.label,
        "knowledge_global_promotion_requires_approval"
    );
    let refused_high =
        evaluate_global_promotion(&preference, None, 1_000).expect("refused high repetition");
    assert!(!refused_high.allowed);
    let invalid =
        evaluate_global_promotion(&preference, Some("bad ref!"), 7).expect("invalid approval");
    assert!(!invalid.allowed);
    let approved =
        evaluate_global_promotion(&preference, Some("approval-42"), 7).expect("approved");
    assert!(approved.allowed);
    assert_eq!(approved.label, "global_promotion_approved");
    assert_eq!(approved.target_layer, KnowledgeLayer::GlobalMemory);
    assert_eq!(approved.origin, KnowledgeOrigin::Inferred);
    assert!(!approved.explicit);
    assert_eq!(approved.repetitions, 7);
}

#[test]
fn deletion_requires_authorization_for_user_authored_knowledge() {
    let user_record = record("project-alpha", "user-1", "Title", "User authored content");
    assert_eq!(
        check_knowledge_change_authorized(&user_record, false)
            .unwrap_err()
            .label(),
        "knowledge_delete_authorization_required"
    );
    check_knowledge_change_authorized(&user_record, true).expect("authorized");
    let mut derived = user_record;
    derived.user_authored = false;
    check_knowledge_change_authorized(&derived, false).expect("derived allowed");
}

#[test]
fn kind_order_scope_language_and_exact_path_boundaries() {
    let alpha_build = build_project_index(&alpha()).expect("alpha index");
    let mut forward = search_request("project-alpha", "src/lib.rs");
    forward.kinds = vec![RetrievalKind::Exact, RetrievalKind::FullText];
    let mut reverse = forward.clone();
    reverse.kinds = vec![RetrievalKind::FullText, RetrievalKind::Exact];
    let a = search_knowledge(&alpha_build.entries, &[], &forward, &[]).expect("forward");
    let b = search_knowledge(&alpha_build.entries, &[], &reverse, &[]).expect("reverse");
    assert_eq!(a, b);
    assert!(!a.hits.is_empty());

    let domain = snapshot(&[("src/domain.rs", "rust", "pub fn domain() {}")], &[]);
    let domain_build = build_project_index(&domain).expect("domain index");
    let mut exact = search_request("project-x", "main.rs");
    exact.kinds = vec![RetrievalKind::Exact];
    let no_hit = search_knowledge(&domain_build.entries, &[], &exact, &[]).expect("no hit");
    assert!(no_hit.hits.is_empty());
    let mut suffix = search_request("project-x", "domain.rs");
    suffix.kinds = vec![RetrievalKind::Exact];
    let hit = search_knowledge(&domain_build.entries, &[], &suffix, &[]).expect("suffix hit");
    assert!(!hit.hits.is_empty());

    let mut scoped = search_request("project-alpha", "report");
    scoped.kinds = vec![RetrievalKind::FullText, RetrievalKind::Metadata];
    scoped.scope.language = Some("rust".to_string());
    let rust_only = search_knowledge(&alpha_build.entries, &[], &scoped, &[]).expect("scoped");
    assert!(!rust_only.hits.is_empty());
    assert!(rust_only.hits.iter().all(|hit| {
        hit.path
            .as_deref()
            .is_some_and(|path| path.ends_with(".rs"))
    }));
}

#[test]
fn record_and_request_validation_fail_closed_with_all_controls() {
    let record_value = record("project-alpha", "id-1", "Clean title", "Clean content");
    validate_knowledge_record(&record_value).expect("valid record");
    let mut newline_title = record_value.clone();
    newline_title.title = "Bad\ntitle".to_string();
    assert_eq!(
        validate_knowledge_record(&newline_title)
            .unwrap_err()
            .label(),
        "knowledge_input"
    );
    let mut newline_content = record_value.clone();
    newline_content.content = "line one\nline two\tindented".to_string();
    validate_knowledge_record(&newline_content).expect("content allows newlines/tabs");
    let mut control_content = record_value.clone();
    control_content.content = "bad\x01content".to_string();
    assert_eq!(
        validate_knowledge_record(&control_content)
            .unwrap_err()
            .label(),
        "knowledge_input"
    );
    let mut bad_source = record_value.clone();
    bad_source.sources[0].path = "../escape.rs".to_string();
    assert_eq!(
        validate_knowledge_record(&bad_source).unwrap_err().label(),
        "knowledge_input"
    );
    let mut bad_source_newline = record_value.clone();
    bad_source_newline.sources[0].path = "src/bad\npath.rs".to_string();
    assert_eq!(
        validate_knowledge_record(&bad_source_newline)
            .unwrap_err()
            .label(),
        "knowledge_input"
    );
    let mut bad_confidence = record_value.clone();
    bad_confidence.confidence_percent = 101;
    assert_eq!(
        validate_knowledge_record(&bad_confidence)
            .unwrap_err()
            .label(),
        "knowledge_input"
    );
    let mut bad_revision = record_value.clone();
    bad_revision.revision = 0;
    assert_eq!(
        validate_knowledge_record(&bad_revision)
            .unwrap_err()
            .label(),
        "knowledge_input"
    );
    let mut too_many_sources = record_value.clone();
    too_many_sources.sources = (0..17)
        .map(|index| KnowledgeSource {
            path: format!("src/file_{index}.rs"),
            revision: "r1".to_string(),
        })
        .collect();
    assert_eq!(
        validate_knowledge_record(&too_many_sources)
            .unwrap_err()
            .label(),
        "knowledge_input"
    );
    let mut bad_token = record_value.clone();
    bad_token.knowledge_id = "bad/id".to_string();
    assert_eq!(
        validate_knowledge_record(&bad_token).unwrap_err().label(),
        "knowledge_input"
    );

    let alpha_build = build_project_index(&alpha()).expect("alpha index");
    let base = search_request("project-alpha", "report");
    let mut empty_query = base.clone();
    empty_query.query = "  ".to_string();
    let mut control_query = base.clone();
    control_query.query = "bad\x01query".to_string();
    let mut zero_results = base.clone();
    zero_results.max_results = 0;
    let mut too_many_results = base.clone();
    too_many_results.max_results = 33;
    let mut low_budget = base.clone();
    low_budget.token_budget = 63;
    let mut high_budget = base.clone();
    high_budget.token_budget = 100_001;
    let mut bad_prefix = base.clone();
    bad_prefix.metadata.path_prefix = Some("../escape".to_string());
    let mut bad_language = base.clone();
    bad_language.metadata.language = Some("Rust".to_string());
    let mut bad_recent = base.clone();
    bad_recent.recent_change_paths = vec!["../escape".to_string()];
    for bad in [
        empty_query,
        control_query,
        zero_results,
        too_many_results,
        low_budget,
        high_budget,
        bad_prefix,
        bad_language,
        bad_recent,
    ] {
        assert_eq!(
            search_knowledge(&alpha_build.entries, &[], &bad, &[])
                .unwrap_err()
                .label(),
            "knowledge_input"
        );
    }
    let invalid_changed = vec!["../escape".to_string()];
    assert_eq!(
        search_knowledge(&alpha_build.entries, &[], &base, &invalid_changed)
            .unwrap_err()
            .label(),
        "knowledge_input"
    );
    let too_many_changed = vec!["docs/report.md".to_string(); 513];
    assert_eq!(
        search_knowledge(&alpha_build.entries, &[], &base, &too_many_changed)
            .unwrap_err()
            .label(),
        "knowledge_input"
    );
    let mut bad_snapshot = snapshot(&[("src/lib.rs", "RUST", "pub fn x() {}")], &[]);
    assert_eq!(
        validate_project_snapshot(&bad_snapshot)
            .unwrap_err()
            .label(),
        "knowledge_input"
    );
    bad_snapshot.files[0].language = "rust".to_string();
    bad_snapshot.files[0].content = "pub fn x() {\x01}".to_string();
    assert_eq!(
        validate_project_snapshot(&bad_snapshot)
            .unwrap_err()
            .label(),
        "knowledge_input"
    );
    bad_snapshot.files[0].content = "pub fn x() {}".to_string();
    bad_snapshot.pending_edits = vec!["../escape".to_string()];
    assert_eq!(
        validate_project_snapshot(&bad_snapshot)
            .unwrap_err()
            .label(),
        "knowledge_input"
    );
    bad_snapshot.pending_edits = vec![];
    bad_snapshot.explicit_exclusions = vec!["/absolute".to_string()];
    assert_eq!(
        validate_project_snapshot(&bad_snapshot)
            .unwrap_err()
            .label(),
        "knowledge_input"
    );
}

#[test]
fn malformed_global_memory_is_quarantined_and_dedup_keeps_projects_apart() {
    let alpha_build = build_project_index(&alpha()).expect("alpha index");
    let mut malformed = record(
        "project-alpha",
        "malformed-global",
        "Decision: malformed global marker",
        "Malformed global content marker",
    );
    malformed.layer = KnowledgeLayer::GlobalMemory;
    malformed.scope_id = "project:project-alpha".to_string();
    assert!(impkeeper_knowledge::is_quarantined_for_scope(
        &malformed,
        "project-alpha"
    ));
    let mut request = search_request("project-alpha", "malformed global marker");
    request.kinds = vec![RetrievalKind::Decision, RetrievalKind::FullText];
    request.include_global_memory = true;
    let response = search_knowledge(&alpha_build.entries, &[malformed], &request, &[])
        .expect("malformed global");
    assert!(
        response
            .hits
            .iter()
            .all(|hit| hit.knowledge_id.as_deref() != Some("malformed-global"))
    );
    assert!(response.quarantined_count >= 1);

    let mut project_record = record(
        "project-alpha",
        "same-id",
        "Decision: shared title marker",
        "Project scoped marker content",
    );
    project_record.title = "Decision: shared title".to_string();
    let mut global_record = record(
        "global",
        "same-id",
        "Decision: shared title",
        "Global shared marker content",
    );
    global_record.layer = KnowledgeLayer::GlobalMemory;
    global_record.scope_id = "global".to_string();
    let mut request = search_request("project-alpha", "shared title");
    request.kinds = vec![RetrievalKind::Decision];
    request.include_global_memory = true;
    let response = search_knowledge(
        &alpha_build.entries,
        &[project_record, global_record],
        &request,
        &[],
    )
    .expect("same id both projects");
    assert_eq!(
        response
            .hits
            .iter()
            .filter(|hit| hit.knowledge_id.as_deref() == Some("same-id"))
            .count(),
        2
    );
}

#[test]
fn unresolved_contradiction_is_the_sixth_ordered_flag_and_resolves() {
    assert_eq!(impkeeper_knowledge::KNOWLEDGE_FLAG_ORDER.len(), 6);
    assert_eq!(
        impkeeper_knowledge::KNOWLEDGE_FLAG_ORDER[5],
        impkeeper_knowledge::KnowledgeFlag::UnresolvedContradiction
    );
    let mut record = record(
        "project-alpha",
        "contradiction-1",
        "Flag: contradiction",
        "contradicted fact content",
    );
    record.verification = VerificationStatus::Contradicted;
    let flags = detect_knowledge_flags(&[record.clone()], &[]);
    assert!(flags.iter().any(|flag| {
        flag.knowledge_id == "contradiction-1"
            && flag.flag == impkeeper_knowledge::KnowledgeFlag::UnresolvedContradiction
            && flag.detail == "verification_contradicted"
    }));
    record.verification = VerificationStatus::Verified;
    let resolved = detect_knowledge_flags(&[record], &[]);
    assert!(resolved.iter().all(|flag| {
        flag.knowledge_id != "contradiction-1"
            || flag.flag != impkeeper_knowledge::KnowledgeFlag::UnresolvedContradiction
    }));
}

#[test]
fn metadata_branch_and_worktree_filters_isolate_scope_entries() {
    let main_build = build_project_index(&alpha()).expect("main index");
    let worktree_build = build_project_index(&alpha_worktree()).expect("worktree index");
    let mut all = main_build.entries.clone();
    all.extend(worktree_build.entries.clone());
    let mut request = search_request("project-alpha", "report");
    request.kinds = vec![RetrievalKind::FullText, RetrievalKind::Symbol];
    let unfiltered = search_knowledge(&all, &[], &request, &[]).expect("unfiltered");
    assert!(
        unfiltered
            .hits
            .iter()
            .any(|hit| hit.worktree.as_deref() == Some("main"))
    );
    assert!(
        unfiltered
            .hits
            .iter()
            .any(|hit| hit.worktree.as_deref() == Some("wt-feature"))
    );
    request.metadata.branch = Some("feature/index".to_string());
    request.metadata.worktree = Some("wt-feature".to_string());
    let filtered = search_knowledge(&all, &[], &request, &[]).expect("filtered");
    assert!(!filtered.hits.is_empty());
    assert!(filtered.hits.iter().all(|hit| {
        hit.branch.as_deref() == Some("feature/index")
            && hit.worktree.as_deref() == Some("wt-feature")
    }));
    let mut invalid = request.clone();
    invalid.metadata.branch = Some("bad branch!".to_string());
    assert_eq!(
        search_knowledge(&all, &[], &invalid, &[])
            .unwrap_err()
            .label(),
        "knowledge_input"
    );
}

#[test]
fn scope_dedup_keys_and_citation_prefix_do_not_collide() {
    let make_entry = |branch: &str,
                      worktree: &str,
                      path: &str,
                      entry_id: &str,
                      citation: &str,
                      content: &str| impkeeper_knowledge::IndexEntry {
        project_id: "project-p".to_string(),
        entry_id: entry_id.to_string(),
        path: path.to_string(),
        language: "rust".to_string(),
        kind: IndexEntryKind::File,
        symbol_kind: None,
        symbol_name: None,
        signature: None,
        line: None,
        imports: vec![],
        content: content.to_string(),
        content_sha256: "0".repeat(64),
        revision: "r1".to_string(),
        branch: branch.to_string(),
        worktree: worktree.to_string(),
        pending_edit: false,
        is_test: false,
        citation: citation.to_string(),
    };
    let entry_a = make_entry("b", "w:file", "a", "file:a", "a:1", "shared marker");
    let entry_b = make_entry(
        "b",
        "w",
        "file:a",
        "file:file:a",
        "file:a:1",
        "shared marker",
    );
    let mut scope_request = search_request("project-p", "shared marker");
    scope_request.kinds = vec![RetrievalKind::FullText];
    let two =
        search_knowledge(&[entry_a, entry_b], &[], &scope_request, &[]).expect("scoped dedup");
    assert_eq!(two.hits.len(), 2);
    assert!(
        two.hits
            .iter()
            .any(|hit| hit.worktree.as_deref() == Some("w:file"))
    );
    assert!(
        two.hits
            .iter()
            .any(|hit| hit.worktree.as_deref() == Some("w"))
    );

    let prefix_entry = make_entry(
        "b",
        "w",
        "knowledge:foo:bar",
        "file:knowledge:foo:bar",
        "knowledge:foo:bar:1",
        "prefix marker entry",
    );
    let prefix_record = record(
        "project-p",
        "foo:bar:1",
        "prefix marker title",
        "prefix marker content",
    );
    let mut prefix_request = search_request("project-p", "prefix marker");
    prefix_request.kinds = vec![RetrievalKind::FullText, RetrievalKind::Decision];
    let prefixed =
        search_knowledge(&[prefix_entry], &[prefix_record], &prefix_request, &[]).expect("prefix");
    assert_eq!(prefixed.hits.len(), 2);
    let entry_hit = prefixed
        .hits
        .iter()
        .find(|hit| hit.entry_id.is_some())
        .expect("entry hit");
    assert!(entry_hit.knowledge_id.is_none());
    assert_eq!(entry_hit.citation, "knowledge:foo:bar:1");
    let record_hit = prefixed
        .hits
        .iter()
        .find(|hit| hit.knowledge_id.as_deref() == Some("foo:bar:1"))
        .expect("record hit");
    assert!(record_hit.entry_id.is_none());
}

#[test]
fn memory_kinds_round_trip_and_temporary_instruction_rules() {
    for kind in MEMORY_KIND_ORDER {
        assert_eq!(MemoryKind::parse(kind.as_str()), Some(kind));
    }
    assert_eq!(MemoryKind::parse("other"), None);
    let mut value = record("project-alpha", "r1", "Rule", "content");
    value.memory_kind = MemoryKind::TemporaryInstruction;
    assert!(validate_knowledge_record(&value).is_err());
    value.layer = KnowledgeLayer::TemporarySessionContext;
    value.retention = impkeeper_knowledge::RetentionClass::Session;
    assert!(validate_knowledge_record(&value).is_ok());
    value.retention = impkeeper_knowledge::RetentionClass::Project;
    assert!(validate_knowledge_record(&value).is_err());
    value.memory_kind = MemoryKind::Convention;
    value.retention = impkeeper_knowledge::RetentionClass::Project;
    assert!(validate_knowledge_record(&value).is_ok());
    assert_eq!(MemoryKind::default(), MemoryKind::Fact);
    let mut serialized = serde_json::to_value(&value).unwrap();
    serialized.as_object_mut().unwrap().remove("memory_kind");
    let parsed: KnowledgeRecord = serde_json::from_value(serialized).unwrap();
    assert_eq!(parsed.memory_kind, MemoryKind::Fact);
}

use impkeeper_knowledge::{
    AggregateCounts, ExportDecision, MAX_RETENTION_TTL_SECONDS, MIN_RETENTION_TTL_SECONDS,
    RetentionClass, RetentionPolicy, analytics_sharing_enabled, count_aggregate_records,
    export_decision, retention_expiry,
};

#[test]
fn retention_policy_validation_and_expiry_precedence() {
    let policy = RetentionPolicy {
        session_ttl_seconds: 60,
        task_ttl_seconds: 120,
        project_ttl_seconds: 300,
    };
    policy.validate().expect("valid policy");
    for invalid in [
        RetentionPolicy {
            session_ttl_seconds: 0,
            ..policy.clone()
        },
        RetentionPolicy {
            task_ttl_seconds: MAX_RETENTION_TTL_SECONDS + 1,
            ..policy.clone()
        },
        RetentionPolicy {
            project_ttl_seconds: 0,
            ..policy.clone()
        },
    ] {
        assert_eq!(invalid.validate().unwrap_err().label(), "knowledge_input");
    }
    let edge = RetentionPolicy {
        session_ttl_seconds: MIN_RETENTION_TTL_SECONDS,
        task_ttl_seconds: MAX_RETENTION_TTL_SECONDS,
        project_ttl_seconds: 1,
    };
    edge.validate().expect("boundary policy");

    // Explicit expiry wins over the retention class TTL, even when the TTL
    // has also elapsed.
    let mut record = record("project-alpha", "ret-1", "Retention", "retention body");
    record.retention = RetentionClass::Session;
    record.created_at = 1_000;
    record.updated_at = 1_000;
    record.expires_at = Some(1_010);
    assert_eq!(retention_expiry(&record, None, 1_009), None);
    assert_eq!(
        retention_expiry(&record, None, 1_010),
        Some("explicit_expiry")
    );
    assert_eq!(
        retention_expiry(&record, Some(&policy), 1_010),
        Some("explicit_expiry")
    );
    assert_eq!(
        retention_expiry(&record, Some(&policy), 1_020),
        Some("explicit_expiry")
    );
    record.expires_at = None;
    assert_eq!(retention_expiry(&record, None, 5_000), None);
    assert_eq!(retention_expiry(&record, Some(&policy), 1_059), None);
    assert_eq!(
        retention_expiry(&record, Some(&policy), 1_060),
        Some("retention_session_expired")
    );
    record.retention = RetentionClass::Task;
    assert_eq!(retention_expiry(&record, Some(&policy), 1_119), None);
    assert_eq!(
        retention_expiry(&record, Some(&policy), 1_120),
        Some("retention_task_expired")
    );
    record.retention = RetentionClass::Project;
    assert_eq!(retention_expiry(&record, Some(&policy), 1_299), None);
    assert_eq!(
        retention_expiry(&record, Some(&policy), 1_300),
        Some("retention_project_expired")
    );
    record.retention = RetentionClass::Persistent;
    assert_eq!(retention_expiry(&record, Some(&policy), 9_999_999), None);
    let mut expired_persistent = record.clone();
    expired_persistent.expires_at = Some(1_005);
    assert_eq!(
        retention_expiry(&expired_persistent, Some(&policy), 1_005),
        Some("explicit_expiry")
    );
}

#[test]
fn export_decision_precedence_and_aggregate_counts_are_deterministic() {
    let mut base = record("project-alpha", "exp-1", "Export", "export body");
    base.created_at = 100;
    base.updated_at = 100;
    assert_eq!(
        export_decision(&base, "project-alpha", false, 500),
        ExportDecision::Included
    );
    assert_eq!(
        export_decision(&base, "project-beta", false, 500),
        ExportDecision::ExcludedQuarantined
    );
    let mut misplaced = base.clone();
    misplaced.layer = KnowledgeLayer::GlobalMemory;
    misplaced.scope_id = "global".to_string();
    misplaced.sensitivity = Sensitivity::Restricted;
    misplaced.expires_at = Some(400);
    assert_eq!(
        export_decision(&misplaced, "project-alpha", true, 500),
        ExportDecision::ExcludedQuarantined
    );
    let mut expired = base.clone();
    expired.expires_at = Some(500);
    expired.sensitivity = Sensitivity::Restricted;
    assert_eq!(
        export_decision(&expired, "project-alpha", true, 500),
        ExportDecision::ExcludedExpired
    );
    let mut restricted = base.clone();
    restricted.sensitivity = Sensitivity::Restricted;
    assert_eq!(
        export_decision(&restricted, "project-alpha", true, 500),
        ExportDecision::ExcludedRestricted
    );
    let mut sensitive = base.clone();
    sensitive.sensitivity = Sensitivity::Sensitive;
    assert_eq!(
        export_decision(&sensitive, "project-alpha", false, 500),
        ExportDecision::ExcludedSensitive
    );
    assert_eq!(
        export_decision(&sensitive, "project-alpha", true, 500),
        ExportDecision::Included
    );
    assert!(!analytics_sharing_enabled(true, true));
    assert!(!analytics_sharing_enabled(false, false));
    assert!(analytics_sharing_enabled(false, true));

    let mut verified = base.clone();
    verified.knowledge_id = "exp-a".to_string();
    let mut unverified = base.clone();
    unverified.knowledge_id = "exp-b".to_string();
    unverified.layer = KnowledgeLayer::RetainedArtifact;
    unverified.verification = VerificationStatus::Unverified;
    let mut stale = base.clone();
    stale.knowledge_id = "exp-c".to_string();
    stale.layer = KnowledgeLayer::RetainedTaskState;
    stale.verification = VerificationStatus::Stale;
    let mut contradicted = base.clone();
    contradicted.knowledge_id = "exp-d".to_string();
    contradicted.layer = KnowledgeLayer::TemporarySessionContext;
    contradicted.verification = VerificationStatus::Contradicted;
    sensitive.knowledge_id = "exp-e".to_string();
    let mut other = record("project-beta", "exp-f", "Other", "other body");
    other.created_at = 100;
    other.updated_at = 100;
    let records = vec![verified, unverified, stale, contradicted, sensitive, other];
    let counts = count_aggregate_records(&records, "project-alpha", 500);
    assert_eq!(counts.total_records, 4);
    assert_eq!(counts.by_layer, [0, 1, 1, 1, 0, 1]);
    assert_eq!(counts.verified_records, 1);
    assert_eq!(counts.unverified_records, 1);
    assert_eq!(counts.stale_records, 1);
    assert_eq!(counts.contradicted_records, 1);
    assert!(!counts.is_zero());
    let mut totals = AggregateCounts::default();
    assert!(totals.is_zero());
    totals.add(&counts);
    totals.add(&counts);
    assert_eq!(totals.total_records, 8);
    assert_eq!(totals.by_layer, [0, 2, 2, 2, 0, 2]);
    assert_eq!(totals.verified_records, 2);
    assert_eq!(totals.contradicted_records, 2);
}
