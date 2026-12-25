//! WP08 slice 5: WP10-facing index and retrieval telemetry boundary.
//!
//! Pure deterministic draft validation, retrieval-draft derivation, checked
//! summary aggregation and the fixed semantic-backend status probe. Payloads
//! carry counts, labels and flags only: never query text, excerpts, titles,
//! content, paths or sources. No provider, model, embedding, vector or network
//! call exists here.

use serde::{Deserialize, Serialize};

use crate::KnowledgeError;
use crate::index::is_index_reference_token;
use crate::model::{MAX_KNOWLEDGE_TOKEN_CHARS, is_knowledge_token};
use crate::retrieval::{
    MAX_SEARCH_QUERY_CHARS, MAX_SEARCH_RESULTS, MAX_SEARCH_TOKEN_BUDGET, MIN_SEARCH_TOKEN_BUDGET,
    RETRIEVAL_KIND_ORDER, RetrievalKind, SEARCH_SEMANTIC_LABEL, SearchRequest, SearchResponse,
};

pub const MAX_TELEMETRY_COUNT: u32 = 1_000_000_000;
pub const MAX_KNOWLEDGE_TELEMETRY_LIST: u32 = 256;
pub const MAX_TELEMETRY_REF_CHARS: usize = 128;
pub const SEMANTIC_SCORER_MODE_FIXTURE_ONLY: &str = "fixture_only";
pub const SEMANTIC_UNAVAILABLE_LABEL: &str = "semantic_unavailable";

fn input_error() -> KnowledgeError {
    KnowledgeError::Rule("knowledge_input")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexTelemetryAction {
    Index,
    Rebuild,
    Prune,
    Freshness,
}

impl IndexTelemetryAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Index => "index",
            Self::Rebuild => "rebuild",
            Self::Prune => "prune",
            Self::Freshness => "freshness",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "index" => Some(Self::Index),
            "rebuild" => Some(Self::Rebuild),
            "prune" => Some(Self::Prune),
            "freshness" => Some(Self::Freshness),
            _ => None,
        }
    }
}

pub const INDEX_TELEMETRY_ACTION_ORDER: [IndexTelemetryAction; 4] = [
    IndexTelemetryAction::Index,
    IndexTelemetryAction::Rebuild,
    IndexTelemetryAction::Prune,
    IndexTelemetryAction::Freshness,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetrievalSemanticState {
    Disabled,
    ScorerMissing,
    FixtureSemanticScorer,
}

impl RetrievalSemanticState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::ScorerMissing => "scorer_missing",
            Self::FixtureSemanticScorer => "fixture_semantic_scorer",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "disabled" => Some(Self::Disabled),
            "scorer_missing" => Some(Self::ScorerMissing),
            "fixture_semantic_scorer" => Some(Self::FixtureSemanticScorer),
            _ => None,
        }
    }
}

