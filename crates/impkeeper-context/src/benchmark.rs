//! Reproducible fixture benchmark baseline for the context pipeline. Results
//! are deterministic fixture estimates labelled `fixture_estimate`, never
//! measured production savings; completion/quality fields are `None` because
//! the fixture baseline does not run a model.

use serde::{Deserialize, Serialize};

use crate::ContextError;
use crate::filter::{FilterCategory, apply_filter, diagnostic_lines, estimate_tokens};

pub const BENCHMARK_FIXTURE_ID: &str = "context-fixture-baseline-1";
const BASELINE_FILTER_BYTES: usize = 512;
pub const BENCHMARK_LABEL: &str = "fixture_estimate";

/// Deterministic synthetic log with repetitive successes, a warning inside the
/// long log and a late failure; identical to the filter fixtures.
pub fn fixture_baseline_log() -> String {
    let mut log = String::new();
    log.push_str("INFO fixture build start\n");
    for _ in 0..40 {
        log.push_str("INFO compiling fixture module\n");
    }
    log.push_str("WARN deprecated fixture flag\n");
    log.push_str("INFO compiling fixture module\n");
    for _ in 0..20 {
        log.push_str("INFO running fixture test\n");
    }
    for index in 0..40 {
        log.push_str(&format!(
            "INFO fixture pipeline stage detail line {index:02}\n"
        ));
    }
    log.push_str("error: fixture assertion failed at src/lib.rs:42:9\n");
    log.push_str("FAILED fixture_test\n");
    log
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchmarkRow {
    pub configuration: String,
    pub fixture_only: bool,
    pub label: String,
    pub production_savings_claim: bool,
    pub validated_completion: Option<bool>,
    pub input_bytes: usize,
    pub output_bytes: usize,
    pub input_lines: usize,
    pub output_lines: usize,
    pub estimated_input_tokens: u64,
    pub estimated_output_tokens: u64,
    pub diagnostics_preserved: u64,
    pub duplicates_folded: u64,
    pub omitted_lines: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchmarkBaseline {
    pub fixture_id: String,
    pub label: String,
    pub fixture_only: bool,
    pub production_savings_claim: bool,
    pub note: String,
    pub configurations: Vec<BenchmarkRow>,
}

/// Runs the deterministic two-configuration fixture baseline (`unoptimized`
/// and `deterministic_only`) over the shared fixture log. No model, provider
/// or network call is made and no validated completion or production savings
/// are claimed.
pub fn run_fixture_baseline() -> Result<BenchmarkBaseline, ContextError> {
    let input = fixture_baseline_log();
    let diagnostics = diagnostic_lines(&input).len() as u64;
    let input_lines = input.split('\n').count();
    let unoptimized = BenchmarkRow {
        configuration: "unoptimized".to_string(),
        fixture_only: true,
        label: BENCHMARK_LABEL.to_string(),
        production_savings_claim: false,
        validated_completion: None,
        input_bytes: input.len(),
        output_bytes: input.len(),
        input_lines,
        output_lines: input_lines,
        estimated_input_tokens: estimate_tokens(input.len()),
        estimated_output_tokens: estimate_tokens(input.len()),
        diagnostics_preserved: diagnostics,
        duplicates_folded: 0,
        omitted_lines: 0,
    };
    let filtered = apply_filter(FilterCategory::Logs, &input, BASELINE_FILTER_BYTES)?;
    let deterministic = BenchmarkRow {
        configuration: "deterministic_only".to_string(),
        fixture_only: true,
        label: BENCHMARK_LABEL.to_string(),
        production_savings_claim: false,
        validated_completion: None,
        input_bytes: filtered.report.input_bytes,
        output_bytes: filtered.report.output_bytes,
        input_lines: filtered.report.input_lines,
        output_lines: filtered.report.output_lines,
        estimated_input_tokens: estimate_tokens(filtered.report.input_bytes),
        estimated_output_tokens: estimate_tokens(filtered.report.output_bytes),
        diagnostics_preserved: filtered.report.diagnostics_preserved as u64,
        duplicates_folded: filtered.report.duplicates_folded,
        omitted_lines: filtered.report.omitted_lines as u64,
    };
    Ok(BenchmarkBaseline {
        fixture_id: BENCHMARK_FIXTURE_ID.to_string(),
        label: BENCHMARK_LABEL.to_string(),
        fixture_only: true,
        production_savings_claim: false,
        note: "fixture evidence only; estimated tokens, not measured production savings or validated completion".to_string(),
        configurations: vec![unoptimized, deterministic],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_baseline_is_deterministic_labelled_and_preserves_diagnostics() {
        let first = run_fixture_baseline().expect("baseline");
        let second = run_fixture_baseline().expect("baseline");
        assert_eq!(first, second);
        assert_eq!(first.fixture_id, BENCHMARK_FIXTURE_ID);
        assert!(first.fixture_only);
        assert!(!first.production_savings_claim);
        assert_eq!(first.label, BENCHMARK_LABEL);
        assert_eq!(first.configurations.len(), 2);
        let unoptimized = &first.configurations[0];
        let deterministic = &first.configurations[1];
        assert_eq!(unoptimized.configuration, "unoptimized");
        assert_eq!(deterministic.configuration, "deterministic_only");
        for row in &first.configurations {
            assert!(row.fixture_only);
            assert_eq!(row.label, BENCHMARK_LABEL);
            assert!(!row.production_savings_claim);
            assert_eq!(row.validated_completion, None);
        }
        assert_eq!(
            unoptimized.diagnostics_preserved,
            deterministic.diagnostics_preserved
        );
        assert_eq!(unoptimized.diagnostics_preserved, 3);
        assert!(deterministic.output_bytes < unoptimized.output_bytes);
        assert!(deterministic.duplicates_folded > 0);
        assert!(deterministic.omitted_lines > 0);
        assert!(deterministic.output_bytes <= BASELINE_FILTER_BYTES);
    }
}
