//! WP07 context engine: deterministic filters, retained-artifact policy,
//! dynamic context budget pressure, semantic-compression request counting and
//! rotation decisions.
//!
//! The crate is pure and fixture-only: it makes no provider, model, network,
//! embedding or ranking call, and every threshold is a deterministic function
//! of its inputs (no wall-clock read and no sleep).

use thiserror::Error;

pub mod benchmark;
pub mod benchmark_suite;
pub mod cache;
pub mod compression;
pub mod filter;
pub mod inspector;
pub mod pressure;
pub mod profiles;

pub use benchmark::{
    BENCHMARK_FIXTURE_ID, BenchmarkBaseline, BenchmarkRow, fixture_baseline_log,
    run_fixture_baseline,
};
pub use benchmark_suite::{
    BENCHMARK_CANARY, BENCHMARK_CONFIGURATION_COUNT, BENCHMARK_CONFIGURATION_ORDER,
    BENCHMARK_COST_LABEL, BENCHMARK_FIXTURE_COUNT, BENCHMARK_FIXTURE_SOURCES,
    BENCHMARK_NOT_MEASURED_LABEL, BENCHMARK_QUALITY_LABEL, BENCHMARK_RESOURCE_LABEL,
    BENCHMARK_ROW_COUNT, BENCHMARK_SUITE_ID, BENCHMARK_TOKEN_LABEL, BENCHMARK_WORKLOAD_ORDER,
    BenchmarkCompressionFixture, BenchmarkConfiguration, BenchmarkFixture, BenchmarkResourceInput,
    BenchmarkRetrievalSection, BenchmarkWorkload, ContextBenchmark, ContextBenchmarkAggregate,
    ContextBenchmarkRow, MAX_BENCHMARK_EXPECTED_EVIDENCE, MAX_BENCHMARK_FAILED_ATTEMPTS,
    MAX_BENCHMARK_REPEATED_OPERATIONS, MAX_BENCHMARK_RESOURCE, MAX_BENCHMARK_RETRIEVAL_SECTIONS,
    MAX_BENCHMARK_SEMANTIC_REQUESTS, SavingsClaimDecision, SavingsClaimInput, SavingsClaimReason,
    benchmark_fixture_suite, evaluate_savings_claim, parse_benchmark_fixture,
    run_five_configuration_benchmark, validate_benchmark_fixture,
    validate_benchmark_resource_input, validate_benchmark_suite,
};
pub use cache::{
    CONTEXT_SECTION_KINDS, CacheControlKind, CacheMeasurement, CacheMeasurementInput,
    CacheMeasurementLabel, CacheReuseDecision, CacheReuseInput, CacheReuseReason, ContextSection,
    ContextSectionKind, MAX_CACHE_TOKENS, MAX_CONTEXT_SECTION_BYTES, MAX_CONTEXT_SECTION_ID_CHARS,
    MAX_CONTEXT_SECTIONS, OrderedContext, OrderedSectionSummary, ProviderCacheReport,
    SectionStability, check_cache_reuse, measure_cache_usage, order_context_sections,
};
pub use compression::{
    COMPRESSION_CANDIDATE_ORDER, CompressionAssessment, CompressionCandidate,
    CompressionCandidateKind, CompressionEvaluation, CompressionEvaluationInput,
    CompressionOutcome, CompressionSensitivity, HIGH_REUSE_MAX_LOSS_RISK_PERCENT,
    HIGH_REUSE_PERCENT, MAX_COMPRESSION_BUDGET, MAX_COMPRESSION_LOSS_RISK_PERCENT,
    MIN_COMPRESSION_DENSITY_PERCENT, evaluate_compression,
};
pub use filter::{
    DEFAULT_FILTER_BYTES, FilterCategory, FilterDescriptor, FilterReport, FilteredText,
    MAX_FILTER_BYTES, MIN_FILTER_BYTES, apply_filter, descriptor_for, detect_category,
    diagnostic_lines, estimate_tokens, filter_registry, is_diagnostic_line,
};
pub use inspector::{
    INSPECTOR_SECTION_KINDS, InspectorSectionKind, MAX_INSPECTOR_SECTION_DETAIL_CHARS,
    MAX_INSPECTOR_SECTION_NAME_CHARS, MAX_INSPECTOR_SECTIONS, MAX_INSPECTOR_TOKEN_ESTIMATE,
    validate_inspector_section_input,
};
pub use pressure::{
    Allocation, AllocationInput, AllocationLine, AllocationRequest, CompressionDecision,
    ContextShareKind, ExternalProcessingKind, MAX_COMPRESSION_REQUESTS_BEFORE_ROTATION,
    MAX_CONTEXT_RESOURCE_TOKENS, PressureStage, RotationReason, RotationResource, SHARE_KINDS,
    SOFT_SHARE_PERCENT, allocate_context, authorize_compression_external,
    authorize_external_processing, evaluate_compression_request, pressure_stage,
};
pub use profiles::{
    CONTEXT_PROFILE_NAMES, ContextProfileName, MAX_PROFILE_PRESSURE_PERCENT,
    MIN_PROFILE_PRESSURE_PERCENT, PROFILE_SCOPES, ProfileScope, ProfileSettings,
    builtin_profile_settings, intersect_profile_settings, narrow_profile_settings,
    profile_settings_for, resolve_profile_chain, validate_profile_settings,
};

/// Fixed rule-violation labels exported across the context boundary.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ContextError {
    #[error("context rule violation: {0}")]
    Rule(&'static str),
}

impl ContextError {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Rule(label) => label,
        }
    }
}
