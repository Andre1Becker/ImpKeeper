//! WP08 knowledge and memory engine: separated knowledge layers, a
//! project-scoped deterministic index with incremental invalidation,
//! scope-before-search retrieval, provenance/contradiction flags, preference
//! promotion and authorization rules.
//!
//! The crate is pure and fixture-only: it makes no provider, model, embedding,
//! vector, ranking or network call, reads no ambient clock and never sleeps.

use thiserror::Error;

pub mod boundary;
pub mod index;
pub mod model;
pub mod retrieval;
pub mod telemetry;

pub use boundary::{
    AggregateCounts, ExportDecision, MAX_AGGREGATE_GROUP_SIZE, MAX_AGGREGATE_PROJECTS,
    MAX_RETENTION_TTL_SECONDS, MIN_AGGREGATE_GROUP_SIZE, MIN_RETENTION_TTL_SECONDS,
    RETENTION_EXPIRY_ORDER, RetentionPolicy, analytics_sharing_enabled, count_aggregate_records,
    export_decision, retention_expiry,
};
pub use index::{
    ExclusionReason, INDEX_ENTRY_KIND_ORDER, IndexBuild, IndexEntry, IndexEntryKind,
    IndexExclusion, InvalidationReason, InvalidationRecord, InvalidationSet, MAX_INDEX_DIAGNOSTICS,
    MAX_INDEX_EXCLUSIONS, MAX_INDEX_FILE_BYTES, MAX_INDEX_FILES, MAX_INDEX_IMPORTS,
    MAX_INDEX_PATH_CHARS, MAX_INDEX_SIGNATURE_CHARS, MAX_INDEX_TOTAL_BYTES, MAX_SYMBOLS_PER_FILE,
    ProjectFile, ProjectSnapshot, Symbol, build_project_index, compute_invalidation,
    content_sha256, exclusion_reason, extract_diagnostics, extract_imports, extract_symbols,
    is_index_reference_token, is_test_path, parse_project_snapshot, validate_project_snapshot,
};
pub use model::{
    EXPERIENCE_OUTCOME_ORDER, ExperienceDetails, ExperienceOutcome, KNOWLEDGE_FLAG_ORDER,
    KNOWLEDGE_LAYER_ORDER, KNOWLEDGE_ORIGIN_ORDER, KnowledgeFlag, KnowledgeFlagRecord,
    KnowledgeLayer, KnowledgeOrigin, KnowledgeRecord, KnowledgeSource,
    MAX_EXPERIENCE_MAX_AGE_SECONDS, MAX_KNOWLEDGE_APPROVAL_REF_CHARS, MAX_KNOWLEDGE_CONTENT_BYTES,
    MAX_KNOWLEDGE_REPETITIONS, MAX_KNOWLEDGE_SOURCE_PATH_CHARS,
    MAX_KNOWLEDGE_SOURCE_REVISION_CHARS, MAX_KNOWLEDGE_SOURCES, MAX_KNOWLEDGE_TITLE_CHARS,
    MAX_KNOWLEDGE_TOKEN_CHARS, MEMORY_KIND_ORDER, MemoryKind, PREFERENCE_ACTION_ORDER,
    PreferenceAction, PreferenceDecision, PreferenceSignal, PromotionDecision,
    RETENTION_CLASS_ORDER, ROOT_CAUSE_ORDER, RetentionClass, RootCause, SENSITIVITY_ORDER,
    Sensitivity, VERIFICATION_STATUS_ORDER, VerificationStatus, check_knowledge_change_authorized,
    detect_knowledge_flags, detect_preference, evaluate_global_promotion, experience_age_expired,
    experience_source_invalid, is_knowledge_token, is_quarantined_for_scope, preference_target,
    validate_knowledge_record,
};
pub use retrieval::{
    CitationRef, FixtureSemanticScorer, MAX_SEARCH_EXCERPT_CHARS, MAX_SEARCH_QUERY_CHARS,
    MAX_SEARCH_RECENT_PATHS, MAX_SEARCH_RESULTS, MAX_SEARCH_TERMS, MAX_SEARCH_TOKEN_BUDGET,
    MIN_SEARCH_TOKEN_BUDGET, MetadataFilter, RETRIEVAL_KIND_ORDER, RetrievalHit, RetrievalKind,
    SEARCH_LABEL, SEARCH_SEMANTIC_LABEL, SearchRequest, SearchResponse, SearchScope,
    SemanticScorer, SkippedMode, SymbolImpact, SymbolRef, estimate_tokens, search_knowledge,
    search_knowledge_with_scorer, symbol_impact,
};
pub use telemetry::{
    INDEX_TELEMETRY_ACTION_ORDER, IndexTelemetryAction, IndexTelemetryDraft, IndexTelemetryRecord,
    KnowledgeTelemetryCount, KnowledgeTelemetrySummary, MAX_KNOWLEDGE_TELEMETRY_LIST,
    MAX_TELEMETRY_COUNT, MAX_TELEMETRY_REF_CHARS, RETRIEVAL_SEMANTIC_STATE_ORDER,
    RetrievalSemanticState, RetrievalTelemetryDraft, RetrievalTelemetryRecord,
    SEMANTIC_SCORER_MODE_FIXTURE_ONLY, SEMANTIC_UNAVAILABLE_LABEL, SemanticBackendStatus,
    derive_retrieval_telemetry_draft, normalized_retrieval_kinds, semantic_backend_status,
    summarize_knowledge_telemetry, validate_index_telemetry_draft,
    validate_retrieval_telemetry_draft,
};

/// Fixed rule-violation labels exported across the knowledge boundary.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum KnowledgeError {
    #[error("knowledge rule violation: {0}")]
    Rule(&'static str),
}

impl KnowledgeError {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Rule(label) => label,
        }
    }
}