pub const RETRIEVAL_SEMANTIC_STATE_ORDER: [RetrievalSemanticState; 3] = [
    RetrievalSemanticState::Disabled,
    RetrievalSemanticState::ScorerMissing,
    RetrievalSemanticState::FixtureSemanticScorer,
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexTelemetryDraft {
    pub project_id: String,
    pub task_id: Option<String>,
    pub branch: String,
    pub worktree: String,
    pub action: IndexTelemetryAction,
    pub entry_count: u32,
    pub file_count: u32,
    pub symbol_count: u32,
    pub exclusion_count: u32,
    pub invalidation_count: u32,
    pub fresh: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetrievalTelemetryDraft {
    pub project_id: String,
    pub task_id: Option<String>,
    pub query_length: u32,
    pub kinds: Vec<RetrievalKind>,
    pub returned_count: u32,
    pub estimated_tokens: u32,
    pub token_budget: u32,
    pub max_results: u32,
    pub skipped_quarantined_count: u32,
    pub skipped_global_count: u32,
    pub skipped_expired_count: u32,
    pub skipped_sensitive_count: u32,
    pub skipped_restricted_count: u32,
    pub deduplicated_count: u32,
    pub budget_exhausted: bool,
    pub result_limit_reached: bool,
    pub authorized_sensitive: bool,
    pub semantic_state: RetrievalSemanticState,
    pub external_requests_issued: u32,
}

fn validate_identity_and_task(
    project_id: &str,
    task_id: Option<&str>,
) -> Result<(), KnowledgeError> {
    if !is_knowledge_token(project_id, MAX_KNOWLEDGE_TOKEN_CHARS) {
        return Err(input_error());
    }
    if project_id == "global" {
        return Err(KnowledgeError::Rule("knowledge_identity"));
    }
    if let Some(task_id) = task_id
        && !is_knowledge_token(task_id, MAX_KNOWLEDGE_TOKEN_CHARS)
    {
        return Err(input_error());
    }
    Ok(())
}

pub fn validate_index_telemetry_draft(draft: &IndexTelemetryDraft) -> Result<(), KnowledgeError> {
    validate_identity_and_task(&draft.project_id, draft.task_id.as_deref())?;
    if !is_index_reference_token(&draft.branch, MAX_TELEMETRY_REF_CHARS)
        || !is_index_reference_token(&draft.worktree, MAX_TELEMETRY_REF_CHARS)
    {
        return Err(input_error());
    }
    for count in [
        draft.entry_count,
        draft.file_count,
        draft.symbol_count,
        draft.exclusion_count,
        draft.invalidation_count,
    ] {
        if count > MAX_TELEMETRY_COUNT {
            return Err(input_error());
        }
    }
    match draft.action {
        IndexTelemetryAction::Freshness if draft.fresh.is_none() => return Err(input_error()),
        IndexTelemetryAction::Freshness => {}
        _ if draft.fresh.is_some() => return Err(input_error()),
        _ => {}
    }
    Ok(())
}

pub fn normalized_retrieval_kinds(kinds: &[RetrievalKind]) -> Vec<RetrievalKind> {
    RETRIEVAL_KIND_ORDER
        .into_iter()
        .filter(|ordered| kinds.contains(ordered))
        .collect()
}

pub fn validate_retrieval_telemetry_draft(
    draft: &RetrievalTelemetryDraft,
) -> Result<(), KnowledgeError> {
    validate_identity_and_task(&draft.project_id, draft.task_id.as_deref())?;
    if draft.query_length == 0 || draft.query_length > MAX_SEARCH_QUERY_CHARS as u32 {
        return Err(input_error());
    }
    if draft.kinds.is_empty() || draft.kinds.len() > RETRIEVAL_KIND_ORDER.len() {
        return Err(input_error());
    }
    let mut seen = [false; 9];
    for kind in &draft.kinds {
        let position = RETRIEVAL_KIND_ORDER
            .iter()
            .position(|ordered| ordered == kind)
            .ok_or_else(input_error)?;
        if seen[position] {
            return Err(input_error());
        }
        seen[position] = true;
    }
    if draft.token_budget < MIN_SEARCH_TOKEN_BUDGET
        || draft.token_budget > MAX_SEARCH_TOKEN_BUDGET
        || draft.max_results == 0
        || draft.max_results as usize > MAX_SEARCH_RESULTS
    {
        return Err(input_error());
    }
    for count in [
        draft.returned_count,
        draft.estimated_tokens,
        draft.skipped_quarantined_count,
        draft.skipped_global_count,
        draft.skipped_expired_count,
        draft.skipped_sensitive_count,
        draft.skipped_restricted_count,
        draft.deduplicated_count,
    ] {
        if count > MAX_TELEMETRY_COUNT {
            return Err(input_error());
        }
    }
    if draft.returned_count > draft.max_results || draft.estimated_tokens > draft.token_budget {
        return Err(input_error());
    }
    if draft.external_requests_issued != 0 {
        return Err(input_error());
    }
    Ok(())
}

fn bounded_usize(value: usize) -> Result<u32, KnowledgeError> {
    u32::try_from(value).map_err(|_| input_error())
}

/// Maps a validated search request and response to a retrieval telemetry draft
/// without copying query text, excerpts, paths or titles.
pub fn derive_retrieval_telemetry_draft(
    request: &SearchRequest,
    response: &SearchResponse,
) -> Result<RetrievalTelemetryDraft, KnowledgeError> {
    if request.scope.project_id != response.project_id {
        return Err(input_error());
    }
    let semantic_state = if !response.semantic_enabled {
        RetrievalSemanticState::Disabled
    } else if response.semantic_label == SEARCH_SEMANTIC_LABEL {
        RetrievalSemanticState::FixtureSemanticScorer
    } else if response.semantic_label == SEMANTIC_UNAVAILABLE_LABEL {
        RetrievalSemanticState::ScorerMissing
    } else {
        return Err(input_error());
    };
    let draft = RetrievalTelemetryDraft {
        project_id: request.scope.project_id.clone(),
        task_id: request.scope.task_id.clone(),
        query_length: u32::try_from(request.query.trim().chars().count())
            .map_err(|_| input_error())?,
        kinds: normalized_retrieval_kinds(&request.kinds),
        returned_count: bounded_usize(response.hits.len())?,
        estimated_tokens: response.estimated_tokens,
        token_budget: response.token_budget,
        max_results: bounded_usize(response.max_results)?,
        skipped_quarantined_count: bounded_usize(response.quarantined_count)?,
        skipped_global_count: bounded_usize(response.skipped_global_count)?,
        skipped_expired_count: bounded_usize(response.skipped_expired_count)?,
        skipped_sensitive_count: bounded_usize(response.skipped_sensitive_count)?,
        skipped_restricted_count: bounded_usize(response.skipped_restricted_count)?,
        deduplicated_count: bounded_usize(response.deduplicated_count)?,
        budget_exhausted: response.budget_exhausted,
        result_limit_reached: response.result_limit_reached,
        authorized_sensitive: request.authorized_sensitive,
        semantic_state,
        external_requests_issued: response.external_requests_issued,
    };
    validate_retrieval_telemetry_draft(&draft)?;
    Ok(draft)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexTelemetryRecord {
    pub seq: i64,
    pub project_id: String,
    pub task_id: Option<String>,
    pub branch: String,
    pub worktree: String,
    pub action: IndexTelemetryAction,
    pub entry_count: u32,
    pub file_count: u32,
    pub symbol_count: u32,
    pub exclusion_count: u32,
    pub invalidation_count: u32,
    pub fresh: Option<bool>,
    pub recorded_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetrievalTelemetryRecord {
    pub seq: i64,
    pub project_id: String,
    pub task_id: Option<String>,
    pub query_length: u32,
    pub kinds: Vec<RetrievalKind>,
    pub returned_count: u32,
    pub estimated_tokens: u32,
    pub token_budget: u32,
    pub max_results: u32,
    pub skipped_quarantined_count: u32,
    pub skipped_global_count: u32,
    pub skipped_expired_count: u32,
    pub skipped_sensitive_count: u32,
    pub skipped_restricted_count: u32,
    pub deduplicated_count: u32,
    pub budget_exhausted: bool,
    pub result_limit_reached: bool,
    pub authorized_sensitive: bool,
    pub semantic_state: RetrievalSemanticState,
    pub external_requests_issued: u32,
    pub recorded_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnowledgeTelemetryCount {
    pub label: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnowledgeTelemetrySummary {
    pub project_id: String,
    pub index_observation_count: u32,
    pub retrieval_observation_count: u32,
    pub index_entry_count_total: u32,
    pub index_file_count_total: u32,
    pub index_symbol_count_total: u32,
    pub index_exclusion_count_total: u32,
    pub index_invalidation_count_total: u32,
    pub index_fresh_observations: u32,
    pub index_stale_observations: u32,
    pub retrieval_returned_count_total: u32,
    pub retrieval_estimated_tokens_total: u32,
    pub retrieval_deduplicated_count_total: u32,
    pub retrieval_skipped_quarantined_total: u32,
    pub retrieval_skipped_global_total: u32,
    pub retrieval_skipped_expired_total: u32,
    pub retrieval_skipped_sensitive_total: u32,
    pub retrieval_skipped_restricted_total: u32,
    pub retrieval_budget_exhausted_count: u32,
    pub retrieval_result_limit_reached_count: u32,
    pub external_requests_issued_total: u32,
    pub index_actions: Vec<KnowledgeTelemetryCount>,
    pub semantic_states: Vec<KnowledgeTelemetryCount>,
}

fn add_checked(total: &mut u32, value: u32) -> Result<(), KnowledgeError> {
    *total = total
        .checked_add(value)
        .ok_or(KnowledgeError::Rule("knowledge_telemetry_overflow"))?;
    Ok(())
}

/// Aggregates all supplied project telemetry observations into the fixed-order
/// WP10 summary with checked arithmetic. Both record slices must belong to the
/// requested project.
pub fn summarize_knowledge_telemetry(
    project_id: &str,
    index_records: &[IndexTelemetryRecord],
    retrieval_records: &[RetrievalTelemetryRecord],
) -> Result<KnowledgeTelemetrySummary, KnowledgeError> {
    if !is_knowledge_token(project_id, MAX_KNOWLEDGE_TOKEN_CHARS) {
        return Err(input_error());
    }
    if project_id == "global" {
        return Err(KnowledgeError::Rule("knowledge_identity"));
    }
    let mut index_action_counts = [0u32; 4];
    let mut semantic_state_counts = [0u32; 3];
    let mut summary = KnowledgeTelemetrySummary {
        project_id: project_id.to_string(),
        index_observation_count: 0,
        retrieval_observation_count: 0,
        index_entry_count_total: 0,
        index_file_count_total: 0,
        index_symbol_count_total: 0,
        index_exclusion_count_total: 0,
        index_invalidation_count_total: 0,
        index_fresh_observations: 0,
        index_stale_observations: 0,
        retrieval_returned_count_total: 0,
        retrieval_estimated_tokens_total: 0,
        retrieval_deduplicated_count_total: 0,
        retrieval_skipped_quarantined_total: 0,
        retrieval_skipped_global_total: 0,
        retrieval_skipped_expired_total: 0,
        retrieval_skipped_sensitive_total: 0,
        retrieval_skipped_restricted_total: 0,
        retrieval_budget_exhausted_count: 0,
        retrieval_result_limit_reached_count: 0,
        external_requests_issued_total: 0,
        index_actions: Vec::new(),
        semantic_states: Vec::new(),
    };
    for record in index_records {
        if record.project_id != project_id {
            return Err(input_error());
        }
        validate_index_telemetry_draft(&IndexTelemetryDraft {
            project_id: record.project_id.clone(),
            task_id: record.task_id.clone(),
            branch: record.branch.clone(),
            worktree: record.worktree.clone(),
            action: record.action,
            entry_count: record.entry_count,
            file_count: record.file_count,
            symbol_count: record.symbol_count,
            exclusion_count: record.exclusion_count,
            invalidation_count: record.invalidation_count,
            fresh: record.fresh,
        })?;
        add_checked(&mut summary.index_observation_count, 1)?;
        add_checked(&mut summary.index_entry_count_total, record.entry_count)?;
        add_checked(&mut summary.index_file_count_total, record.file_count)?;
        add_checked(&mut summary.index_symbol_count_total, record.symbol_count)?;
        add_checked(
            &mut summary.index_exclusion_count_total,
            record.exclusion_count,
        )?;
        add_checked(
            &mut summary.index_invalidation_count_total,
            record.invalidation_count,
        )?;
        match record.fresh {
            Some(true) => add_checked(&mut summary.index_fresh_observations, 1)?,
            Some(false) => add_checked(&mut summary.index_stale_observations, 1)?,
            None => {}
        }
        let action_index = INDEX_TELEMETRY_ACTION_ORDER
            .iter()
            .position(|action| *action == record.action)
            .ok_or_else(input_error)?;
        add_checked(&mut index_action_counts[action_index], 1)?;
    }
    for record in retrieval_records {
        if record.project_id != project_id {
            return Err(input_error());
        }
        validate_retrieval_telemetry_draft(&RetrievalTelemetryDraft {
            project_id: record.project_id.clone(),
            task_id: record.task_id.clone(),
            query_length: record.query_length,
            kinds: record.kinds.clone(),
            returned_count: record.returned_count,
            estimated_tokens: record.estimated_tokens,
            token_budget: record.token_budget,
            max_results: record.max_results,
            skipped_quarantined_count: record.skipped_quarantined_count,
            skipped_global_count: record.skipped_global_count,
            skipped_expired_count: record.skipped_expired_count,
            skipped_sensitive_count: record.skipped_sensitive_count,
            skipped_restricted_count: record.skipped_restricted_count,
            deduplicated_count: record.deduplicated_count,
            budget_exhausted: record.budget_exhausted,
            result_limit_reached: record.result_limit_reached,
            authorized_sensitive: record.authorized_sensitive,
            semantic_state: record.semantic_state,
            external_requests_issued: record.external_requests_issued,
        })?;
        add_checked(&mut summary.retrieval_observation_count, 1)?;
        add_checked(
            &mut summary.retrieval_returned_count_total,
            record.returned_count,
        )?;
        add_checked(
            &mut summary.retrieval_estimated_tokens_total,
            record.estimated_tokens,
        )?;
        add_checked(
            &mut summary.retrieval_deduplicated_count_total,
            record.deduplicated_count,
        )?;
        add_checked(
            &mut summary.retrieval_skipped_quarantined_total,
            record.skipped_quarantined_count,
        )?;
        add_checked(
            &mut summary.retrieval_skipped_global_total,
            record.skipped_global_count,
        )?;
        add_checked(
            &mut summary.retrieval_skipped_expired_total,
            record.skipped_expired_count,
        )?;
        add_checked(
            &mut summary.retrieval_skipped_sensitive_total,
            record.skipped_sensitive_count,
        )?;
        add_checked(
            &mut summary.retrieval_skipped_restricted_total,
            record.skipped_restricted_count,
        )?;
        if record.budget_exhausted {
            add_checked(&mut summary.retrieval_budget_exhausted_count, 1)?;
        }
        if record.result_limit_reached {
            add_checked(&mut summary.retrieval_result_limit_reached_count, 1)?;
        }
        add_checked(
            &mut summary.external_requests_issued_total,
            record.external_requests_issued,
        )?;
        let state_index = RETRIEVAL_SEMANTIC_STATE_ORDER
            .iter()
            .position(|state| *state == record.semantic_state)
            .ok_or_else(input_error)?;
        add_checked(&mut semantic_state_counts[state_index], 1)?;
    }
    summary.index_actions = INDEX_TELEMETRY_ACTION_ORDER
        .into_iter()
        .zip(index_action_counts)
        .map(|(action, count)| KnowledgeTelemetryCount {
            label: action.as_str().to_string(),
            count,
        })
        .collect();
    summary.semantic_states = RETRIEVAL_SEMANTIC_STATE_ORDER
        .into_iter()
        .zip(semantic_state_counts)
        .map(|(state, count)| KnowledgeTelemetryCount {
            label: state.as_str().to_string(),
            count,
        })
        .collect();
    Ok(summary)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticBackendStatus {
    pub default_enabled: bool,
    pub requires_embedding_service: bool,
    pub allows_model_download: bool,
    pub vector_service_required: bool,
    pub scorer_mode: String,
    pub external_requests_issued: u32,
}

/// Fixed semantic-backend boundary status: optional semantic retrieval stays
/// disabled by default and is exercised only through the injected deterministic
/// fixture scorer; no embedding model, model download, vector database or
/// external request exists in the knowledge code path.
pub fn semantic_backend_status() -> SemanticBackendStatus {
    SemanticBackendStatus {
        default_enabled: false,
        requires_embedding_service: false,
        allows_model_download: false,
        vector_service_required: false,
        scorer_mode: SEMANTIC_SCORER_MODE_FIXTURE_ONLY.to_string(),
        external_requests_issued: 0,
    }
}
