//! WP08 scope-before-search retrieval: combined exact, full-text, symbol,
//! dependency, metadata, recent-change, artifact and decision retrieval with
//! deterministic deduplication, ranking and budget, plus a local-only optional
//! semantic mode that never issues an external request.
//!
//! Pure and deterministic: no wall-clock read, no sleep, no network.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::KnowledgeError;
use crate::index::{
    IndexEntry, IndexEntryKind, MAX_INDEX_FILE_BYTES, extract_diagnostics,
    is_index_reference_token, validate_project_snapshot,
};
use crate::model::{
    KnowledgeLayer, KnowledgeRecord, MAX_KNOWLEDGE_TOKEN_CHARS, MemoryKind, Sensitivity,
    VerificationStatus, experience_age_expired, experience_source_invalid, is_knowledge_token,
    is_quarantined_for_scope, validate_source_path,
};

pub const MAX_SEARCH_QUERY_CHARS: usize = 512;
pub const MAX_SEARCH_TERMS: usize = 16;
pub const MAX_SEARCH_RESULTS: usize = 32;
pub const MAX_SEARCH_TOKEN_BUDGET: u32 = 100_000;
pub const MIN_SEARCH_TOKEN_BUDGET: u32 = 64;
pub const MAX_SEARCH_EXCERPT_CHARS: usize = 200;
pub const MAX_SEARCH_RECENT_PATHS: usize = 512;
pub const SEARCH_LABEL: &str = "fixture_estimate";
pub const SEARCH_SEMANTIC_LABEL: &str = "fixture_semantic_scorer";

/// Injected deterministic semantic scorer boundary (Round 19 Q259). The
/// semantic retrieval kind is exercised only through an injected scorer; no
/// model, embedding file, download or network request is used.
pub trait SemanticScorer {
    /// Returns a bounded relevance score (0..=100) for the query and candidate
    /// text, or `None` when the candidate is not semantically relevant.
    fn score(&self, query: &str, candidate: &str) -> Option<u32>;
}

/// Deterministic fixture scorer: counts normalized query-term occurrences in
/// the candidate text and scores 5 per match, capped at 100.
#[derive(Debug, Clone, Copy, Default)]
pub struct FixtureSemanticScorer;

impl SemanticScorer for FixtureSemanticScorer {
    fn score(&self, query: &str, candidate: &str) -> Option<u32> {
        let terms = query_terms(query);
        let lower = candidate.to_lowercase();
        let matches = terms
            .iter()
            .map(|term| count_occurrences(&lower, term))
            .fold(0u32, |total, value| total.saturating_add(value));
        if matches == 0 {
            None
        } else {
            Some(matches.saturating_mul(5).min(100))
        }
    }
}

