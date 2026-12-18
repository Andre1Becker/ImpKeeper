//! WP07 context engine: deterministic filters, retained-artifact policy,
//! dynamic context budget pressure, semantic-compression request counting and
//! rotation decisions.
//!
//! The crate is pure and fixture-only: it makes no provider, model, network,
//! embedding or ranking call, and every threshold is a deterministic function
//! of its inputs (no wall-clock read and no sleep).

use thiserror::Error;

pub mod benchmark;
pub mod filter;
pub mod pressure;

pub use benchmark::{
    BENCHMARK_FIXTURE_ID, BenchmarkBaseline, BenchmarkRow, fixture_baseline_log,
    run_fixture_baseline,
};
pub use filter::{
    DEFAULT_FILTER_BYTES, FilterCategory, FilterDescriptor, FilterReport, FilteredText,
    MAX_FILTER_BYTES, MIN_FILTER_BYTES, apply_filter, descriptor_for, detect_category,
    diagnostic_lines, estimate_tokens, filter_registry, is_diagnostic_line,
};
pub use pressure::{
    Allocation, AllocationInput, AllocationLine, AllocationRequest, CompressionDecision,
    ContextShareKind, ExternalProcessingKind, MAX_COMPRESSION_REQUESTS_BEFORE_ROTATION,
    MAX_CONTEXT_RESOURCE_TOKENS, PressureStage, RotationReason, RotationResource, SHARE_KINDS,
    SOFT_SHARE_PERCENT, allocate_context, authorize_external_processing,
    evaluate_compression_request, pressure_stage,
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
