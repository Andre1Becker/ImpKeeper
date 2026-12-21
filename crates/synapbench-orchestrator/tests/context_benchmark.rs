use std::path::PathBuf;

use synapbench_context::{
    BENCHMARK_CANARY, BENCHMARK_CONFIGURATION_COUNT, BENCHMARK_CONFIGURATION_ORDER,
    BENCHMARK_FIXTURE_COUNT, BENCHMARK_FIXTURE_SOURCES, BENCHMARK_ROW_COUNT, BENCHMARK_SUITE_ID,
    BENCHMARK_WORKLOAD_ORDER, BenchmarkConfiguration, BenchmarkResourceInput, BenchmarkWorkload,
    SavingsClaimInput, benchmark_fixture_suite, evaluate_savings_claim,
    run_five_configuration_benchmark, validate_benchmark_fixture,
    validate_benchmark_resource_input,
};
use synapbench_storage::MIGRATIONS;

fn sorted_keys(value: &serde_json::Value) -> Vec<String> {
    let mut keys: Vec<String> = value.as_object().expect("object").keys().cloned().collect();
    keys.sort();
    keys
}

#[test]
fn five_configuration_benchmark_contract_versions_fixtures_and_keysets_are_exact() {
    assert_eq!(synapbench_core::DB_SCHEMA_VERSION, 32);
    assert_eq!(synapbench_core::ORCHESTRATOR_CONTRACT_VERSION, 37);
    assert_eq!(synapbench_core::KNOWLEDGE_CONTRACT_VERSION, 5);
    assert_eq!(synapbench_core::CONTEXT_ENGINE_CONTRACT_VERSION, 6);
    assert_eq!(MIGRATIONS.len(), 32);
    assert_eq!(MIGRATIONS[19].name, "0020_context_inspector_cache");
    assert_eq!(MIGRATIONS[19].version, 20);
    assert_eq!(MIGRATIONS[20].name, "0021_project_knowledge");
    assert_eq!(MIGRATIONS[20].version, 21);
    assert_eq!(MIGRATIONS[21].name, "0022_knowledge_branch_scopes");
    assert_eq!(MIGRATIONS[21].version, 22);
    assert_eq!(MIGRATIONS[22].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(MIGRATIONS[22].version, 23);
    assert_eq!(MIGRATIONS[23].name, "0024_knowledge_retention_boundary");
    assert_eq!(MIGRATIONS[23].version, 24);
    assert_eq!(MIGRATIONS[24].name, "0025_knowledge_telemetry");
    assert_eq!(MIGRATIONS[24].version, 25);
    assert_eq!(MIGRATIONS[25].name, "0026_extensions");
    assert_eq!(MIGRATIONS[25].version, 26);
    assert_eq!(MIGRATIONS[26].name, "0027_extension_lockfile");
    assert_eq!(MIGRATIONS[26].version, 27);
    assert_eq!(MIGRATIONS[27].name, "0028_extension_workers");
    assert_eq!(MIGRATIONS[28].name, "0029_extension_hooks_workflows");
    assert_eq!(MIGRATIONS[27].version, 28);

    let first = run_five_configuration_benchmark().expect("benchmark");
    let second = run_five_configuration_benchmark().expect("benchmark");
    assert_eq!(first, second);
    assert_eq!(first.suite_id, BENCHMARK_SUITE_ID);
    assert_eq!(first.fixture_count, BENCHMARK_FIXTURE_COUNT);
    assert_eq!(first.configuration_count, BENCHMARK_CONFIGURATION_COUNT);
    assert_eq!(first.rows.len(), BENCHMARK_ROW_COUNT);
    assert_eq!(BENCHMARK_FIXTURE_COUNT, 12);
    assert_eq!(BENCHMARK_CONFIGURATION_COUNT, 5);
    assert_eq!(BENCHMARK_WORKLOAD_ORDER.len(), 12);

    let directory =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/context/benchmark");
    assert_eq!(BENCHMARK_FIXTURE_SOURCES.len(), 12);
    for (name, source) in BENCHMARK_FIXTURE_SOURCES {
        let on_disk = std::fs::read_to_string(directory.join(name)).expect("fixture file");
        assert_eq!(on_disk, source, "fixture {name} drifted");
    }
    let suite = benchmark_fixture_suite().expect("suite");
    assert_eq!(suite.len(), 12);
    for (index, fixture) in suite.iter().enumerate() {
        assert_eq!(fixture.workload, BENCHMARK_WORKLOAD_ORDER[index]);
        assert_eq!(
            BenchmarkWorkload::parse(fixture.workload.as_str()),
            Some(fixture.workload)
        );
    }

    let value = serde_json::to_value(&first).expect("value");
    let mut expected_top = vec![
        "configuration_count",
        "configurations",
        "fixture_count",
        "fixture_only",
        "label",
        "note",
        "production_savings_claim",
        "rows",
        "suite_id",
        "validated_completion_label",
        "validated_quality_label",
    ];
    expected_top.sort();
    assert_eq!(sorted_keys(&value), expected_top);
    let row_value = &value["rows"][0];
    let mut expected_row = vec![
        "adaptive_profile",
        "cache_control",
        "cache_usage",
        "compression_omitted_lines",
        "compression_requests",
        "compression_tokens_estimated",
        "compression_work_count",
        "configuration",
        "diagnostics_preserved",
        "duplicates_folded",
        "expected_evidence_preserved",
        "expected_evidence_total",
        "external_requests_issued",
        "failed_attempt_tokens_estimated",
        "failed_attempts",
        "fixture_id",
        "fixture_only",
        "fixture_quality_percent",
        "inference_cost_label",
        "input_tokens_estimated",
        "label",
        "lost_information_count",
        "omitted_lines",
        "output_tokens_estimated",
        "pipeline_stages",
        "profile_max_pressure_percent",
        "pressure_percent",
        "pressure_stage",
        "production_savings_claim",
        "quality_label",
        "recovery_success",
        "repeated_operations",
        "resource_label",
        "retrieval_omitted_sections",
        "resources",
        "rotation_count",
        "rotation_frequency_percent",
        "stable_prefix_tokens_estimated",
        "token_label",
        "total_tokens_estimated",
        "validated_completion",
        "validated_completion_label",
        "validated_quality",
        "validated_quality_label",
        "workload",
    ];
    expected_row.sort();
    assert_eq!(sorted_keys(row_value), expected_row);
    let aggregate_value = &value["configurations"][0];
    let mut expected_aggregate = vec![
        "cache_usage",
        "configuration",
        "external_requests_issued",
        "fixture_count",
        "fixture_only",
        "fixture_quality_percent",
        "inference_cost_label",
        "label",
        "peak_local_memory_bytes",
        "production_savings_claim",
        "quality_label",
        "recovery_success_count",
        "resource_label",
        "resources_per_validated_success",
        "rotation_frequency_percent",
        "savings_claim_allowed",
        "savings_claim_label",
        "token_label",
        "token_reduction_percent_vs_unoptimized",
        "tokens_per_validated_success",
        "total_compression_requests",
        "total_compression_tokens_estimated",
        "total_compression_work",
        "total_duration_ms",
        "total_failed_attempt_tokens_estimated",
        "total_failed_attempts",
        "total_inference_cost_micros",
        "total_input_tokens_estimated",
        "total_local_cpu_ms",
        "total_lost_information",
        "total_output_tokens_estimated",
        "total_repeated_operations",
        "total_rotation_count",
        "total_tokens_estimated",
        "validated_completion",
        "validated_completion_label",
        "validated_quality",
        "validated_quality_label",
    ];
    expected_aggregate.sort();
    assert_eq!(sorted_keys(aggregate_value), expected_aggregate);
    let serialized = serde_json::to_string(&value).expect("serialize");
    for forbidden in [
        "hidden_reasoning",
        "chain_of_thought",
        "reasoning_handle",
        "provider_session_id",
        "cache_key",
        "system_prompt",
    ] {
        assert!(!serialized.contains(forbidden), "forbidden {forbidden}");
    }
    assert!(!serialized.contains(BENCHMARK_CANARY));
}

#[test]
fn five_configuration_benchmark_records_outcomes_honestly_and_refuses_token_only_claims() {
    let result = run_five_configuration_benchmark().expect("benchmark");
    let order: Vec<BenchmarkConfiguration> = result
        .configurations
        .iter()
        .map(|aggregate| aggregate.configuration)
        .collect();
    assert_eq!(order, BENCHMARK_CONFIGURATION_ORDER);
    for row in &result.rows {
        assert!(row.fixture_only);
        assert!(!row.production_savings_claim);
        assert_eq!(row.label, "fixture_estimate");
        assert_eq!(row.validated_completion, None);
        assert_eq!(row.validated_quality, None);
        assert_eq!(row.validated_completion_label, "not_measured");
        assert_eq!(row.validated_quality_label, "not_measured");
        assert_eq!(row.token_label, "estimated");
        assert_eq!(row.quality_label, "fixture_estimate");
        assert_eq!(row.resource_label, "fixture_estimate");
        assert_eq!(row.inference_cost_label, "fixture_estimate");
        assert_eq!(row.external_requests_issued, 0);
        validate_benchmark_resource_input(&row.resources).expect("resources");
        assert_eq!(
            row.total_tokens_estimated,
            row.output_tokens_estimated
                + row.failed_attempt_tokens_estimated
                + row.compression_tokens_estimated
        );
        assert_eq!(
            row.expected_evidence_preserved + row.lost_information_count,
            row.expected_evidence_total
        );
        assert_eq!(row.recovery_success, row.lost_information_count == 0);
        let decision = evaluate_savings_claim(&SavingsClaimInput {
            configuration: BenchmarkConfiguration::FullAdaptive,
            baseline_configuration: BenchmarkConfiguration::Unoptimized,
            token_reduction_percent: 50,
            validated_completion: row.validated_completion,
            validated_quality: row.validated_quality,
            baseline_validated_quality: None,
            tokens_per_validated_success: None,
            baseline_tokens_per_validated_success: None,
        })
        .expect("decision");
        assert!(!decision.allowed);
        assert_eq!(decision.label, "savings_claim_validated_completion_missing");
    }
    for aggregate in &result.configurations {
        assert!(aggregate.fixture_only);
        assert!(!aggregate.production_savings_claim);
        assert_eq!(aggregate.validated_completion, None);
        assert_eq!(aggregate.validated_quality, None);
        assert!(aggregate.tokens_per_validated_success.is_none());
        assert!(aggregate.resources_per_validated_success.is_none());
        assert!(!aggregate.savings_claim_allowed);
        assert_eq!(
            aggregate.savings_claim_label,
            "savings_claim_validated_completion_missing"
        );
        assert_eq!(aggregate.external_requests_issued, 0);
        assert_eq!(
            aggregate.cache_usage.label,
            synapbench_context::CacheMeasurementLabel::Estimated
        );
        assert!(aggregate.cache_usage.cache_read_tokens.is_none());
        assert!(aggregate.cache_usage.cache_write_tokens.is_none());
        assert!(aggregate.cache_usage.uncached_input_tokens.is_none());
        assert!(aggregate.cache_usage.cache_hit_rate_percent.is_none());
        assert_eq!(
            aggregate.cache_usage.estimated_input_tokens,
            Some(aggregate.total_output_tokens_estimated)
        );
    }
    let unoptimized = &result.configurations[0];
    let deterministic = &result.configurations[1];
    let retrieval = &result.configurations[2];
    let semantic = &result.configurations[3];
    let adaptive = &result.configurations[4];
    assert_eq!(unoptimized.recovery_success_count, BENCHMARK_FIXTURE_COUNT);
    assert_eq!(unoptimized.total_lost_information, 0);
    assert!(
        deterministic.total_output_tokens_estimated < unoptimized.total_output_tokens_estimated
    );
    assert!(retrieval.total_output_tokens_estimated < deterministic.total_output_tokens_estimated);
    assert!(semantic.total_compression_requests > 0 && semantic.total_compression_work > 0);
    assert!(semantic.total_rotation_count > 0);
    assert!(adaptive.total_output_tokens_estimated <= retrieval.total_output_tokens_estimated);
    assert!(adaptive.total_output_tokens_estimated <= semantic.total_output_tokens_estimated);
    assert!(semantic.total_tokens_estimated > deterministic.total_tokens_estimated);
    assert!(adaptive.total_tokens_estimated > retrieval.total_tokens_estimated);
    assert!(
        result
            .rows
            .iter()
            .filter(|row| row.configuration == BenchmarkConfiguration::FullAdaptive)
            .all(|row| row.profile_max_pressure_percent == Some(85))
    );
    let long_semantic = result
        .rows
        .iter()
        .find(|row| {
            row.configuration == BenchmarkConfiguration::FilteringPlusSemanticCompression
                && row.workload == BenchmarkWorkload::LongCodingSessions
        })
        .expect("long semantic row");
    assert_eq!(long_semantic.compression_requests, 4);
    assert_eq!(long_semantic.rotation_count, 1);
    assert_eq!(long_semantic.rotation_frequency_percent, 25);
    assert_eq!(long_semantic.compression_work_count, 3);

    let mut token_only = SavingsClaimInput {
        configuration: BenchmarkConfiguration::FullAdaptive,
        baseline_configuration: BenchmarkConfiguration::Unoptimized,
        token_reduction_percent: 55,
        validated_completion: Some(true),
        validated_quality: Some(100),
        baseline_validated_quality: Some(100),
        tokens_per_validated_success: None,
        baseline_tokens_per_validated_success: None,
    };
    assert_eq!(
        evaluate_savings_claim(&token_only).expect("claim").label,
        "savings_claim_resources_missing"
    );
    token_only.tokens_per_validated_success = Some(420);
    token_only.baseline_tokens_per_validated_success = Some(600);
    let allowed = evaluate_savings_claim(&token_only).expect("claim");
    assert!(allowed.allowed);
    assert_eq!(allowed.label, "savings_claim_supported");

    let invalid_resource = BenchmarkResourceInput {
        local_cpu_ms: 0,
        local_memory_bytes: 1,
        duration_ms: 1,
        inference_cost_micros: 0,
    };
    assert_eq!(
        validate_benchmark_resource_input(&invalid_resource)
            .expect_err("invalid resource")
            .label(),
        "context_benchmark_input"
    );
    let mut invalid_fixture = benchmark_fixture_suite().expect("suite").remove(0);
    invalid_fixture.retrieval_budget_bytes = 0;
    assert_eq!(
        validate_benchmark_fixture(&invalid_fixture)
            .expect_err("invalid fixture")
            .label(),
        "context_benchmark_input"
    );
    assert!(
        benchmark_fixture_suite()
            .expect("suite")
            .iter()
            .any(|fixture| fixture.input.contains(BENCHMARK_CANARY))
    );
}