pub const RETRIEVAL_KIND_ORDER: [RetrievalKind; 9] = [
    RetrievalKind::Exact,
    RetrievalKind::FullText,
    RetrievalKind::Symbol,
    RetrievalKind::Dependency,
    RetrievalKind::Semantic,
    RetrievalKind::Metadata,
    RetrievalKind::RecentChange,
    RetrievalKind::Artifact,
    RetrievalKind::Decision,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetrievalKind {
    Exact,
    FullText,
    Symbol,
    Dependency,
    Semantic,
    Metadata,
    RecentChange,
    Artifact,
    Decision,
}

impl RetrievalKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::FullText => "full_text",
            Self::Symbol => "symbol",
            Self::Dependency => "dependency",
            Self::Semantic => "semantic",
            Self::Metadata => "metadata",
            Self::RecentChange => "recent_change",
            Self::Artifact => "artifact",
            Self::Decision => "decision",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchScope {
    pub project_id: String,
    pub task_id: Option<String>,
    pub phase: Option<String>,
    pub language: Option<String>,
    pub role: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetadataFilter {
    pub language: Option<String>,
    pub path_prefix: Option<String>,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    pub tests_only: bool,
    pub changed_only: bool,
    pub pending_edit_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchRequest {
    pub scope: SearchScope,
    pub query: String,
    pub kinds: Vec<RetrievalKind>,
    pub max_results: usize,
    pub token_budget: u32,
    pub metadata: MetadataFilter,
    pub recent_change_paths: Vec<String>,
    pub semantic_enabled: bool,
    pub include_global_memory: bool,
    pub authorized_sensitive: bool,
    pub now_unix_seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkippedMode {
    pub kind: RetrievalKind,
    pub reason: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetrievalHit {
    pub project_id: String,
    pub entry_id: Option<String>,
    pub knowledge_id: Option<String>,
    pub kind: RetrievalKind,
    pub matched_kinds: Vec<RetrievalKind>,
    pub path: Option<String>,
    pub line: Option<u32>,
    pub symbol: Option<String>,
    pub signature: Option<String>,
    pub citation: String,
    pub excerpt: String,
    pub score: i32,
    pub pending_edit: bool,
    pub is_test: bool,
    pub revision: Option<String>,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    pub content_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchResponse {
    pub project_id: String,
    pub hits: Vec<RetrievalHit>,
    pub skipped_modes: Vec<SkippedMode>,
    pub quarantined_count: usize,
    pub skipped_global_count: usize,
    pub skipped_expired_count: usize,
    pub skipped_sensitive_count: usize,
    pub skipped_restricted_count: usize,
    pub skipped_unverified_experience_count: usize,
    pub skipped_stale_experience_count: usize,
    pub deduplicated_count: usize,
    pub budget_exhausted: bool,
    pub result_limit_reached: bool,
    pub estimated_tokens: u32,
    pub max_results: usize,
    pub token_budget: u32,
    pub external_requests_issued: u32,
    pub semantic_enabled: bool,
    pub semantic_label: &'static str,
    pub label: &'static str,
}

fn input_error() -> KnowledgeError {
    KnowledgeError::Rule("knowledge_input")
}

pub fn estimate_tokens(bytes: usize) -> u32 {
    let tokens = bytes.div_ceil(4).max(1);
    u32::try_from(tokens).unwrap_or(u32::MAX)
}

fn is_language_filter(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 32
        && value
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
}

fn query_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in query.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            current.push(ch.to_ascii_lowercase());
        } else if !current.is_empty() {
            if current.len() >= 2 && !terms.contains(&current) {
                terms.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
        }
    }
    if current.len() >= 2 && !terms.contains(&current) {
        terms.push(current);
    }
    if terms.is_empty() {
        let fallback = query.trim().to_lowercase();
        if !fallback.is_empty() {
            terms.push(fallback);
        }
    }
    terms.truncate(MAX_SEARCH_TERMS);
    terms
}

fn truncate_chars(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

fn matching_line(content: &str, term: &str) -> Option<(u32, String)> {
    for (index, line) in content.lines().enumerate() {
        if line.to_lowercase().contains(term) {
            let line_number = u32::try_from(index + 1).unwrap_or(u32::MAX);
            return Some((
                line_number,
                truncate_chars(line.trim(), MAX_SEARCH_EXCERPT_CHARS),
            ));
        }
    }
    None
}

fn count_occurrences(haystack: &str, needle: &str) -> u32 {
    if needle.is_empty() {
        return 0;
    }
    u32::try_from(haystack.matches(needle).count()).unwrap_or(u32::MAX)
}

fn validate_request(
    request: &SearchRequest,
    changed_paths: &[String],
) -> Result<(), KnowledgeError> {
    if !is_knowledge_token(&request.scope.project_id, MAX_KNOWLEDGE_TOKEN_CHARS) {
        return Err(KnowledgeError::Rule("knowledge_scope_missing"));
    }
    for optional in [
        &request.scope.task_id,
        &request.scope.phase,
        &request.scope.language,
        &request.scope.role,
    ] {
        if let Some(value) = optional
            && !is_knowledge_token(value, MAX_KNOWLEDGE_TOKEN_CHARS)
        {
            return Err(input_error());
        }
    }
    let query = request.query.trim();
    if query.is_empty()
        || query.chars().count() > MAX_SEARCH_QUERY_CHARS
        || query.chars().any(|c| c.is_control())
    {
        return Err(input_error());
    }
    if request.kinds.is_empty()
        || request.kinds.len() > RETRIEVAL_KIND_ORDER.len()
        || request
            .kinds
            .iter()
            .enumerate()
            .any(|(index, kind)| request.kinds[..index].contains(kind))
    {
        return Err(input_error());
    }
    if !(1..=MAX_SEARCH_RESULTS).contains(&request.max_results)
        || !(MIN_SEARCH_TOKEN_BUDGET..=MAX_SEARCH_TOKEN_BUDGET).contains(&request.token_budget)
    {
        return Err(input_error());
    }
    if request.recent_change_paths.len() > MAX_SEARCH_RECENT_PATHS
        || request
            .recent_change_paths
            .iter()
            .any(|path| !validate_source_path(path))
    {
        return Err(input_error());
    }
    if let Some(language) = &request.metadata.language
        && !is_language_filter(language)
    {
        return Err(input_error());
    }
    for optional in [&request.metadata.branch, &request.metadata.worktree] {
        if let Some(value) = optional
            && !is_index_reference_token(value, MAX_KNOWLEDGE_TOKEN_CHARS)
        {
            return Err(input_error());
        }
    }
    if request.recent_change_paths.len() + changed_paths.len() > MAX_SEARCH_RECENT_PATHS
        || changed_paths.iter().any(|path| !validate_source_path(path))
    {
        return Err(input_error());
    }
    if let Some(prefix) = &request.metadata.path_prefix
        && !validate_source_path(prefix.trim_end_matches('/'))
    {
        return Err(input_error());
    }
    Ok(())
}

fn metadata_allows(
    entry: &IndexEntry,
    filter: &MetadataFilter,
    scope: &SearchScope,
    recent: &BTreeSet<&str>,
) -> bool {
    if let Some(language) = &filter.language
        && &entry.language != language
    {
        return false;
    }
    if let Some(language) = &scope.language
        && &entry.language != language
    {
        return false;
    }
    if let Some(branch) = &filter.branch
        && &entry.branch != branch
    {
        return false;
    }
    if let Some(worktree) = &filter.worktree
        && &entry.worktree != worktree
    {
        return false;
    }
    if let Some(prefix) = &filter.path_prefix {
        let trimmed = prefix.trim_end_matches('/');
        if entry.path != trimmed && !entry.path.starts_with(&format!("{trimmed}/")) {
            return false;
        }
    }
    if filter.tests_only && !entry.is_test {
        return false;
    }
    if filter.changed_only && !recent.contains(entry.path.as_str()) {
        return false;
    }
    if filter.pending_edit_only && !entry.pending_edit {
        return false;
    }
    true
}

struct EntryCandidate {
    entry_id: String,
    knowledge_id: Option<String>,
    project_id: String,
    kind: RetrievalKind,
    matched_kinds: Vec<RetrievalKind>,
    path: Option<String>,
    line: Option<u32>,
    symbol: Option<String>,
    signature: Option<String>,
    citation: String,
    excerpt: String,
    score: i32,
    pending_edit: bool,
    is_test: bool,
    revision: String,
    branch: String,
    worktree: String,
    content_sha256: Option<String>,
}

fn score_entry(
    entry: &IndexEntry,
    request: &SearchRequest,
    terms: &[String],
    recent: &BTreeSet<&str>,
    semantic_scorer: Option<&dyn SemanticScorer>,
) -> Option<EntryCandidate> {
    let query = request.query.trim().to_lowercase();
    let content_lower = entry.content.to_lowercase();
    let path_lower = entry.path.to_lowercase();
    let symbol_lower = entry.symbol_name.as_deref().unwrap_or("").to_lowercase();
    let mut matched: Vec<RetrievalKind> = Vec::new();
    let mut best_score = 0i32;
    let mut best_excerpt = String::new();
    let mut best_line = entry.line;

    for kind in &request.kinds {
        let mut evaluate = |score: i32| {
            best_score = best_score.max(score);
        };
        match kind {
            RetrievalKind::Exact => {
                let hits = path_lower == query
                    || path_lower.ends_with(&format!("/{query}"))
                    || (!symbol_lower.is_empty() && symbol_lower == query);
                if hits {
                    matched.push(*kind);
                    evaluate(100);
                    if best_excerpt.is_empty() {
                        best_excerpt = truncate_chars(
                            entry.signature.as_deref().unwrap_or(&entry.path),
                            MAX_SEARCH_EXCERPT_CHARS,
                        );
                    }
                }
            }
            RetrievalKind::Semantic => {
                let Some(scorer) = semantic_scorer else {
                    continue;
                };
                let score = scorer
                    .score(request.query.as_str(), &entry.content)
                    .or_else(|| scorer.score(request.query.as_str(), &entry.path))
                    .map(|value| value.min(100))
                    .unwrap_or(0);
                if score == 0 {
                    continue;
                }
                matched.push(*kind);
                evaluate(i32::try_from(score).unwrap_or(100));
                if best_excerpt.is_empty() {
                    best_excerpt = truncate_chars(
                        &entry.signature.clone().unwrap_or(entry.content.clone()),
                        MAX_SEARCH_EXCERPT_CHARS,
                    );
                }
            }
            RetrievalKind::FullText | RetrievalKind::RecentChange => {
                let mut matches = 0u32;
                let mut first_line: Option<(u32, String)> = None;
                for term in terms {
                    let found = count_occurrences(&content_lower, term)
                        .saturating_add(count_occurrences(&path_lower, term));
                    if found > 0 {
                        matches = matches.saturating_add(found);
                        if first_line.is_none() {
                            first_line = matching_line(&entry.content, term)
                                .or_else(|| Some((entry.line.unwrap_or(1), entry.path.clone())));
                        }
                    }
                }
                if matches == 0 {
                    continue;
                }
                if *kind == RetrievalKind::RecentChange
                    && !(entry.pending_edit || recent.contains(entry.path.as_str()))
                {
                    continue;
                }
                matched.push(*kind);
                let score = match kind {
                    RetrievalKind::FullText => i32::try_from(matches.min(10)).unwrap_or(10) * 10,
                    _ => 50,
                };
                evaluate(score);
                if let Some((line, excerpt)) = first_line
                    && (best_excerpt.is_empty() || score >= best_score)
                {
                    best_line = Some(line);
                    best_excerpt = excerpt;
                }
            }
            RetrievalKind::Symbol => {
                if entry.kind != IndexEntryKind::Symbol {
                    continue;
                }
                let matched_symbol = !symbol_lower.is_empty()
                    && (symbol_lower == query
                        || terms.iter().any(|term| symbol_lower.contains(term)));
                if matched_symbol {
                    matched.push(*kind);
                    evaluate(60);
                    if best_excerpt.is_empty() {
                        best_excerpt = truncate_chars(
                            entry.signature.as_deref().unwrap_or(&entry.content),
                            MAX_SEARCH_EXCERPT_CHARS,
                        );
                    }
                }
            }
            RetrievalKind::Dependency => {
                if let Some(import) = entry.imports.iter().find(|import| {
                    let lower = import.to_lowercase();
                    terms.iter().any(|term| lower.contains(term)) || lower.contains(&query)
                }) {
                    matched.push(*kind);
                    evaluate(40);
                    if best_excerpt.is_empty() {
                        best_excerpt = truncate_chars(import, MAX_SEARCH_EXCERPT_CHARS);
                    }
                }
            }
            RetrievalKind::Metadata => {
                let metadata_match = terms.iter().any(|term| {
                    entry.language.to_lowercase().contains(term)
                        || entry.branch.to_lowercase().contains(term)
                        || entry.worktree.to_lowercase().contains(term)
                        || (entry.is_test && term == "test")
                        || (entry.pending_edit && term == "pending")
                });
                if metadata_match {
                    matched.push(*kind);
                    evaluate(30);
                    if best_excerpt.is_empty() {
                        best_excerpt = truncate_chars(&entry.citation, MAX_SEARCH_EXCERPT_CHARS);
                    }
                }
            }
            RetrievalKind::Artifact | RetrievalKind::Decision => {}
        }
    }
    if matched.is_empty() {
        return None;
    }
    let kind = RETRIEVAL_KIND_ORDER
        .into_iter()
        .find(|kind| matched.contains(kind))
        .unwrap_or(RetrievalKind::FullText);
    matched.sort();
    Some(EntryCandidate {
        entry_id: entry.entry_id.clone(),
        knowledge_id: None,
        project_id: entry.project_id.clone(),
        kind,
        matched_kinds: matched,
        path: Some(entry.path.clone()),
        line: best_line,
        symbol: entry.symbol_name.clone(),
        signature: entry.signature.clone(),
        citation: entry.citation.clone(),
        excerpt: if best_excerpt.is_empty() {
            truncate_chars(&entry.path, MAX_SEARCH_EXCERPT_CHARS)
        } else {
            best_excerpt
        },
        score: best_score,
        pending_edit: entry.pending_edit,
        is_test: entry.is_test,
        revision: entry.revision.clone(),
        branch: entry.branch.clone(),
        worktree: entry.worktree.clone(),
        content_sha256: Some(entry.content_sha256.clone()),
    })
}

fn score_record(
    record: &KnowledgeRecord,
    request: &SearchRequest,
    terms: &[String],
) -> Option<EntryCandidate> {
    let wanted_kind = match record.layer {
        KnowledgeLayer::RetainedArtifact if request.kinds.contains(&RetrievalKind::Artifact) => {
            RetrievalKind::Artifact
        }
        KnowledgeLayer::ProjectKnowledge | KnowledgeLayer::GlobalMemory
            if request.kinds.contains(&RetrievalKind::Decision) =>
        {
            RetrievalKind::Decision
        }
        _ => return None,
    };
    let title_lower = record.title.to_lowercase();
    let content_lower = record.content.to_lowercase();
    let mut matches = 0u32;
    let mut matching_excerpt = None;
    for term in terms {
        let found = count_occurrences(&title_lower, term)
            .saturating_add(count_occurrences(&content_lower, term));
        if found > 0 {
            matches = matches.saturating_add(found);
            if matching_excerpt.is_none() {
                matching_excerpt = matching_line(&record.content, term)
                    .or_else(|| Some((1, truncate_chars(&record.title, MAX_SEARCH_EXCERPT_CHARS))));
            }
        }
    }
    if matches == 0 {
        return None;
    }
    let score = match wanted_kind {
        RetrievalKind::Artifact => 45 + i32::try_from(matches.min(10)).unwrap_or(10) * 5,
        _ => 55 + i32::try_from(matches.min(10)).unwrap_or(10) * 5,
    };
    let excerpt = matching_excerpt
        .map(|(_, excerpt)| excerpt)
        .unwrap_or_else(|| truncate_chars(&record.title, MAX_SEARCH_EXCERPT_CHARS));
    Some(EntryCandidate {
        entry_id: String::new(),
        knowledge_id: Some(record.knowledge_id.clone()),
        project_id: record.project_id.clone(),
        kind: wanted_kind,
        matched_kinds: vec![wanted_kind],
        path: record.sources.first().map(|source| source.path.clone()),
        line: None,
        symbol: None,
        signature: None,
        citation: format!("knowledge:{}", record.knowledge_id),
        excerpt,
        score,
        pending_edit: false,
        is_test: false,
        revision: record.revision.to_string(),
        branch: String::new(),
        worktree: String::new(),
        content_sha256: None,
    })
}

/// Runs scope-before-search retrieval. Project scope is validated before any
/// entry or record is scored; entries and records belonging to another project
/// are quarantined and can never appear in the response. Semantic retrieval is
/// skipped with `semantic_disabled` when disabled and with
/// `semantic_scorer_missing` when enabled without an injected scorer; an
/// injected deterministic scorer stays local with zero external requests.
pub fn search_knowledge(
    entries: &[IndexEntry],
    records: &[KnowledgeRecord],
    request: &SearchRequest,
    changed_paths: &[String],
) -> Result<SearchResponse, KnowledgeError> {
    search_knowledge_with_scorer(entries, records, request, changed_paths, None)
}

/// Same scope-before-search retrieval with an optional injected deterministic
/// semantic scorer. No model, embedding, vector or network boundary exists.
pub fn search_knowledge_with_scorer(
    entries: &[IndexEntry],
    records: &[KnowledgeRecord],
    request: &SearchRequest,
    changed_paths: &[String],
    semantic_scorer: Option<&dyn SemanticScorer>,
) -> Result<SearchResponse, KnowledgeError> {
    validate_request(request, changed_paths)?;
    let terms = query_terms(&request.query);
    let mut recent: BTreeSet<&str> = changed_paths.iter().map(String::as_str).collect();
    for path in &request.recent_change_paths {
        recent.insert(path.as_str());
    }
    let mut skipped_modes: Vec<SkippedMode> = Vec::new();
    let mut kinds: Vec<RetrievalKind> = request
        .kinds
        .iter()
        .copied()
        .filter(|kind| {
            if *kind != RetrievalKind::Semantic {
                return true;
            }
            if !request.semantic_enabled {
                skipped_modes.push(SkippedMode {
                    kind: RetrievalKind::Semantic,
                    reason: "semantic_disabled",
                });
                return false;
            }
            if semantic_scorer.is_none() {
                skipped_modes.push(SkippedMode {
                    kind: RetrievalKind::Semantic,
                    reason: "semantic_scorer_missing",
                });
                return false;
            }
            true
        })
        .collect();
    kinds.sort_by_key(|kind| {
        RETRIEVAL_KIND_ORDER
            .iter()
            .position(|ordered| ordered == kind)
            .unwrap_or(usize::MAX)
    });
    let effective_request = SearchRequest {
        kinds: kinds.clone(),
        ..request.clone()
    };
    let mut candidates: Vec<EntryCandidate> = Vec::new();
    let mut quarantined_count = 0usize;
    let mut skipped_global_count = 0usize;
    let mut skipped_expired_count = 0usize;
    let mut skipped_sensitive_count = 0usize;
    let mut skipped_restricted_count = 0usize;
    let mut skipped_unverified_experience_count = 0usize;
    let mut skipped_stale_experience_count = 0usize;
    for entry in entries {
        if entry.project_id != request.scope.project_id {
            quarantined_count += 1;
            continue;
        }
        if !metadata_allows(entry, &request.metadata, &request.scope, &recent) {
            continue;
        }
        if let Some(candidate) =
            score_entry(entry, &effective_request, &terms, &recent, semantic_scorer)
        {
            candidates.push(candidate);
        }
    }
    for record in records {
        if is_quarantined_for_scope(record, &request.scope.project_id) {
            quarantined_count += 1;
            continue;
        }
        if record.layer == KnowledgeLayer::GlobalMemory && !request.include_global_memory {
            skipped_global_count += 1;
            continue;
        }
        if record
            .expires_at
            .is_some_and(|expires_at| expires_at <= request.now_unix_seconds)
        {
            skipped_expired_count += 1;
            continue;
        }
        if record.sensitivity == Sensitivity::Restricted {
            skipped_restricted_count += 1;
            continue;
        }
        if record.sensitivity == Sensitivity::Sensitive && !request.authorized_sensitive {
            skipped_sensitive_count += 1;
            continue;
        }
        if record.memory_kind == MemoryKind::Experience {
            match record.verification {
                VerificationStatus::Verified => {}
                VerificationStatus::Stale => {
                    skipped_stale_experience_count += 1;
                    continue;
                }
                VerificationStatus::Unverified | VerificationStatus::Contradicted => {
                    skipped_unverified_experience_count += 1;
                    continue;
                }
            }
            if record.experience.is_none()
                || experience_source_invalid(record, entries)
                || experience_age_expired(record, request.now_unix_seconds)
            {
                skipped_stale_experience_count += 1;
                continue;
            }
        }
        if let Some(candidate) = score_record(record, &effective_request, &terms) {
            candidates.push(candidate);
        }
    }
    let candidate_count = candidates.len();
    let dedup_key = |candidate: &EntryCandidate| -> String {
        if let Some(knowledge_id) = &candidate.knowledge_id {
            format!(
                "K{}:{}|{}:{}",
                candidate.project_id.len(),
                candidate.project_id,
                knowledge_id.len(),
                knowledge_id
            )
        } else {
            format!(
                "E{}:{}|{}:{}|{}:{}|{}",
                candidate.project_id.len(),
                candidate.project_id,
                candidate.branch.len(),
                candidate.branch,
                candidate.worktree.len(),
                candidate.worktree,
                candidate.entry_id
            )
        }
    };
    candidates.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| dedup_key(a).cmp(&dedup_key(b)))
            .then_with(|| a.kind.cmp(&b.kind))
    });
    let mut merged: Vec<EntryCandidate> = Vec::new();
    for candidate in candidates {
        let key = dedup_key(&candidate);
        if let Some(existing) = merged.iter_mut().find(|item| dedup_key(item) == key) {
            for kind in &candidate.matched_kinds {
                if !existing.matched_kinds.contains(kind) {
                    existing.matched_kinds.push(*kind);
                }
            }
            existing.matched_kinds.sort();
            existing.matched_kinds.dedup();
            continue;
        }
        merged.push(candidate);
    }
    merged.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| dedup_key(a).cmp(&dedup_key(b)))
            .then_with(|| a.kind.cmp(&b.kind))
    });
    let deduplicated_count = candidate_count.saturating_sub(merged.len());
    let mut hits: Vec<RetrievalHit> = Vec::new();
    let mut estimated_tokens = 0u32;
    let mut budget_exhausted = false;
    let mut result_limit_reached = false;
    for candidate in merged {
        let tokens = estimate_tokens(candidate.excerpt.len().max(1));
        if hits.len() >= request.max_results {
            result_limit_reached = true;
            break;
        }
        if estimated_tokens.saturating_add(tokens) > request.token_budget {
            budget_exhausted = true;
            break;
        }
        estimated_tokens = estimated_tokens.saturating_add(tokens);
        hits.push(RetrievalHit {
            project_id: candidate.project_id,
            entry_id: if candidate.entry_id.is_empty() {
                None
            } else {
                Some(candidate.entry_id)
            },
            knowledge_id: candidate.knowledge_id,
            kind: candidate.kind,
            matched_kinds: candidate.matched_kinds,
            path: candidate.path,
            line: candidate.line,
            symbol: candidate.symbol,
            signature: candidate.signature,
            citation: candidate.citation,
            excerpt: candidate.excerpt,
            score: candidate.score,
            pending_edit: candidate.pending_edit,
            is_test: candidate.is_test,
            revision: if candidate.revision.is_empty() {
                None
            } else {
                Some(candidate.revision)
            },
            branch: if candidate.branch.is_empty() {
                None
            } else {
                Some(candidate.branch)
            },
            worktree: if candidate.worktree.is_empty() {
                None
            } else {
                Some(candidate.worktree)
            },
            content_sha256: candidate.content_sha256,
        });
    }
    Ok(SearchResponse {
        project_id: request.scope.project_id.clone(),
        hits,
        skipped_modes,
        quarantined_count,
        skipped_global_count,
        skipped_expired_count,
        skipped_sensitive_count,
        skipped_restricted_count,
        skipped_unverified_experience_count,
        skipped_stale_experience_count,
        deduplicated_count,
        budget_exhausted,
        result_limit_reached,
        estimated_tokens,
        max_results: request.max_results,
        token_budget: request.token_budget,
        external_requests_issued: 0,
        semantic_enabled: request.semantic_enabled,
        semantic_label: if !request.semantic_enabled {
            "disabled"
        } else if semantic_scorer.is_some() {
            SEARCH_SEMANTIC_LABEL
        } else {
            "semantic_unavailable"
        },
        label: SEARCH_LABEL,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CitationRef {
    pub path: String,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolRef {
    pub path: String,
    pub line: u32,
    pub symbol_kind: String,
    pub name: String,
    pub signature: String,
    pub citation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolImpact {
    pub project_id: String,
    pub symbol_name: String,
    pub definitions: Vec<SymbolRef>,
    pub references: Vec<CitationRef>,
    pub reference_count: u32,
    pub tests: Vec<CitationRef>,
    pub imports: Vec<String>,
    pub diagnostics: Vec<String>,
    pub changed_files: Vec<String>,
}

/// Deterministic impact summary for one symbol: definitions, callers,
/// references, tests, imports, diagnostics and recent changes, scoped to one
/// project. Entries of other projects are ignored.
pub fn symbol_impact(
    entries: &[IndexEntry],
    project_id: &str,
    symbol_name: &str,
) -> Result<SymbolImpact, KnowledgeError> {
    if !is_knowledge_token(project_id, MAX_KNOWLEDGE_TOKEN_CHARS)
        || !is_knowledge_token(symbol_name, MAX_KNOWLEDGE_TOKEN_CHARS)
    {
        return Err(input_error());
    }
    let mut definitions: Vec<SymbolRef> = Vec::new();
    let mut references: Vec<CitationRef> = Vec::new();
    let mut tests: Vec<CitationRef> = Vec::new();
    let mut imports: Vec<String> = Vec::new();
    let mut diagnostics: Vec<String> = Vec::new();
    let mut changed_files: Vec<String> = Vec::new();
    let mut reference_count = 0u32;
    let mut scoped: Vec<&IndexEntry> = entries
        .iter()
        .filter(|entry| entry.project_id == project_id)
        .collect();
    scoped.sort_by(|a, b| a.entry_id.cmp(&b.entry_id));
    for entry in scoped.iter().copied() {
        if entry.kind == IndexEntryKind::Symbol && entry.symbol_name.as_deref() == Some(symbol_name)
        {
            definitions.push(SymbolRef {
                path: entry.path.clone(),
                line: entry.line.unwrap_or(1),
                symbol_kind: entry
                    .symbol_kind
                    .clone()
                    .unwrap_or_else(|| "unknown".to_string()),
                name: symbol_name.to_string(),
                signature: entry.signature.clone().unwrap_or_default(),
                citation: entry.citation.clone(),
            });
        }
        for import in &entry.imports {
            if import.contains(symbol_name) && !imports.contains(import) {
                imports.push(import.clone());
            }
        }
        if entry.kind == IndexEntryKind::File {
            for (index, line) in entry.content.lines().enumerate() {
                if !line.contains(symbol_name) {
                    continue;
                }
                let line_number = u32::try_from(index + 1).unwrap_or(u32::MAX);
                let is_definition_line = definitions.iter().any(|definition| {
                    definition.path == entry.path && definition.line == line_number
                });
                if is_definition_line {
                    continue;
                }
                reference_count = reference_count.saturating_add(1);
                let reference = CitationRef {
                    path: entry.path.clone(),
                    line: line_number,
                };
                if !references.contains(&reference) {
                    references.push(reference.clone());
                }
                if entry.is_test && !tests.contains(&reference) {
                    tests.push(reference);
                }
            }
            if entry.pending_edit
                && entry.content.contains(symbol_name)
                && !changed_files.contains(&entry.path)
            {
                changed_files.push(entry.path.clone());
            }
            for diagnostic in extract_diagnostics(&entry.content) {
                if entry.content.contains(symbol_name) && !diagnostics.contains(&diagnostic) {
                    diagnostics.push(diagnostic);
                }
            }
        }
    }
    references.sort_by(|a, b| (a.path.as_str(), a.line).cmp(&(b.path.as_str(), b.line)));
    tests.sort_by(|a, b| (a.path.as_str(), a.line).cmp(&(b.path.as_str(), b.line)));
    imports.sort();
    diagnostics.truncate(16);
    changed_files.sort();
    Ok(SymbolImpact {
        project_id: project_id.to_string(),
        symbol_name: symbol_name.to_string(),
        definitions,
        references,
        reference_count,
        tests,
        imports,
        diagnostics,
        changed_files,
    })
}

/// Validates that indexed fixtures stay within the snapshot content bound.
pub fn validate_indexed_content_bound(content: &str) -> bool {
    content.len() <= MAX_INDEX_FILE_BYTES
}

/// Convenience helper for callers preparing a snapshot from parsed files.
pub fn validate_snapshot_bound(snapshot: &crate::index::ProjectSnapshot) -> bool {
    validate_project_snapshot(snapshot).is_ok()
}
