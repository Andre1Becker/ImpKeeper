//! WP07 scope item 5: reproducible five-configuration context benchmark over
//! one deterministic fixture suite (Round 6 Q93, Round 10 Q190).
//!
//! The runner compares the `unoptimized`, `deterministic_only`,
//! `filtering_plus_retrieval`, `filtering_plus_semantic_compression` and
//! `full_adaptive` configurations over twelve recorded workloads. Everything
//! here is pure and fixture-only: no provider, model, worker, embedding,
//! ranking or network call is made, no ambient clock is read and no sleep is
//! taken. Every row is labelled `fixture_estimate`; validated completion and
//! validated quality stay `not_measured` (`None`) because no live model runs.

use serde::{Deserialize, Serialize};

use crate::ContextError;
use crate::cache::{
    CacheControlKind, CacheMeasurement, CacheMeasurementInput, CacheMeasurementLabel,
    ContextSection, ContextSectionKind, measure_cache_usage, order_context_sections,
};
use crate::compression::{
    COMPRESSION_CANDIDATE_ORDER, CompressionCandidate, CompressionEvaluationInput,
    CompressionOutcome, CompressionSensitivity, evaluate_compression,
};
use crate::filter::{
    FilterCategory, MAX_FILTER_BYTES, MIN_FILTER_BYTES, apply_filter, descriptor_for,
    diagnostic_lines, estimate_tokens, is_diagnostic_line,
};
use crate::pressure::{
    AllocationInput, AllocationRequest, CompressionDecision, ContextShareKind,
    MAX_CONTEXT_RESOURCE_TOKENS, evaluate_compression_request,
};
use crate::profiles::{
    ContextProfileName, ProfileScope, ProfileSettings, profile_settings_for, resolve_profile_chain,
};

pub const BENCHMARK_SUITE_ID: &str = "context-fixture-benchmark-1";
pub const BENCHMARK_FIXTURE_COUNT: usize = 12;
pub const BENCHMARK_CONFIGURATION_COUNT: usize = 5;
pub const BENCHMARK_ROW_COUNT: usize = BENCHMARK_FIXTURE_COUNT * BENCHMARK_CONFIGURATION_COUNT;
pub const MAX_BENCHMARK_RESOURCE: u64 = MAX_CONTEXT_RESOURCE_TOKENS;
pub const MAX_BENCHMARK_FAILED_ATTEMPTS: u32 = 1_000;
pub const MAX_BENCHMARK_REPEATED_OPERATIONS: u32 = 1_000;
pub const MAX_BENCHMARK_RETRIEVAL_SECTIONS: usize = 8;
pub const MAX_BENCHMARK_EXPECTED_EVIDENCE: usize = 16;
pub const MAX_BENCHMARK_SEMANTIC_REQUESTS: u8 = 4;
pub const BENCHMARK_TOKEN_LABEL: &str = "estimated";
pub const BENCHMARK_RESOURCE_LABEL: &str = "fixture_estimate";
pub const BENCHMARK_COST_LABEL: &str = "fixture_estimate";
pub const BENCHMARK_QUALITY_LABEL: &str = "fixture_estimate";
pub const BENCHMARK_NOT_MEASURED_LABEL: &str = "not_measured";
pub const BENCHMARK_CANARY: &str = "fixture-context-benchmark-canary-wp07";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchmarkConfiguration {
    Unoptimized,
    DeterministicOnly,
    FilteringPlusRetrieval,
    FilteringPlusSemanticCompression,
    FullAdaptive,
}

pub const BENCHMARK_CONFIGURATION_ORDER: [BenchmarkConfiguration; 5] = [
    BenchmarkConfiguration::Unoptimized,
    BenchmarkConfiguration::DeterministicOnly,
    BenchmarkConfiguration::FilteringPlusRetrieval,
    BenchmarkConfiguration::FilteringPlusSemanticCompression,
    BenchmarkConfiguration::FullAdaptive,
];

impl BenchmarkConfiguration {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unoptimized => "unoptimized",
            Self::DeterministicOnly => "deterministic_only",
            Self::FilteringPlusRetrieval => "filtering_plus_retrieval",
            Self::FilteringPlusSemanticCompression => "filtering_plus_semantic_compression",
            Self::FullAdaptive => "full_adaptive",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        BENCHMARK_CONFIGURATION_ORDER
            .into_iter()
            .find(|configuration| configuration.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchmarkWorkload {
    RepositoryInvestigation,
    RepetitiveBuilds,
    FailingTests,
    LargeDiffs,
    LongCodingSessions,
    BrowserSnapshots,
    InfrastructureLogs,
    DocumentationResearch,
    ParallelAgents,
    ProviderFailover,
    ChangedDocuments,
    CrossProjectProbes,
}

pub const BENCHMARK_WORKLOAD_ORDER: [BenchmarkWorkload; 12] = [
    BenchmarkWorkload::RepositoryInvestigation,
    BenchmarkWorkload::RepetitiveBuilds,
    BenchmarkWorkload::FailingTests,
    BenchmarkWorkload::LargeDiffs,
    BenchmarkWorkload::LongCodingSessions,
    BenchmarkWorkload::BrowserSnapshots,
    BenchmarkWorkload::InfrastructureLogs,
    BenchmarkWorkload::DocumentationResearch,
    BenchmarkWorkload::ParallelAgents,
    BenchmarkWorkload::ProviderFailover,
    BenchmarkWorkload::ChangedDocuments,
    BenchmarkWorkload::CrossProjectProbes,
];

impl BenchmarkWorkload {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RepositoryInvestigation => "repository_investigation",
            Self::RepetitiveBuilds => "repetitive_builds",
            Self::FailingTests => "failing_tests",
            Self::LargeDiffs => "large_diffs",
            Self::LongCodingSessions => "long_coding_sessions",
            Self::BrowserSnapshots => "browser_snapshots",
            Self::InfrastructureLogs => "infrastructure_logs",
            Self::DocumentationResearch => "documentation_research",
            Self::ParallelAgents => "parallel_agents",
            Self::ProviderFailover => "provider_failover",
            Self::ChangedDocuments => "changed_documents",
            Self::CrossProjectProbes => "cross_project_probes",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        BENCHMARK_WORKLOAD_ORDER
            .into_iter()
            .find(|workload| workload.as_str() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchmarkRetrievalSection {
    pub section_id: String,
    pub content: String,
    pub relevance_terms: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchmarkCompressionFixture {
    pub local_only_project: bool,
    pub profile_allow_external_processing: bool,
    pub cloud_route_authorized: bool,
    pub sensitivity: CompressionSensitivity,
    pub density_percent: u8,
    pub reuse_percent: u8,
    pub latency_budget_ms: u64,
    pub cost_budget_micros: u64,
    pub candidate_latency_ms: u64,
    pub candidate_cost_micros: u64,
    pub candidate_loss_risk_percent: u8,
    pub semantic_requests: u8,
    pub supports_explicit_cache_control: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchmarkFixture {
    pub fixture_id: String,
    pub workload: BenchmarkWorkload,
    pub category: FilterCategory,
    pub task_query: String,
    pub input: String,
    pub filter_max_bytes: usize,
    pub retrieval_budget_bytes: usize,
    pub retrieval_sections: Vec<BenchmarkRetrievalSection>,
    pub expected_evidence: Vec<String>,
    pub compression: BenchmarkCompressionFixture,
    pub context_capacity_tokens: u64,
    pub failed_attempts: u32,
    pub base_repeated_operations: u32,
    pub cost_micros_per_1k_tokens: u64,
}

macro_rules! fixture_sources {
    ($($name:literal),* $(,)?) => {
        pub const BENCHMARK_FIXTURE_SOURCES: [(&str, &str); BENCHMARK_FIXTURE_COUNT] = [
            $(($name, include_str!(concat!("../../../fixtures/context/benchmark/", $name)))),*
        ];
    };
}

fixture_sources![
    "repository_investigation.json",
    "repetitive_builds.json",
    "failing_tests.json",
    "large_diffs.json",
    "long_coding_sessions.json",
    "browser_snapshots.json",
    "infrastructure_logs.json",
    "documentation_research.json",
    "parallel_agents.json",
    "provider_failover.json",
    "changed_documents.json",
    "cross_project_probes.json",
];

fn is_token(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'))
}

fn has_no_control(value: &str) -> bool {
    !value.chars().any(|c| c.is_control())
}

pub fn validate_benchmark_fixture(fixture: &BenchmarkFixture) -> Result<(), ContextError> {
    let input_error = || ContextError::Rule("context_benchmark_input");
    if !is_token(&fixture.fixture_id, 128) || descriptor_for(fixture.category).is_none() {
        return Err(input_error());
    }
    if fixture.task_query.trim().is_empty()
        || fixture.task_query.chars().count() > 256
        || !has_no_control(&fixture.task_query)
    {
        return Err(input_error());
    }
    if fixture.input.is_empty()
        || fixture.input.len() > MAX_FILTER_BYTES
        || fixture
            .input
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(input_error());
    }
    if !(MIN_FILTER_BYTES..=MAX_FILTER_BYTES).contains(&fixture.filter_max_bytes)
        || !(128..=65_536).contains(&fixture.retrieval_budget_bytes)
    {
        return Err(input_error());
    }
    if fixture.retrieval_sections.is_empty()
        || fixture.retrieval_sections.len() > MAX_BENCHMARK_RETRIEVAL_SECTIONS
    {
        return Err(input_error());
    }
    for (position, section) in fixture.retrieval_sections.iter().enumerate() {
        if !is_token(&section.section_id, 128)
            || fixture.retrieval_sections[..position]
                .iter()
                .any(|earlier| earlier.section_id == section.section_id)
            || section.content.is_empty()
            || section.content.len() > 4_096
            || section
                .content
                .chars()
                .any(|c| c.is_control() && c != '\n' && c != '\t')
            || section.relevance_terms.is_empty()
            || section.relevance_terms.len() > 8
        {
            return Err(input_error());
        }
        for term in &section.relevance_terms {
            if !is_token(term, 64) {
                return Err(input_error());
            }
        }
    }
    if fixture.expected_evidence.is_empty()
        || fixture.expected_evidence.len() > MAX_BENCHMARK_EXPECTED_EVIDENCE
    {
        return Err(input_error());
    }
    for evidence in &fixture.expected_evidence {
        if evidence.trim().is_empty() || evidence.chars().count() > 256 || !has_no_control(evidence)
        {
            return Err(input_error());
        }
    }
    let compression = &fixture.compression;
    if compression.density_percent > 100
        || compression.reuse_percent > 100
        || compression.latency_budget_ms > MAX_BENCHMARK_RESOURCE
        || compression.cost_budget_micros > MAX_BENCHMARK_RESOURCE
        || compression.candidate_latency_ms > MAX_BENCHMARK_RESOURCE
        || compression.candidate_cost_micros > MAX_BENCHMARK_RESOURCE
        || compression.candidate_loss_risk_percent > 100
        || compression.semantic_requests > MAX_BENCHMARK_SEMANTIC_REQUESTS
    {
        return Err(input_error());
    }
    if !(256..=MAX_BENCHMARK_RESOURCE).contains(&fixture.context_capacity_tokens)
        || fixture.failed_attempts > MAX_BENCHMARK_FAILED_ATTEMPTS
        || fixture.base_repeated_operations > MAX_BENCHMARK_REPEATED_OPERATIONS
        || fixture.cost_micros_per_1k_tokens > MAX_BENCHMARK_RESOURCE
    {
        return Err(input_error());
    }
    // Cross-field consistency: every validated fixture must run all five
    // configurations without surfacing a downstream rule label instead of
    // `context_benchmark_input`. The deterministic filter must succeed within
    // its bound, the adaptive cache section (filtered input plus selected
    // retrieval sections) must fit the section byte bound, and protected
    // instructions must fit the adaptive usable capacity.
    let filtered = apply_filter(fixture.category, &fixture.input, fixture.filter_max_bytes)
        .map_err(|_| input_error())?;
    let (selected_text, _) = select_sections(fixture);
    if join_context(&filtered.text, &selected_text).len() > 4_096 {
        return Err(input_error());
    }
    let usable = fixture.context_capacity_tokens - fixture.context_capacity_tokens / 5;
    let protected_tokens = estimate_tokens(fixture.task_query.len()).max(1);
    if protected_tokens > usable {
        return Err(input_error());
    }
    Ok(())
}

/// Parses and validates one fixture source; malformed, unknown-field or
/// out-of-bounds fixtures fail closed with `context_benchmark_input`.
pub fn parse_benchmark_fixture(source: &str) -> Result<BenchmarkFixture, ContextError> {
    let fixture: BenchmarkFixture =
        serde_json::from_str(source).map_err(|_| ContextError::Rule("context_benchmark_input"))?;
    validate_benchmark_fixture(&fixture)?;
    Ok(fixture)
}

/// Validates a fixture suite's count, workload order and unique fixture ids.
pub fn validate_benchmark_suite(suite: &[BenchmarkFixture]) -> Result<(), ContextError> {
    if suite.len() != BENCHMARK_FIXTURE_COUNT {
        return Err(ContextError::Rule("context_benchmark_input"));
    }
    for (index, fixture) in suite.iter().enumerate() {
        if fixture.workload != BENCHMARK_WORKLOAD_ORDER[index]
            || suite[..index]
                .iter()
                .any(|earlier| earlier.fixture_id == fixture.fixture_id)
        {
            return Err(ContextError::Rule("context_benchmark_input"));
        }
    }
    Ok(())
}

/// Parses and validates the embedded deterministic fixture suite in the fixed
/// workload order. Any malformed, unknown-field, out-of-bounds or misordered
/// fixture fails closed with `context_benchmark_input`.
pub fn benchmark_fixture_suite() -> Result<Vec<BenchmarkFixture>, ContextError> {
    let suite = BENCHMARK_FIXTURE_SOURCES
        .iter()
        .map(|(_, source)| parse_benchmark_fixture(source))
        .collect::<Result<Vec<_>, _>>()?;
    validate_benchmark_suite(&suite)?;
    Ok(suite)
}

/// Bounded host-supplied local resource values for one benchmark observation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchmarkResourceInput {
    pub local_cpu_ms: u64,
    pub local_memory_bytes: u64,
    pub duration_ms: u64,
    pub inference_cost_micros: u64,
}

/// Rejects zero or out-of-range local resource values with
/// `context_benchmark_input`; inferred cost may be zero.
pub fn validate_benchmark_resource_input(
    input: &BenchmarkResourceInput,
) -> Result<(), ContextError> {
    if input.local_cpu_ms == 0
        || input.local_memory_bytes == 0
        || input.duration_ms == 0
        || input.local_cpu_ms > MAX_BENCHMARK_RESOURCE
        || input.local_memory_bytes > MAX_BENCHMARK_RESOURCE
        || input.duration_ms > MAX_BENCHMARK_RESOURCE
        || input.inference_cost_micros > MAX_BENCHMARK_RESOURCE
    {
        return Err(ContextError::Rule("context_benchmark_input"));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextBenchmarkRow {
    pub configuration: BenchmarkConfiguration,
    pub fixture_id: String,
    pub workload: BenchmarkWorkload,
    pub fixture_only: bool,
    pub label: String,
    pub production_savings_claim: bool,
    pub validated_completion: Option<bool>,
    pub validated_quality: Option<u8>,
    pub validated_completion_label: String,
    pub validated_quality_label: String,
    pub fixture_quality_percent: u8,
    pub quality_label: String,
    pub pipeline_stages: Vec<String>,
    pub input_tokens_estimated: u64,
    pub output_tokens_estimated: u64,
    pub compression_tokens_estimated: u64,
    pub failed_attempts: u32,
    pub failed_attempt_tokens_estimated: u64,
    pub total_tokens_estimated: u64,
    pub token_label: String,
    pub cache_usage: CacheMeasurement,
    pub cache_control: Option<CacheControlKind>,
    pub stable_prefix_tokens_estimated: Option<u64>,
    pub resources: BenchmarkResourceInput,
    pub resource_label: String,
    pub inference_cost_label: String,
    pub expected_evidence_total: u64,
    pub expected_evidence_preserved: u64,
    pub lost_information_count: u64,
    pub retrieval_omitted_sections: u64,
    pub repeated_operations: u64,
    pub recovery_success: bool,
    pub diagnostics_preserved: u64,
    pub duplicates_folded: u64,
    pub omitted_lines: u64,
    pub compression_omitted_lines: u64,
    pub compression_requests: u32,
    pub compression_work_count: u32,
    pub rotation_count: u32,
    pub rotation_frequency_percent: u8,
    pub adaptive_profile: Option<String>,
    pub profile_max_pressure_percent: Option<u8>,
    pub pressure_percent: Option<u64>,
    pub pressure_stage: Option<String>,
    pub external_requests_issued: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextBenchmarkAggregate {
    pub configuration: BenchmarkConfiguration,
    pub fixture_count: usize,
    pub label: String,
    pub fixture_only: bool,
    pub production_savings_claim: bool,
    pub validated_completion: Option<bool>,
    pub validated_quality: Option<u8>,
    pub validated_completion_label: String,
    pub validated_quality_label: String,
    pub fixture_quality_percent: u8,
    pub quality_label: String,
    pub total_input_tokens_estimated: u64,
    pub total_output_tokens_estimated: u64,
    pub total_compression_tokens_estimated: u64,
    pub total_failed_attempt_tokens_estimated: u64,
    pub total_tokens_estimated: u64,
    pub token_label: String,
    pub cache_usage: CacheMeasurement,
    pub total_inference_cost_micros: u64,
    pub inference_cost_label: String,
    pub total_local_cpu_ms: u64,
    pub peak_local_memory_bytes: u64,
    pub total_duration_ms: u64,
    pub resource_label: String,
    pub total_lost_information: u64,
    pub total_repeated_operations: u64,
    pub recovery_success_count: usize,
    pub total_failed_attempts: u64,
    pub total_compression_requests: u64,
    pub total_compression_work: u64,
    pub total_rotation_count: u64,
    pub rotation_frequency_percent: u8,
    pub token_reduction_percent_vs_unoptimized: u32,
    pub tokens_per_validated_success: Option<u64>,
    pub resources_per_validated_success: Option<BenchmarkResourceInput>,
    pub savings_claim_allowed: bool,
    pub savings_claim_label: String,
    pub external_requests_issued: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextBenchmark {
    pub suite_id: String,
    pub label: String,
    pub fixture_only: bool,
    pub production_savings_claim: bool,
    pub validated_completion_label: String,
    pub validated_quality_label: String,
    pub note: String,
    pub fixture_count: usize,
    pub configuration_count: usize,
    pub configurations: Vec<ContextBenchmarkAggregate>,
    pub rows: Vec<ContextBenchmarkRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavingsClaimInput {
    pub configuration: BenchmarkConfiguration,
    pub baseline_configuration: BenchmarkConfiguration,
    pub token_reduction_percent: u8,
    pub validated_completion: Option<bool>,
    pub validated_quality: Option<u8>,
    pub baseline_validated_quality: Option<u8>,
    pub tokens_per_validated_success: Option<u64>,
    pub baseline_tokens_per_validated_success: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavingsClaimReason {
    ValidatedCompletionMissing,
    ValidatedQualityMissing,
    QualityRegressed,
    ResourcesPerSuccessMissing,
    NotDemonstrated,
    Supported,
}

impl SavingsClaimReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ValidatedCompletionMissing => "savings_claim_validated_completion_missing",
            Self::ValidatedQualityMissing => "savings_claim_validated_quality_missing",
            Self::QualityRegressed => "savings_claim_quality_regressed",
            Self::ResourcesPerSuccessMissing => "savings_claim_resources_missing",
            Self::NotDemonstrated => "savings_claim_not_demonstrated",
            Self::Supported => "savings_claim_supported",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavingsClaimDecision {
    pub allowed: bool,
    pub reason: SavingsClaimReason,
    pub label: String,
}

/// Evaluates a savings claim. Token reduction alone never suffices: an
/// allowed claim requires validated completion, validated non-regressed
/// quality and lower total resources per validated success. Invalid bounds
/// fail closed with `context_benchmark_input`.
pub fn evaluate_savings_claim(
    input: &SavingsClaimInput,
) -> Result<SavingsClaimDecision, ContextError> {
    if input.token_reduction_percent > 100
        || input.validated_quality.is_some_and(|value| value > 100)
        || input
            .baseline_validated_quality
            .is_some_and(|value| value > 100)
        || input.tokens_per_validated_success == Some(0)
        || input.baseline_tokens_per_validated_success == Some(0)
        || input.configuration == input.baseline_configuration
        || input.baseline_configuration != BenchmarkConfiguration::Unoptimized
    {
        return Err(ContextError::Rule("context_benchmark_input"));
    }
    let reason = if input.validated_completion != Some(true) {
        SavingsClaimReason::ValidatedCompletionMissing
    } else if input.validated_quality.is_none() || input.baseline_validated_quality.is_none() {
        SavingsClaimReason::ValidatedQualityMissing
    } else {
        let quality = input.validated_quality.unwrap_or(0);
        let baseline_quality = input.baseline_validated_quality.unwrap_or(0);
        if quality < baseline_quality {
            SavingsClaimReason::QualityRegressed
        } else if input.tokens_per_validated_success.is_none()
            || input.baseline_tokens_per_validated_success.is_none()
        {
            SavingsClaimReason::ResourcesPerSuccessMissing
        } else if input.tokens_per_validated_success.unwrap_or(u64::MAX)
            >= input
                .baseline_tokens_per_validated_success
                .unwrap_or(u64::MIN)
        {
            SavingsClaimReason::NotDemonstrated
        } else {
            SavingsClaimReason::Supported
        }
    };
    Ok(SavingsClaimDecision {
        allowed: reason == SavingsClaimReason::Supported,
        reason,
        label: reason.as_str().to_string(),
    })
}

fn all_sections_text(fixture: &BenchmarkFixture) -> String {
    let mut text = String::new();
    for section in &fixture.retrieval_sections {
        text.push_str(&format!("## {}\n{}\n", section.section_id, section.content));
    }
    text
}

fn select_sections(fixture: &BenchmarkFixture) -> (String, usize) {
    let query_tokens: Vec<String> = fixture
        .task_query
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .collect();
    let score = |section: &&BenchmarkRetrievalSection| -> usize {
        let haystack = format!(
            "{} {} {}",
            section.content,
            section.relevance_terms.join(" "),
            section.section_id
        )
        .to_lowercase();
        query_tokens
            .iter()
            .filter(|token| haystack.contains(token.as_str()))
            .count()
    };
    let mut ranked: Vec<&BenchmarkRetrievalSection> = fixture.retrieval_sections.iter().collect();
    ranked.sort_by(|left, right| {
        score(right)
            .cmp(&score(left))
            .then_with(|| left.section_id.cmp(&right.section_id))
    });
    let mut text = String::new();
    let mut omitted = 0usize;
    for section in ranked {
        let block = format!("## {}\n{}\n", section.section_id, section.content);
        if text.len() + block.len() <= fixture.retrieval_budget_bytes {
            text.push_str(&block);
        } else {
            omitted += 1;
        }
    }
    (text, omitted)
}

fn join_context(input_part: &str, sections_text: &str) -> String {
    let mut combined = input_part.to_string();
    if !combined.ends_with('\n') {
        combined.push('\n');
    }
    combined.push_str(sections_text);
    combined
}

/// Deterministic extractive compression: diagnostic lines, section headers
/// (`## `), the first content line after each header, filter markers and the
/// first line of every remaining non-diagnostic run are kept verbatim; every
/// other line is omitted and counted in one fixed marker line.
fn extractive_compress(text: &str) -> (String, u64) {
    let mut kept: Vec<String> = Vec::new();
    let mut omitted: u64 = 0;
    let mut after_header = false;
    let mut in_run = false;
    for line in text.lines() {
        if line.starts_with("## ") {
            kept.push(line.to_string());
            after_header = true;
            in_run = false;
            continue;
        }
        if is_diagnostic_line(line) || line.starts_with("[context-filter:") {
            kept.push(line.to_string());
            after_header = false;
            in_run = false;
            continue;
        }
        if after_header {
            kept.push(line.to_string());
            after_header = false;
            in_run = true;
            continue;
        }
        if !in_run {
            kept.push(line.to_string());
            in_run = true;
        } else {
            omitted += 1;
        }
    }
    if omitted > 0 {
        kept.push(format!(
            "[context-compression: extractive omitted {omitted} lines]"
        ));
    }
    let mut output = kept.join("\n");
    if !output.is_empty() {
        output.push('\n');
    }
    (output, omitted)
}

fn compression_candidates(compression: &BenchmarkCompressionFixture) -> Vec<CompressionCandidate> {
    COMPRESSION_CANDIDATE_ORDER
        .into_iter()
        .map(|kind| CompressionCandidate {
            kind,
            latency_ms: compression.candidate_latency_ms,
            cost_micros: compression.candidate_cost_micros,
            loss_risk_percent: compression.candidate_loss_risk_percent,
        })
        .collect()
}

fn compression_input(
    fixture: &BenchmarkFixture,
    profile_allow_external_processing: bool,
) -> CompressionEvaluationInput {
    let compression = &fixture.compression;
    CompressionEvaluationInput {
        local_only_project: compression.local_only_project,
        profile_allow_external_processing,
        cloud_route_authorized: compression.cloud_route_authorized,
        sensitivity: compression.sensitivity,
        density_percent: compression.density_percent,
        reuse_percent: compression.reuse_percent,
        latency_budget_ms: compression.latency_budget_ms,
        cost_budget_micros: compression.cost_budget_micros,
        candidates: compression_candidates(compression),
    }
}

fn effective_profile_allow_external(
    fixture: &BenchmarkFixture,
    profile_settings: Option<ProfileSettings>,
) -> bool {
    let resolved = profile_settings
        .map(|settings| settings.allow_external_processing)
        .unwrap_or(fixture.compression.profile_allow_external_processing);
    resolved && fixture.compression.profile_allow_external_processing
}

fn adaptive_settings(
    fixture: &BenchmarkFixture,
) -> Result<(ContextProfileName, ProfileSettings), ContextError> {
    let profile_name = if fixture.compression.local_only_project {
        ContextProfileName::LocalOnly
    } else {
        ContextProfileName::Balanced
    };
    let settings = resolve_profile_chain(&[
        (ProfileScope::Global, ProfileSettings::baseline()),
        (
            ProfileScope::Project,
            profile_settings_for(profile_name, None)?,
        ),
    ])?;
    Ok((profile_name, settings))
}

fn run_row(
    configuration: BenchmarkConfiguration,
    fixture: &BenchmarkFixture,
) -> Result<ContextBenchmarkRow, ContextError> {
    let input_error = || ContextError::Rule("context_benchmark_input");
    let all_sections = all_sections_text(fixture);
    let raw_text = join_context(&fixture.input, &all_sections);
    let input_tokens = estimate_tokens(raw_text.len());

    let adaptive = if configuration == BenchmarkConfiguration::FullAdaptive {
        Some(adaptive_settings(fixture)?)
    } else {
        None
    };
    let profile_settings = adaptive.as_ref().map(|(_, settings)| *settings);

    let filter_enabled = match configuration {
        BenchmarkConfiguration::Unoptimized => false,
        BenchmarkConfiguration::FullAdaptive => profile_settings
            .map(|settings| settings.deterministic_filtering)
            .unwrap_or(false),
        _ => true,
    };
    let retrieval_enabled = match configuration {
        BenchmarkConfiguration::FilteringPlusRetrieval => true,
        BenchmarkConfiguration::FullAdaptive => profile_settings
            .map(|settings| settings.selective_retrieval)
            .unwrap_or(false),
        _ => false,
    };
    let compression_enabled = match configuration {
        BenchmarkConfiguration::FilteringPlusSemanticCompression => true,
        BenchmarkConfiguration::FullAdaptive => profile_settings
            .map(|settings| settings.semantic_compression)
            .unwrap_or(false),
        _ => false,
    };

    let mut stages: Vec<String> = Vec::new();
    if configuration == BenchmarkConfiguration::Unoptimized {
        stages.push("unoptimized_baseline".to_string());
    }
    let filtered = if filter_enabled {
        let filtered = apply_filter(fixture.category, &fixture.input, fixture.filter_max_bytes)?;
        stages.push("deterministic_filter".to_string());
        Some(filtered)
    } else {
        None
    };
    let input_part = filtered
        .as_ref()
        .map(|filtered| filtered.text.as_str())
        .unwrap_or(fixture.input.as_str());
    let (sections_part, omitted_sections) = if retrieval_enabled {
        stages.push("retrieval_selection".to_string());
        select_sections(fixture)
    } else {
        (all_sections.clone(), 0)
    };
    let mut content = join_context(input_part, &sections_part);
    let processing_bytes = content.len();

    let mut compression_requests = 0u32;
    let mut compression_work_count = 0u32;
    let mut rotation_count = 0u32;
    let mut compression_tokens = 0u64;
    let mut compression_omitted_lines = 0u64;
    let mut external_requests_issued = 0u64;
    if compression_enabled && fixture.compression.semantic_requests > 0 {
        stages.push("semantic_compression".to_string());
        let profile_allow = effective_profile_allow_external(fixture, profile_settings);
        let evaluation = evaluate_compression(&compression_input(fixture, profile_allow))?;
        external_requests_issued = external_requests_issued
            .checked_add(evaluation.external_requests_issued)
            .ok_or_else(input_error)?;
        let extractive_applied = evaluation
            .assessments
            .first()
            .map(|assessment| assessment.outcome == CompressionOutcome::Apply)
            .unwrap_or(false);
        let mut counter = 0u32;
        for _ in 0..fixture.compression.semantic_requests {
            match evaluate_compression_request(counter)? {
                CompressionDecision::Allowed { requests_used, .. } => {
                    counter = requests_used;
                    compression_requests += 1;
                    compression_work_count += 1;
                    if extractive_applied {
                        compression_tokens = compression_tokens
                            .checked_add(estimate_tokens(content.len()))
                            .ok_or_else(input_error)?;
                        let (compressed, omitted) = extractive_compress(&content);
                        compression_omitted_lines += omitted;
                        content = compressed;
                    }
                }
                CompressionDecision::RotationRequired { .. } => {
                    compression_requests += 1;
                    rotation_count += 1;
                    counter = 0;
                }
            }
        }
    }

    let mut adaptive_profile = None;
    let mut profile_max_pressure_percent = None;
    let mut pressure_percent = None;
    let mut pressure_stage = None;
    let mut cache_control = None;
    let mut stable_prefix_tokens = None;
    if let Some((profile_name, settings)) = adaptive {
        stages.push("adaptive_profile".to_string());
        stages.push("cache_ordering".to_string());
        adaptive_profile = Some(profile_name.as_str().to_string());
        let query_tokens = estimate_tokens(fixture.task_query.len()).max(1);
        let sections_tokens = estimate_tokens(all_sections.len()).max(1);
        let filtered_tokens = estimate_tokens(input_part.len()).max(1);
        let request =
            |kind: ContextShareKind, requested_tokens: u64, protected: bool| AllocationRequest {
                kind,
                requested_tokens,
                protected,
            };
        let allocation = crate::pressure::allocate_context(&AllocationInput {
            total_capacity_tokens: fixture.context_capacity_tokens,
            reserved_tokens: fixture.context_capacity_tokens / 5,
            requests: vec![
                request(ContextShareKind::ProtectedInstructions, query_tokens, true),
                request(ContextShareKind::ProjectKnowledge, sections_tokens, false),
                request(
                    ContextShareKind::TaskStateAndDecisions,
                    filtered_tokens,
                    false,
                ),
                request(
                    ContextShareKind::CodeAndDocuments,
                    filtered_tokens.max(sections_tokens),
                    false,
                ),
                request(
                    ContextShareKind::RecentConversation,
                    (filtered_tokens / 4).max(1),
                    false,
                ),
                request(
                    ContextShareKind::ToolResults,
                    (filtered_tokens / 2).max(1),
                    false,
                ),
            ],
        })?;
        if allocation.pressure_percent > u64::from(settings.max_pressure_percent) {
            return Err(input_error());
        }
        pressure_percent = Some(allocation.pressure_percent);
        pressure_stage = Some(allocation.stage.as_str().to_string());
        profile_max_pressure_percent = Some(settings.max_pressure_percent);
        let cache_sections = vec![
            ContextSection {
                kind: ContextSectionKind::Instructions,
                section_id: "instructions".to_string(),
                content: "Follow project policy and preserve diagnostics".to_string(),
            },
            ContextSection {
                kind: ContextSectionKind::ToolDefinition,
                section_id: "tool_definition".to_string(),
                content: "ReadOnlyReportTool".to_string(),
            },
            ContextSection {
                kind: ContextSectionKind::ProjectRule,
                section_id: "project_rule".to_string(),
                content: fixture.task_query.clone(),
            },
            ContextSection {
                kind: ContextSectionKind::TaskState,
                section_id: "task_state".to_string(),
                content: "step=1;status=running".to_string(),
            },
            ContextSection {
                kind: ContextSectionKind::RecentConversation,
                section_id: "recent_conversation".to_string(),
                content: "conversation summary".to_string(),
            },
            ContextSection {
                kind: ContextSectionKind::ToolResult,
                section_id: "tool_result".to_string(),
                content: content.clone(),
            },
        ];
        let ordered = order_context_sections(
            &cache_sections,
            fixture.compression.supports_explicit_cache_control,
        )?;
        stable_prefix_tokens = Some(estimate_tokens(ordered.stable_prefix_bytes));
        cache_control = Some(ordered.cache_control);
    }

    let output_tokens = estimate_tokens(content.len()).max(1);
    let cache_usage = measure_cache_usage(&CacheMeasurementInput {
        reported: None,
        estimated_input_tokens: Some(output_tokens),
    })?;
    let failed_attempt_tokens = output_tokens
        .checked_mul(u64::from(fixture.failed_attempts))
        .ok_or_else(input_error)?;
    let total_tokens = output_tokens
        .checked_add(failed_attempt_tokens)
        .and_then(|value| value.checked_add(compression_tokens))
        .ok_or_else(input_error)?;
    let inference_cost_micros =
        (u128::from(total_tokens) * u128::from(fixture.cost_micros_per_1k_tokens) / 1_000) as u64;
    if inference_cost_micros > MAX_BENCHMARK_RESOURCE {
        return Err(input_error());
    }
    let local_cpu_ms = 1u64
        .checked_add((raw_text.len() + processing_bytes + content.len()).div_ceil(256) as u64)
        .and_then(|value| value.checked_add(u64::from(compression_work_count) * 2))
        .and_then(|value| value.checked_add(u64::from(rotation_count) * 2))
        .and_then(|value| value.checked_add(fixture.retrieval_sections.len() as u64))
        .ok_or_else(input_error)?;
    let local_memory_bytes = 4_096u64
        .checked_add(raw_text.len().max(content.len()) as u64)
        .and_then(|value| value.checked_add(fixture.retrieval_sections.len() as u64 * 64))
        .ok_or_else(input_error)?;
    let duration_ms = local_cpu_ms
        .checked_add(u64::from(fixture.failed_attempts) * 3)
        .and_then(|value| value.checked_add(u64::from(compression_work_count) * 2))
        .ok_or_else(input_error)?;
    let resources = BenchmarkResourceInput {
        local_cpu_ms,
        local_memory_bytes,
        duration_ms,
        inference_cost_micros,
    };
    validate_benchmark_resource_input(&resources)?;

    let expected_total = fixture.expected_evidence.len() as u64;
    let expected_preserved = fixture
        .expected_evidence
        .iter()
        .filter(|evidence| content.contains(evidence.as_str()))
        .count() as u64;
    let lost_information = expected_total - expected_preserved;
    let fixture_quality_percent = ((expected_preserved * 100) / expected_total) as u8;
    let recovery_success = lost_information == 0;
    let repeated_operations = if retrieval_enabled && recovery_success {
        0
    } else {
        u64::from(fixture.base_repeated_operations)
    };
    let diagnostics_preserved = filtered
        .as_ref()
        .map(|filtered| filtered.report.diagnostics_preserved as u64)
        .unwrap_or_else(|| diagnostic_lines(&fixture.input).len() as u64);
    let duplicates_folded = filtered
        .as_ref()
        .map(|filtered| filtered.report.duplicates_folded)
        .unwrap_or(0);
    let omitted_lines = filtered
        .as_ref()
        .map(|filtered| filtered.report.omitted_lines as u64)
        .unwrap_or(0);
    let rotation_frequency_percent = (u64::from(rotation_count) * 100)
        .checked_div(u64::from(compression_requests))
        .unwrap_or(0) as u8;

    Ok(ContextBenchmarkRow {
        configuration,
        fixture_id: fixture.fixture_id.clone(),
        workload: fixture.workload,
        fixture_only: true,
        label: BENCHMARK_RESOURCE_LABEL.to_string(),
        production_savings_claim: false,
        validated_completion: None,
        validated_quality: None,
        validated_completion_label: BENCHMARK_NOT_MEASURED_LABEL.to_string(),
        validated_quality_label: BENCHMARK_NOT_MEASURED_LABEL.to_string(),
        fixture_quality_percent,
        quality_label: BENCHMARK_QUALITY_LABEL.to_string(),
        pipeline_stages: stages,
        input_tokens_estimated: input_tokens,
        output_tokens_estimated: output_tokens,
        compression_tokens_estimated: compression_tokens,
        failed_attempts: fixture.failed_attempts,
        failed_attempt_tokens_estimated: failed_attempt_tokens,
        total_tokens_estimated: total_tokens,
        token_label: BENCHMARK_TOKEN_LABEL.to_string(),
        cache_usage,
        cache_control,
        stable_prefix_tokens_estimated: stable_prefix_tokens,
        resources,
        resource_label: BENCHMARK_RESOURCE_LABEL.to_string(),
        inference_cost_label: BENCHMARK_COST_LABEL.to_string(),
        expected_evidence_total: expected_total,
        expected_evidence_preserved: expected_preserved,
        lost_information_count: lost_information,
        retrieval_omitted_sections: omitted_sections as u64,
        repeated_operations,
        recovery_success,
        diagnostics_preserved,
        duplicates_folded,
        omitted_lines,
        compression_omitted_lines,
        compression_requests,
        compression_work_count,
        rotation_count,
        rotation_frequency_percent,
        adaptive_profile,
        profile_max_pressure_percent,
        pressure_percent,
        pressure_stage,
        external_requests_issued,
    })
}

fn aggregate_configuration(
    configuration: BenchmarkConfiguration,
    rows: &[ContextBenchmarkRow],
) -> Result<ContextBenchmarkAggregate, ContextError> {
    let config_rows: Vec<&ContextBenchmarkRow> = rows
        .iter()
        .filter(|row| row.configuration == configuration)
        .collect();
    if config_rows.len() != BENCHMARK_FIXTURE_COUNT {
        return Err(ContextError::Rule("context_benchmark_input"));
    }
    let mut total_input = 0u64;
    let mut total_output = 0u64;
    let mut total_compression = 0u64;
    let mut total_failed_tokens = 0u64;
    let mut total_tokens = 0u64;
    let mut total_cost = 0u64;
    let mut total_cpu = 0u64;
    let mut peak_memory = 0u64;
    let mut total_duration = 0u64;
    let mut total_lost = 0u64;
    let mut total_repeated = 0u64;
    let mut recovery_count = 0usize;
    let mut total_failed_attempts = 0u64;
    let mut total_requests = 0u64;
    let mut total_work = 0u64;
    let mut total_rotations = 0u64;
    let mut expected_total = 0u64;
    let mut expected_preserved = 0u64;
    let mut external = 0u64;
    for row in &config_rows {
        total_input = total_input
            .checked_add(row.input_tokens_estimated)
            .ok_or(ContextError::Rule("context_benchmark_input"))?;
        total_output = total_output
            .checked_add(row.output_tokens_estimated)
            .ok_or(ContextError::Rule("context_benchmark_input"))?;
        total_compression = total_compression
            .checked_add(row.compression_tokens_estimated)
            .ok_or(ContextError::Rule("context_benchmark_input"))?;
        total_failed_tokens = total_failed_tokens
            .checked_add(row.failed_attempt_tokens_estimated)
            .ok_or(ContextError::Rule("context_benchmark_input"))?;
        total_tokens = total_tokens
            .checked_add(row.total_tokens_estimated)
            .ok_or(ContextError::Rule("context_benchmark_input"))?;
        total_cost = total_cost
            .checked_add(row.resources.inference_cost_micros)
            .ok_or(ContextError::Rule("context_benchmark_input"))?;
        total_cpu = total_cpu
            .checked_add(row.resources.local_cpu_ms)
            .ok_or(ContextError::Rule("context_benchmark_input"))?;
        peak_memory = peak_memory.max(row.resources.local_memory_bytes);
        total_duration = total_duration
            .checked_add(row.resources.duration_ms)
            .ok_or(ContextError::Rule("context_benchmark_input"))?;
        total_lost += row.lost_information_count;
        total_repeated += row.repeated_operations;
        if row.recovery_success {
            recovery_count += 1;
        }
        total_failed_attempts += u64::from(row.failed_attempts);
        total_requests += u64::from(row.compression_requests);
        total_work += u64::from(row.compression_work_count);
        total_rotations += u64::from(row.rotation_count);
        expected_total += row.expected_evidence_total;
        expected_preserved += row.expected_evidence_preserved;
        external = external
            .checked_add(row.external_requests_issued)
            .ok_or(ContextError::Rule("context_benchmark_input"))?;
    }
    if expected_total == 0 {
        return Err(ContextError::Rule("context_benchmark_input"));
    }
    let fixture_quality_percent = ((expected_preserved * 100) / expected_total) as u8;
    let rotation_frequency_percent = (total_rotations * 100)
        .checked_div(total_requests)
        .unwrap_or(0) as u8;
    let estimated_cache_input = total_output.max(1);
    if estimated_cache_input > crate::cache::MAX_CACHE_TOKENS {
        return Err(ContextError::Rule("context_benchmark_input"));
    }
    let cache_usage = measure_cache_usage(&CacheMeasurementInput {
        reported: None,
        estimated_input_tokens: Some(estimated_cache_input),
    })?;
    Ok(ContextBenchmarkAggregate {
        configuration,
        fixture_count: config_rows.len(),
        label: BENCHMARK_RESOURCE_LABEL.to_string(),
        fixture_only: true,
        production_savings_claim: false,
        validated_completion: None,
        validated_quality: None,
        validated_completion_label: BENCHMARK_NOT_MEASURED_LABEL.to_string(),
        validated_quality_label: BENCHMARK_NOT_MEASURED_LABEL.to_string(),
        fixture_quality_percent,
        quality_label: BENCHMARK_QUALITY_LABEL.to_string(),
        total_input_tokens_estimated: total_input,
        total_output_tokens_estimated: total_output,
        total_compression_tokens_estimated: total_compression,
        total_failed_attempt_tokens_estimated: total_failed_tokens,
        total_tokens_estimated: total_tokens,
        token_label: BENCHMARK_TOKEN_LABEL.to_string(),
        cache_usage,
        total_inference_cost_micros: total_cost,
        inference_cost_label: BENCHMARK_COST_LABEL.to_string(),
        total_local_cpu_ms: total_cpu,
        peak_local_memory_bytes: peak_memory,
        total_duration_ms: total_duration,
        resource_label: BENCHMARK_RESOURCE_LABEL.to_string(),
        total_lost_information: total_lost,
        total_repeated_operations: total_repeated,
        recovery_success_count: recovery_count,
        total_failed_attempts,
        total_compression_requests: total_requests,
        total_compression_work: total_work,
        total_rotation_count: total_rotations,
        rotation_frequency_percent,
        token_reduction_percent_vs_unoptimized: 0,
        tokens_per_validated_success: None,
        resources_per_validated_success: None,
        savings_claim_allowed: false,
        savings_claim_label: "savings_claim_validated_completion_missing".to_string(),
        external_requests_issued: external,
    })
}

fn validate_benchmark_result(result: &ContextBenchmark) -> Result<(), ContextError> {
    let invalid = || ContextError::Rule("context_benchmark_input");
    if result.suite_id != BENCHMARK_SUITE_ID
        || result.fixture_count != BENCHMARK_FIXTURE_COUNT
        || result.configuration_count != BENCHMARK_CONFIGURATION_COUNT
        || result.rows.len() != BENCHMARK_ROW_COUNT
        || result.configurations.len() != BENCHMARK_CONFIGURATION_COUNT
        || result.label != BENCHMARK_RESOURCE_LABEL
        || !result.fixture_only
        || result.production_savings_claim
        || result.validated_completion_label != BENCHMARK_NOT_MEASURED_LABEL
        || result.validated_quality_label != BENCHMARK_NOT_MEASURED_LABEL
        || result.external_requests_issued() != 0
    {
        return Err(invalid());
    }
    for (index, configuration) in BENCHMARK_CONFIGURATION_ORDER.into_iter().enumerate() {
        if result.configurations[index].configuration != configuration {
            return Err(invalid());
        }
        let expected_slice =
            &result.rows[index * BENCHMARK_FIXTURE_COUNT..(index + 1) * BENCHMARK_FIXTURE_COUNT];
        for (fixture_index, row) in expected_slice.iter().enumerate() {
            if row.configuration != configuration
                || row.workload != BENCHMARK_WORKLOAD_ORDER[fixture_index]
                || !row.fixture_only
                || row.label != BENCHMARK_RESOURCE_LABEL
                || row.production_savings_claim
                || row.validated_completion.is_some()
                || row.validated_quality.is_some()
                || row.validated_completion_label != BENCHMARK_NOT_MEASURED_LABEL
                || row.validated_quality_label != BENCHMARK_NOT_MEASURED_LABEL
                || row.quality_label != BENCHMARK_QUALITY_LABEL
                || row.token_label != BENCHMARK_TOKEN_LABEL
                || row.cache_usage.label != CacheMeasurementLabel::Estimated
                || row.cache_usage.cache_read_tokens.is_some()
                || row.cache_usage.cache_write_tokens.is_some()
                || row.cache_usage.uncached_input_tokens.is_some()
                || row.cache_usage.cache_hit_rate_percent.is_some()
                || row.resource_label != BENCHMARK_RESOURCE_LABEL
                || row.inference_cost_label != BENCHMARK_COST_LABEL
                || row.external_requests_issued != 0
                || row.expected_evidence_preserved + row.lost_information_count
                    != row.expected_evidence_total
            {
                return Err(invalid());
            }
            let adaptive = configuration == BenchmarkConfiguration::FullAdaptive;
            let adaptive_fields_present = row.adaptive_profile.is_some()
                && row.profile_max_pressure_percent.is_some()
                && row.pressure_percent.is_some()
                && row.pressure_stage.is_some()
                && row.cache_control.is_some()
                && row.stable_prefix_tokens_estimated.is_some();
            if adaptive_fields_present != adaptive
                || row
                    .profile_max_pressure_percent
                    .is_some_and(|value| value == 0 || value > 95)
                || row.pressure_percent.is_some_and(|value| value > 100)
                || !matches!(
                    configuration,
                    BenchmarkConfiguration::FilteringPlusRetrieval
                        | BenchmarkConfiguration::FullAdaptive
                ) && row.retrieval_omitted_sections != 0
                || !matches!(
                    configuration,
                    BenchmarkConfiguration::FilteringPlusSemanticCompression
                        | BenchmarkConfiguration::FullAdaptive
                ) && (row.compression_requests != 0
                    || row.compression_work_count != 0
                    || row.rotation_count != 0)
            {
                return Err(invalid());
            }
            validate_benchmark_resource_input(&row.resources)?;
        }
        let aggregate = &result.configurations[index];
        if !aggregate.fixture_only
            || aggregate.label != BENCHMARK_RESOURCE_LABEL
            || aggregate.production_savings_claim
            || aggregate.validated_completion.is_some()
            || aggregate.validated_quality.is_some()
            || aggregate.validated_completion_label != BENCHMARK_NOT_MEASURED_LABEL
            || aggregate.validated_quality_label != BENCHMARK_NOT_MEASURED_LABEL
            || aggregate.quality_label != BENCHMARK_QUALITY_LABEL
            || aggregate.token_label != BENCHMARK_TOKEN_LABEL
            || aggregate.inference_cost_label != BENCHMARK_COST_LABEL
            || aggregate.resource_label != BENCHMARK_RESOURCE_LABEL
            || aggregate.cache_usage.label != CacheMeasurementLabel::Estimated
            || aggregate.cache_usage.cache_read_tokens.is_some()
            || aggregate.cache_usage.cache_write_tokens.is_some()
            || aggregate.cache_usage.uncached_input_tokens.is_some()
            || aggregate.cache_usage.cache_hit_rate_percent.is_some()
            || aggregate.cache_usage.estimated_input_tokens.is_none()
            || aggregate.tokens_per_validated_success.is_some()
            || aggregate.resources_per_validated_success.is_some()
            || aggregate.savings_claim_allowed
            || aggregate.external_requests_issued != 0
        {
            return Err(invalid());
        }
    }
    Ok(())
}

impl ContextBenchmark {
    pub fn external_requests_issued(&self) -> u64 {
        self.rows
            .iter()
            .map(|row| row.external_requests_issued)
            .sum::<u64>()
            + self
                .configurations
                .iter()
                .map(|aggregate| aggregate.external_requests_issued)
                .sum::<u64>()
    }
}

/// Runs the five Round 6 Q93 configurations in fixed order over the twelve
/// recorded workloads. The result is deterministic, labelled
/// `fixture_estimate`/`estimated`/`not_measured`, makes zero provider,
/// model, embedding, ranking or network requests and never claims production
/// savings.
pub fn run_five_configuration_benchmark() -> Result<ContextBenchmark, ContextError> {
    let suite = benchmark_fixture_suite()?;
    let mut rows = Vec::with_capacity(BENCHMARK_ROW_COUNT);
    for configuration in BENCHMARK_CONFIGURATION_ORDER {
        for fixture in &suite {
            rows.push(run_row(configuration, fixture)?);
        }
    }
    let mut configurations = Vec::with_capacity(BENCHMARK_CONFIGURATION_COUNT);
    for configuration in BENCHMARK_CONFIGURATION_ORDER {
        configurations.push(aggregate_configuration(configuration, &rows)?);
    }
    let baseline_total = configurations[0].total_tokens_estimated;
    for aggregate in &mut configurations {
        if aggregate.configuration != BenchmarkConfiguration::Unoptimized {
            aggregate.token_reduction_percent_vs_unoptimized =
                ((baseline_total.saturating_sub(aggregate.total_tokens_estimated) * 100)
                    .checked_div(baseline_total)
                    .unwrap_or(0)) as u32;
        }
    }
    let result = ContextBenchmark {
        suite_id: BENCHMARK_SUITE_ID.to_string(),
        label: BENCHMARK_RESOURCE_LABEL.to_string(),
        fixture_only: true,
        production_savings_claim: false,
        validated_completion_label: BENCHMARK_NOT_MEASURED_LABEL.to_string(),
        validated_quality_label: BENCHMARK_NOT_MEASURED_LABEL.to_string(),
        note: "fixture evidence only; estimated tokens and fixture resource values, not measured production savings or validated completion".to_string(),
        fixture_count: suite.len(),
        configuration_count: configurations.len(),
        configurations,
        rows,
    };
    validate_benchmark_result(&result)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn row_for(
        result: &ContextBenchmark,
        configuration: BenchmarkConfiguration,
        workload: BenchmarkWorkload,
    ) -> &ContextBenchmarkRow {
        result
            .rows
            .iter()
            .find(|row| row.configuration == configuration && row.workload == workload)
            .expect("row")
    }

    fn aggregate_for(
        result: &ContextBenchmark,
        configuration: BenchmarkConfiguration,
    ) -> &ContextBenchmarkAggregate {
        result
            .configurations
            .iter()
            .find(|aggregate| aggregate.configuration == configuration)
            .expect("aggregate")
    }

    #[test]
    fn fixture_suite_has_twelve_ordered_workloads_and_matches_files() {
        let suite = benchmark_fixture_suite().expect("suite");
        assert_eq!(suite.len(), BENCHMARK_FIXTURE_COUNT);
        for (index, fixture) in suite.iter().enumerate() {
            assert_eq!(fixture.workload, BENCHMARK_WORKLOAD_ORDER[index]);
            assert!(descriptor_for(fixture.category).is_some());
            assert!(!fixture.expected_evidence.is_empty());
            assert_eq!(
                BenchmarkWorkload::parse(fixture.workload.as_str()),
                Some(fixture.workload)
            );
            assert_eq!(
                BenchmarkConfiguration::parse(
                    BENCHMARK_CONFIGURATION_ORDER[index % BENCHMARK_CONFIGURATION_COUNT].as_str()
                ),
                Some(BENCHMARK_CONFIGURATION_ORDER[index % BENCHMARK_CONFIGURATION_COUNT])
            );
        }
        let directory =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/context/benchmark");
        for (name, source) in BENCHMARK_FIXTURE_SOURCES {
            let on_disk = std::fs::read_to_string(directory.join(name)).expect("fixture file");
            assert_eq!(
                on_disk, source,
                "fixture {name} drifted from embedded source"
            );
        }
        let mut mutated = suite[0].clone();
        mutated.expected_evidence.clear();
        assert_eq!(
            validate_benchmark_fixture(&mutated)
                .expect_err("invalid fixture")
                .label(),
            "context_benchmark_input"
        );
        let mut oversized = suite[0].clone();
        oversized.filter_max_bytes = MIN_FILTER_BYTES - 1;
        assert_eq!(
            validate_benchmark_fixture(&oversized)
                .expect_err("bounds")
                .label(),
            "context_benchmark_input"
        );
        let mut unknown_field = BENCHMARK_FIXTURE_SOURCES[0].1.to_string();
        unknown_field = unknown_field.replacen("{\n", "{\n  \"unexpected\": 1,\n", 1);
        assert!(serde_json::from_str::<BenchmarkFixture>(&unknown_field).is_err());
        assert_eq!(
            parse_benchmark_fixture(&unknown_field)
                .expect_err("unknown field")
                .label(),
            "context_benchmark_input"
        );
        assert_eq!(
            parse_benchmark_fixture("not json")
                .expect_err("malformed")
                .label(),
            "context_benchmark_input"
        );
        let mut duplicate = suite.clone();
        duplicate[1].fixture_id = duplicate[0].fixture_id.clone();
        assert_eq!(
            validate_benchmark_suite(&duplicate)
                .expect_err("duplicate id")
                .label(),
            "context_benchmark_input"
        );
        let mut misordered = suite.clone();
        misordered.swap(0, 1);
        assert_eq!(
            validate_benchmark_suite(&misordered)
                .expect_err("misordered")
                .label(),
            "context_benchmark_input"
        );
        let mut control_input = suite[0].clone();
        control_input.input = format!("{}\r\n{}", control_input.input, control_input.input);
        assert_eq!(
            validate_benchmark_fixture(&control_input)
                .expect_err("control character")
                .label(),
            "context_benchmark_input"
        );
        let mut overflow_fixture = suite[0].clone();
        overflow_fixture.filter_max_bytes = 256;
        overflow_fixture.input = format!("error: {}\n", "x".repeat(300));
        assert_eq!(
            validate_benchmark_fixture(&overflow_fixture)
                .expect_err("diagnostic overflow")
                .label(),
            "context_benchmark_input"
        );
        let mut large_section_content = suite[0].clone();
        large_section_content.filter_max_bytes = 4_096;
        large_section_content.input = "x".repeat(4_080);
        assert_eq!(
            validate_benchmark_fixture(&large_section_content)
                .expect_err("cache section bound")
                .label(),
            "context_benchmark_input"
        );
        let mut protected_overflow = suite[0].clone();
        protected_overflow.context_capacity_tokens = 256;
        protected_overflow.task_query = "𝄞".repeat(256);
        assert_eq!(
            validate_benchmark_fixture(&protected_overflow)
                .expect_err("capacity")
                .label(),
            "context_benchmark_input"
        );
    }

    #[test]
    fn five_configurations_run_deterministically_labelled_and_in_fixed_order() {
        let first = run_five_configuration_benchmark().expect("benchmark");
        let second = run_five_configuration_benchmark().expect("benchmark");
        assert_eq!(first, second);
        assert_eq!(first.suite_id, BENCHMARK_SUITE_ID);
        assert!(first.fixture_only);
        assert!(!first.production_savings_claim);
        assert_eq!(first.rows.len(), BENCHMARK_ROW_COUNT);
        assert_eq!(first.fixture_count, BENCHMARK_FIXTURE_COUNT);
        assert_eq!(first.configuration_count, BENCHMARK_CONFIGURATION_COUNT);
        let order: Vec<BenchmarkConfiguration> = first
            .configurations
            .iter()
            .map(|aggregate| aggregate.configuration)
            .collect();
        assert_eq!(order, BENCHMARK_CONFIGURATION_ORDER);
        for row in &first.rows {
            assert!(row.fixture_only);
            assert_eq!(row.label, BENCHMARK_RESOURCE_LABEL);
            assert!(!row.production_savings_claim);
            assert_eq!(row.validated_completion, None);
            assert_eq!(row.validated_quality, None);
            assert_eq!(row.validated_completion_label, BENCHMARK_NOT_MEASURED_LABEL);
            assert_eq!(row.validated_quality_label, BENCHMARK_NOT_MEASURED_LABEL);
            assert_eq!(row.token_label, BENCHMARK_TOKEN_LABEL);
            assert_eq!(row.quality_label, BENCHMARK_QUALITY_LABEL);
            assert_eq!(row.resource_label, BENCHMARK_RESOURCE_LABEL);
            assert_eq!(row.inference_cost_label, BENCHMARK_COST_LABEL);
            assert_eq!(row.cache_usage.label, CacheMeasurementLabel::Estimated);
            assert_eq!(row.cache_usage.cache_read_tokens, None);
            assert_eq!(row.cache_usage.cache_write_tokens, None);
            assert_eq!(row.cache_usage.uncached_input_tokens, None);
            assert_eq!(row.cache_usage.cache_hit_rate_percent, None);
            assert_eq!(row.external_requests_issued, 0);
            let expected_stages_owned: Vec<&str> = match row.configuration {
                BenchmarkConfiguration::Unoptimized => vec!["unoptimized_baseline"],
                BenchmarkConfiguration::DeterministicOnly => vec!["deterministic_filter"],
                BenchmarkConfiguration::FilteringPlusRetrieval => {
                    vec!["deterministic_filter", "retrieval_selection"]
                }
                BenchmarkConfiguration::FilteringPlusSemanticCompression => {
                    vec!["deterministic_filter", "semantic_compression"]
                }
                BenchmarkConfiguration::FullAdaptive => vec![
                    "deterministic_filter",
                    "retrieval_selection",
                    "semantic_compression",
                    "adaptive_profile",
                    "cache_ordering",
                ],
            };
            assert_eq!(row.pipeline_stages, expected_stages_owned);
        }
        let unoptimized = aggregate_for(&first, BenchmarkConfiguration::Unoptimized);
        let deterministic = aggregate_for(&first, BenchmarkConfiguration::DeterministicOnly);
        let retrieval = aggregate_for(&first, BenchmarkConfiguration::FilteringPlusRetrieval);
        let semantic = aggregate_for(
            &first,
            BenchmarkConfiguration::FilteringPlusSemanticCompression,
        );
        let adaptive = aggregate_for(&first, BenchmarkConfiguration::FullAdaptive);
        assert!(
            deterministic.total_output_tokens_estimated < unoptimized.total_output_tokens_estimated
        );
        assert!(
            retrieval.total_output_tokens_estimated < deterministic.total_output_tokens_estimated
        );
        assert!(
            semantic.total_output_tokens_estimated < deterministic.total_output_tokens_estimated
        );
        assert!(adaptive.total_output_tokens_estimated <= retrieval.total_output_tokens_estimated);
        assert!(adaptive.total_output_tokens_estimated <= semantic.total_output_tokens_estimated);
        assert!(deterministic.token_reduction_percent_vs_unoptimized > 0);
        assert!(adaptive.token_reduction_percent_vs_unoptimized > 0);
        assert_eq!(unoptimized.token_reduction_percent_vs_unoptimized, 0);
        // Total tokens include failed-attempt and compression work, so output
        // token ordering is not a total-token savings claim.
        assert!(semantic.total_tokens_estimated > deterministic.total_tokens_estimated);
        assert!(adaptive.total_tokens_estimated > retrieval.total_tokens_estimated);
        assert_eq!(unoptimized.recovery_success_count, BENCHMARK_FIXTURE_COUNT);
        assert_eq!(unoptimized.total_lost_information, 0);
        assert_eq!(unoptimized.fixture_quality_percent, 100);
        assert_eq!(unoptimized.total_compression_requests, 0);
        assert_eq!(unoptimized.total_rotation_count, 0);
        assert!(first.configurations.iter().all(|aggregate| {
            !aggregate.production_savings_claim
                && !aggregate.savings_claim_allowed
                && aggregate.validated_completion.is_none()
                && aggregate.validated_quality.is_none()
                && aggregate.tokens_per_validated_success.is_none()
                && aggregate.resources_per_validated_success.is_none()
                && aggregate.savings_claim_label == "savings_claim_validated_completion_missing"
                && aggregate.external_requests_issued == 0
                && aggregate.cache_usage.label == CacheMeasurementLabel::Estimated
                && aggregate.cache_usage.cache_read_tokens.is_none()
                && aggregate.cache_usage.cache_write_tokens.is_none()
                && aggregate.cache_usage.uncached_input_tokens.is_none()
                && aggregate.cache_usage.cache_hit_rate_percent.is_none()
                && aggregate.cache_usage.estimated_input_tokens
                    == Some(aggregate.total_output_tokens_estimated)
        }));
    }

    #[test]
    fn lost_information_recovery_and_repeated_operations_are_honest() {
        let result = run_five_configuration_benchmark().expect("benchmark");
        let cross = BenchmarkWorkload::CrossProjectProbes;
        let unoptimized = row_for(&result, BenchmarkConfiguration::Unoptimized, cross);
        assert!(unoptimized.recovery_success);
        assert_eq!(unoptimized.lost_information_count, 0);
        assert_eq!(unoptimized.fixture_quality_percent, 100);
        for configuration in [
            BenchmarkConfiguration::FilteringPlusRetrieval,
            BenchmarkConfiguration::FullAdaptive,
        ] {
            let row = row_for(&result, configuration, cross);
            assert!(!row.recovery_success);
            assert!(row.lost_information_count > 0);
            assert!(row.retrieval_omitted_sections > 0);
            assert!(row.fixture_quality_percent < 100);
            assert_eq!(row.repeated_operations, 2);
        }
        let retrieval = row_for(
            &result,
            BenchmarkConfiguration::FilteringPlusRetrieval,
            BenchmarkWorkload::FailingTests,
        );
        assert!(retrieval.recovery_success);
        assert_eq!(retrieval.lost_information_count, 0);
        assert!(retrieval.retrieval_omitted_sections > 0);
        assert_eq!(retrieval.repeated_operations, 0);
        assert_eq!(
            retrieval.pipeline_stages,
            vec!["deterministic_filter", "retrieval_selection"]
        );
        let deterministic = row_for(
            &result,
            BenchmarkConfiguration::DeterministicOnly,
            BenchmarkWorkload::FailingTests,
        );
        assert_eq!(deterministic.repeated_operations, 4);
        assert_eq!(deterministic.retrieval_omitted_sections, 0);
        assert_eq!(deterministic.pipeline_stages, vec!["deterministic_filter"]);
        let semantic = row_for(
            &result,
            BenchmarkConfiguration::FilteringPlusSemanticCompression,
            BenchmarkWorkload::FailingTests,
        );
        assert!(semantic.recovery_success);
        assert!(semantic.compression_omitted_lines > 0);
        assert_eq!(
            semantic.pipeline_stages,
            vec!["deterministic_filter", "semantic_compression"]
        );
        for row in &result.rows {
            assert_eq!(
                row.expected_evidence_preserved + row.lost_information_count,
                row.expected_evidence_total
            );
            assert_eq!(row.recovery_success, row.lost_information_count == 0);
            assert_eq!(
                row.fixture_quality_percent,
                (row.expected_evidence_preserved * 100 / row.expected_evidence_total) as u8
            );
        }
    }

    #[test]
    fn compression_work_failed_attempts_and_rotation_are_counted() {
        let result = run_five_configuration_benchmark().expect("benchmark");
        for workload in [
            BenchmarkWorkload::LongCodingSessions,
            BenchmarkWorkload::ProviderFailover,
        ] {
            for configuration in [
                BenchmarkConfiguration::FilteringPlusSemanticCompression,
                BenchmarkConfiguration::FullAdaptive,
            ] {
                let row = row_for(&result, configuration, workload);
                assert_eq!(row.compression_requests, 4);
                assert_eq!(row.compression_work_count, 3);
                assert_eq!(row.rotation_count, 1);
                assert_eq!(row.rotation_frequency_percent, 25);
                assert!(row.compression_tokens_estimated > 0);
            }
        }
        let unoptimized = row_for(
            &result,
            BenchmarkConfiguration::Unoptimized,
            BenchmarkWorkload::ProviderFailover,
        );
        assert_eq!(unoptimized.compression_requests, 0);
        assert_eq!(unoptimized.compression_work_count, 0);
        assert_eq!(unoptimized.rotation_count, 0);
        assert_eq!(unoptimized.rotation_frequency_percent, 0);
        assert_eq!(unoptimized.failed_attempts, 2);
        assert_eq!(
            unoptimized.resources.inference_cost_micros,
            ((u128::from(unoptimized.total_tokens_estimated) * 1300) / 1000) as u64
        );
        assert_eq!(
            unoptimized.failed_attempt_tokens_estimated,
            unoptimized.output_tokens_estimated * 2
        );
        assert_eq!(
            unoptimized.total_tokens_estimated,
            unoptimized.output_tokens_estimated
                + unoptimized.failed_attempt_tokens_estimated
                + unoptimized.compression_tokens_estimated
        );
        for row in &result.rows {
            assert_eq!(
                row.total_tokens_estimated,
                row.output_tokens_estimated
                    + row.failed_attempt_tokens_estimated
                    + row.compression_tokens_estimated
            );
            assert_eq!(
                row.failed_attempt_tokens_estimated,
                row.output_tokens_estimated * u64::from(row.failed_attempts)
            );
            assert_eq!(
                row.cache_usage.estimated_input_tokens,
                Some(row.output_tokens_estimated)
            );
            assert!(row.resources.inference_cost_micros <= MAX_BENCHMARK_RESOURCE);
        }
        let retrieval = aggregate_for(&result, BenchmarkConfiguration::FilteringPlusRetrieval);
        assert_eq!(retrieval.total_compression_requests, 0);
        assert_eq!(retrieval.total_rotation_count, 0);
        assert_eq!(retrieval.rotation_frequency_percent, 0);
        let adaptive = aggregate_for(&result, BenchmarkConfiguration::FullAdaptive);
        assert!(adaptive.total_compression_requests > 0);
        assert!(adaptive.total_rotation_count > 0);
        assert!(adaptive.total_failed_attempts > 0);
    }

    #[test]
    fn adaptive_profile_pressure_cache_plan_and_local_only_are_recorded() {
        let result = run_five_configuration_benchmark().expect("benchmark");
        for row in &result.rows {
            if row.configuration == BenchmarkConfiguration::FullAdaptive {
                assert!(row.adaptive_profile.is_some());
                assert_eq!(row.profile_max_pressure_percent, Some(85));
                assert!(row.pressure_percent.is_some());
                assert!(row.pressure_percent.unwrap_or(100) <= 85);
                assert!(row.pressure_stage.is_some());
                assert!(row.cache_control.is_some());
                assert!(row.stable_prefix_tokens_estimated.is_some());
                assert!(row.stable_prefix_tokens_estimated.unwrap_or(0) > 0);
            } else {
                assert!(row.adaptive_profile.is_none());
                assert!(row.profile_max_pressure_percent.is_none());
                assert!(row.pressure_percent.is_none());
                assert!(row.pressure_stage.is_none());
                assert!(row.cache_control.is_none());
                assert!(row.stable_prefix_tokens_estimated.is_none());
            }
        }
        let cross = row_for(
            &result,
            BenchmarkConfiguration::FullAdaptive,
            BenchmarkWorkload::CrossProjectProbes,
        );
        assert_eq!(cross.adaptive_profile.as_deref(), Some("local_only"));
        assert_eq!(cross.cache_control, Some(CacheControlKind::ExplicitPrefix));
        assert_eq!(cross.external_requests_issued, 0);
        let build = row_for(
            &result,
            BenchmarkConfiguration::FullAdaptive,
            BenchmarkWorkload::RepetitiveBuilds,
        );
        assert_eq!(build.adaptive_profile.as_deref(), Some("balanced"));
        // Local-only fixture blocks external compression candidates while
        // local candidates remain applicable, with zero external requests.
        let fixture = benchmark_fixture_suite()
            .expect("suite")
            .into_iter()
            .find(|fixture| fixture.workload == BenchmarkWorkload::CrossProjectProbes)
            .expect("cross fixture");
        let evaluation =
            evaluate_compression(&compression_input(&fixture, false)).expect("evaluate");
        assert_eq!(evaluation.external_requests_issued, 0);
        assert_eq!(evaluation.skipped_count, 2);
        assert!(
            evaluation
                .assessments
                .iter()
                .filter(|assessment| assessment.external)
                .all(|assessment| assessment.outcome == CompressionOutcome::Skip)
        );
        assert!(evaluation.applied_count >= 1);
        // A valid mismatched fixture keeps the external-processing gate
        // identical between the semantic and adaptive configurations.
        let mut mismatched = benchmark_fixture_suite()
            .expect("suite")
            .into_iter()
            .find(|fixture| fixture.workload == BenchmarkWorkload::RepetitiveBuilds)
            .expect("build fixture");
        mismatched.compression.profile_allow_external_processing = false;
        assert_eq!(validate_benchmark_fixture(&mismatched), Ok(()));
        let (_, settings) = adaptive_settings(&mismatched).expect("settings");
        let semantic_allow = effective_profile_allow_external(&mismatched, None);
        let adaptive_allow = effective_profile_allow_external(&mismatched, Some(settings));
        assert!(!semantic_allow);
        assert_eq!(semantic_allow, adaptive_allow);
        assert_eq!(
            evaluate_compression(&compression_input(&mismatched, semantic_allow))
                .expect("semantic evaluation"),
            evaluate_compression(&compression_input(&mismatched, adaptive_allow))
                .expect("adaptive evaluation")
        );
    }

    #[test]
    fn resource_bounds_and_savings_claims_refuse_token_only_evidence() {
        let valid = BenchmarkResourceInput {
            local_cpu_ms: 1,
            local_memory_bytes: 1,
            duration_ms: 1,
            inference_cost_micros: 0,
        };
        assert_eq!(validate_benchmark_resource_input(&valid), Ok(()));
        let max_valid = BenchmarkResourceInput {
            local_cpu_ms: MAX_BENCHMARK_RESOURCE,
            local_memory_bytes: MAX_BENCHMARK_RESOURCE,
            duration_ms: MAX_BENCHMARK_RESOURCE,
            inference_cost_micros: MAX_BENCHMARK_RESOURCE,
        };
        assert_eq!(validate_benchmark_resource_input(&max_valid), Ok(()));
        for invalid in [
            BenchmarkResourceInput {
                local_cpu_ms: 0,
                ..valid.clone()
            },
            BenchmarkResourceInput {
                local_memory_bytes: 0,
                ..valid.clone()
            },
            BenchmarkResourceInput {
                duration_ms: 0,
                ..valid.clone()
            },
            BenchmarkResourceInput {
                local_cpu_ms: MAX_BENCHMARK_RESOURCE + 1,
                ..valid.clone()
            },
            BenchmarkResourceInput {
                inference_cost_micros: MAX_BENCHMARK_RESOURCE + 1,
                ..valid.clone()
            },
            BenchmarkResourceInput {
                local_memory_bytes: MAX_BENCHMARK_RESOURCE + 1,
                ..valid.clone()
            },
            BenchmarkResourceInput {
                duration_ms: MAX_BENCHMARK_RESOURCE + 1,
                ..valid.clone()
            },
        ] {
            assert_eq!(
                validate_benchmark_resource_input(&invalid)
                    .expect_err("must refuse")
                    .label(),
                "context_benchmark_input"
            );
        }

        let base = SavingsClaimInput {
            configuration: BenchmarkConfiguration::FullAdaptive,
            baseline_configuration: BenchmarkConfiguration::Unoptimized,
            token_reduction_percent: 60,
            validated_completion: None,
            validated_quality: None,
            baseline_validated_quality: None,
            tokens_per_validated_success: None,
            baseline_tokens_per_validated_success: None,
        };
        let token_only = evaluate_savings_claim(&base).expect("decision");
        assert!(!token_only.allowed);
        assert_eq!(
            token_only.label,
            "savings_claim_validated_completion_missing"
        );

        let mut input = base.clone();
        input.validated_completion = Some(true);
        let missing_quality = evaluate_savings_claim(&input).expect("decision");
        assert_eq!(
            missing_quality.label,
            "savings_claim_validated_quality_missing"
        );

        input.validated_quality = Some(90);
        input.baseline_validated_quality = Some(100);
        let regressed = evaluate_savings_claim(&input).expect("decision");
        assert_eq!(regressed.label, "savings_claim_quality_regressed");

        input.validated_quality = Some(100);
        let token_reduction_only = evaluate_savings_claim(&input).expect("decision");
        assert_eq!(
            token_reduction_only.label,
            "savings_claim_resources_missing"
        );
        assert!(!token_reduction_only.allowed);

        input.tokens_per_validated_success = Some(500);
        input.baseline_tokens_per_validated_success = Some(500);
        let not_demonstrated = evaluate_savings_claim(&input).expect("decision");
        assert_eq!(not_demonstrated.label, "savings_claim_not_demonstrated");

        input.tokens_per_validated_success = Some(400);
        let supported = evaluate_savings_claim(&input).expect("decision");
        assert!(supported.allowed);
        assert_eq!(supported.label, "savings_claim_supported");

        let mut bad_bounds = base.clone();
        bad_bounds.token_reduction_percent = 101;
        assert_eq!(
            evaluate_savings_claim(&bad_bounds)
                .expect_err("bounds")
                .label(),
            "context_benchmark_input"
        );
        for invalid_claim in [
            SavingsClaimInput {
                validated_quality: Some(101),
                ..input.clone()
            },
            SavingsClaimInput {
                baseline_validated_quality: Some(101),
                ..input.clone()
            },
            SavingsClaimInput {
                tokens_per_validated_success: Some(0),
                ..input.clone()
            },
            SavingsClaimInput {
                baseline_tokens_per_validated_success: Some(0),
                ..input.clone()
            },
            SavingsClaimInput {
                configuration: BenchmarkConfiguration::Unoptimized,
                baseline_configuration: BenchmarkConfiguration::Unoptimized,
                ..input.clone()
            },
            SavingsClaimInput {
                baseline_configuration: BenchmarkConfiguration::DeterministicOnly,
                ..input.clone()
            },
        ] {
            assert_eq!(
                evaluate_savings_claim(&invalid_claim)
                    .expect_err("invalid claim")
                    .label(),
                "context_benchmark_input"
            );
        }
    }

    #[test]
    fn result_contains_no_canary_or_forbidden_fields_and_serde_is_strict() {
        let result = run_five_configuration_benchmark().expect("benchmark");
        let serialized = serde_json::to_string(&result).expect("serialize");
        assert!(!serialized.contains(BENCHMARK_CANARY));
        let suite = benchmark_fixture_suite().expect("suite");
        assert!(
            suite
                .iter()
                .any(|fixture| fixture.input.contains(BENCHMARK_CANARY))
        );
        for forbidden in [
            "hidden_reasoning",
            "chain_of_thought",
            "reasoning_handle",
            "provider_session_id",
            "cache_key",
            "raw_input",
        ] {
            assert!(!serialized.contains(forbidden), "contains {forbidden}");
        }
        let mut value = serde_json::to_value(&result).expect("value");
        value
            .as_object_mut()
            .expect("object")
            .insert("unexpected".to_string(), serde_json::json!(true));
        assert!(serde_json::from_value::<ContextBenchmark>(value).is_err());
        let mut row_value = serde_json::to_value(&result.rows[0]).expect("row value");
        row_value
            .as_object_mut()
            .expect("row object")
            .insert("unexpected".to_string(), serde_json::json!(true));
        assert!(serde_json::from_value::<ContextBenchmarkRow>(row_value).is_err());
        let mut aggregate_value =
            serde_json::to_value(&result.configurations[0]).expect("agg value");
        aggregate_value
            .as_object_mut()
            .expect("agg object")
            .insert("unexpected".to_string(), serde_json::json!(true));
        assert!(serde_json::from_value::<ContextBenchmarkAggregate>(aggregate_value).is_err());
    }
}
