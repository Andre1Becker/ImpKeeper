//! WP11 adaptive routing fixture (beta D9–D11, adaptive routing contract 3,
//! ADR 0208/0210/0211): deterministic rule ranking, empirical ranking over
//! synthetic WP10 Model Performance Registry history with evidence classes,
//! uncertainty and cold-start fallback, Q99 escalation and effort decisions,
//! the per-class matched strategy comparison and the per-task advisory
//! recommendation preview. Opens no database, constructs no provider client
//! and makes no network or provider request.

use std::error::Error;

use impkeeper_core::adaptive_routing::{
    ADAPTIVE_ROUTING_RECORD_LABEL, AdaptiveRouteRecommendation, EMPIRICAL_SCORING_VERSION,
    ESCALATION_POLICY_VERSION, EmpiricalRankingReport, EscalationEffortDecision, EscalationTrigger,
    MATCHED_COMPARISON_VERSION, MatchedComparison, MatchedObservation, PhaseClass,
    RECOMMENDATION_VERSION, RULE_BASELINE_VERSION, TaskAdvisoryRecommendation,
};
use impkeeper_core::performance_registry::{
    CalibrationStatus, EvidenceClass, MAX_PERFORMANCE_STALE_AGE_SECONDS, PerformanceCalibrationRow,
    PerformanceRecord, PerformanceRegistry, PerformanceUncertainty, wilson_interval_percent,
};
use impkeeper_core::quota::{ProjectPolicy, RouteMode};
use impkeeper_core::telemetry::{
    CostUsageReport, LabelRecordCount, LabelledCount, LabelledText, TELEMETRY_LABEL_ORDER,
};
use impkeeper_providers::adaptive_escalation::decide_escalation;
use impkeeper_providers::adaptive_recommendation::{
    ManualSelection, RecommendationRequest, TaskEstimate, preview_task_recommendation,
};
use impkeeper_providers::adaptive_router::{
    compare_matched_strategies, empirical_report, rank_routes, rank_routes_with_history,
};
use impkeeper_providers::contract::{Effort, ProviderKind, RouteClass};
use impkeeper_providers::quota_failover::{QuotaState, RouteCandidate, RouteRequirements};
use serde_json::{Value, json};

const CAPTURED_AT: i64 = 1_000_000;
const CODING_CLASS: &str = "workflow:coding";
const RESEARCH_CLASS: &str = "workflow:research";

fn candidate(provider: ProviderKind, model: &str) -> RouteCandidate {
    RouteCandidate {
        provider,
        account_id: "acct-a".into(),
        model: model.into(),
        model_version: "v1".into(),
        effort: Some(Effort::Medium),
        route_class: RouteClass::Official,
        experimental_opted_in: false,
        external: true,
        consented: true,
        manual_selected: false,
        supports_tools: true,
        supports_structured: true,
        context_tokens: 200_000,
        quality_tier: 3,
        subscription: false,
        available: true,
        breaker_open: false,
        persistent_fault: false,
        quota: QuotaState::reported(100, 0, None),
        cost_micros: 100,
        fallback_billed: false,
        disclosure_refused: false,
    }
}

fn simple_workload() -> Vec<RouteCandidate> {
    let mut quality = candidate(ProviderKind::OpenAi, "model-a");
    quality.quality_tier = 4;
    quality.cost_micros = 300;
    let mut best_quality = candidate(ProviderKind::Anthropic, "model-b");
    best_quality.quality_tier = 5;
    best_quality.cost_micros = 500;
    let mut cheaper = candidate(ProviderKind::Mistral, "model-c");
    cheaper.quality_tier = 4;
    cheaper.cost_micros = 200;
    let mut unconsented = candidate(ProviderKind::DeepSeek, "model-d");
    unconsented.consented = false;
    let mut expensive = candidate(ProviderKind::Kimi, "model-e");
    expensive.cost_micros = 900;
    vec![quality, best_quality, cheaper, unconsented, expensive]
}

fn simple_requirements() -> RouteRequirements {
    RouteRequirements {
        budget_remaining_micros: 600,
        ..RouteRequirements::default()
    }
}

fn complex_workload() -> Vec<RouteCandidate> {
    let mut big = candidate(ProviderKind::Anthropic, "model-big");
    big.quality_tier = 5;
    big.cost_micros = 700;
    let mut subscribed = candidate(ProviderKind::OpenAi, "model-mid");
    subscribed.quality_tier = 4;
    subscribed.cost_micros = 400;
    subscribed.subscription = true;
    let mut small_context = candidate(ProviderKind::Mistral, "model-small");
    small_context.context_tokens = 32_000;
    let mut no_tools = candidate(ProviderKind::Gemini, "model-notools");
    no_tools.supports_tools = false;
    let mut no_structured = candidate(ProviderKind::DeepSeek, "model-nostruct");
    no_structured.supports_structured = false;
    let mut refused = candidate(ProviderKind::Kimi, "model-privacy");
    refused.disclosure_refused = true;
    let mut exhausted = candidate(ProviderKind::OpenAi, "model-quota");
    exhausted.quota = QuotaState::reported(100, 100, None);
    vec![
        big,
        subscribed,
        small_context,
        no_tools,
        no_structured,
        refused,
        exhausted,
    ]
}

fn complex_requirements() -> RouteRequirements {
    RouteRequirements {
        requires_tools: true,
        requires_structured: true,
        min_context_tokens: 100_000,
        budget_remaining_micros: 800,
        ..RouteRequirements::default()
    }
}

fn ordered_candidate(
    provider: ProviderKind,
    model: &str,
    subscription: bool,
    external: bool,
) -> RouteCandidate {
    let mut route = candidate(provider, model);
    route.subscription = subscription;
    route.external = external;
    route
}

fn cost_empty() -> CostUsageReport {
    CostUsageReport {
        buckets: Vec::new(),
        records_by_label: TELEMETRY_LABEL_ORDER
            .iter()
            .map(|label| LabelRecordCount {
                label: *label,
                records: 0,
            })
            .collect(),
    }
}

fn counted(value: Option<u64>) -> LabelledCount {
    match value {
        Some(value) => LabelledCount::calculated(value),
        None => LabelledCount::unknown(),
    }
}

fn perf_record(
    class: &str,
    provider: &str,
    model: &str,
    samples: u64,
    successes: u64,
    evidence_class: EvidenceClass,
) -> PerformanceRecord {
    let (rate, lower, upper) = match (successes * 100).checked_div(samples) {
        None => (None, None, None),
        Some(rate) => {
            let (lower, upper) = wilson_interval_percent(successes, samples).expect("bounds");
            (Some(rate), Some(lower), Some(upper))
        }
    };
    PerformanceRecord {
        workload_class: class.into(),
        template_version: LabelledText::measured("v1"),
        provider: LabelledText::measured(provider),
        model: LabelledText::measured(model),
        effort: LabelledText::measured("medium"),
        route_mode: LabelledText::measured("automatic"),
        samples: LabelledCount::calculated(samples),
        successes: LabelledCount::calculated(successes),
        partial_results: LabelledCount::calculated(0),
        failures: LabelledCount::calculated(samples - successes),
        cancelled: LabelledCount::calculated(0),
        in_progress: LabelledCount::calculated(0),
        attempts: LabelledCount::calculated(samples),
        retries: LabelledCount::calculated(0),
        elapsed_seconds: LabelledCount::unknown(),
        success_rate_percent: counted(rate),
        uncertainty: PerformanceUncertainty {
            success_rate_lower_percent: counted(lower),
            success_rate_upper_percent: counted(upper),
        },
        evidence_class,
        cost: cost_empty(),
    }
}

fn calibration_row(class: &str, calibrated: Option<bool>) -> PerformanceCalibrationRow {
    match calibrated {
        None => PerformanceCalibrationRow {
            workload_class: class.into(),
            estimated_success_percent: LabelledCount::unknown(),
            observed_success_percent: LabelledCount::unknown(),
            error_percent_points: LabelledCount::unknown(),
            status: CalibrationStatus::Unknown,
            estimation_samples: LabelledCount::calculated(0),
            held_out_samples: LabelledCount::calculated(0),
        },
        Some(calibrated) => {
            let (estimated, observed): (u64, u64) = if calibrated { (80, 80) } else { (90, 50) };
            let error = estimated.abs_diff(observed);
            PerformanceCalibrationRow {
                workload_class: class.into(),
                estimated_success_percent: LabelledCount::calculated(estimated),
                observed_success_percent: LabelledCount::calculated(observed),
                error_percent_points: LabelledCount::calculated(error),
                status: if calibrated {
                    CalibrationStatus::Calibrated
                } else {
                    CalibrationStatus::Miscalibrated
                },
                estimation_samples: LabelledCount::calculated(10),
                held_out_samples: LabelledCount::calculated(10),
            }
        }
    }
}

/// One-registry-record fixture: training model-c (`mistral`, medium effort,
/// automatic mode) of one workload class with the given samples and class.
fn class_registry(
    class: &str,
    samples: u64,
    successes: u64,
    evidence_class: EvidenceClass,
    calibrated: Option<bool>,
) -> Result<PerformanceRegistry, Box<dyn Error>> {
    let registry = PerformanceRegistry {
        contract_version: impkeeper_core::TELEMETRY_CONTRACT_VERSION,
        project_id: "project-a".into(),
        captured_at: CAPTURED_AT,
        held_out_start: 10,
        records: vec![perf_record(
            class,
            "mistral",
            "model-c",
            samples,
            successes,
            evidence_class,
        )],
        calibration: vec![calibration_row(class, calibrated)],
        truncated: false,
    };
    registry.validate().map_err(|label| label.to_string())?;
    Ok(registry)
}

fn empty_registry() -> Result<PerformanceRegistry, Box<dyn Error>> {
    let registry = PerformanceRegistry {
        contract_version: impkeeper_core::TELEMETRY_CONTRACT_VERSION,
        project_id: "project-a".into(),
        captured_at: CAPTURED_AT,
        held_out_start: 10,
        records: Vec::new(),
        calibration: Vec::new(),
        truncated: false,
    };
    registry.validate().map_err(|label| label.to_string())?;
    Ok(registry)
}

fn record(
    candidates: &[RouteCandidate],
    requirements: &RouteRequirements,
) -> Result<Value, Box<dyn Error>> {
    let record = rank_routes(candidates, requirements, None)
        .map_err(|label| format!("{ADAPTIVE_ROUTING_RECORD_LABEL}: {label}"))?;
    // Fail-closed round trip: the printed record must parse and validate.
    let line = record.to_json_line().map_err(|label| label.to_string())?;
    AdaptiveRouteRecommendation::parse_json(&line).map_err(|label| label.to_string())?;
    Ok(serde_json::to_value(&record)?)
}

fn empirical_record(
    candidates: &[RouteCandidate],
    requirements: &RouteRequirements,
    workload_class: &str,
    history: &PerformanceRegistry,
    captured_at: i64,
    strategy_enabled: bool,
) -> Result<Value, Box<dyn Error>> {
    let record = rank_routes_with_history(
        candidates,
        requirements,
        Some(workload_class),
        history,
        captured_at,
        strategy_enabled,
    )
    .map_err(|label| label.to_string())?;
    let line = record.to_json_line().map_err(|label| label.to_string())?;
    AdaptiveRouteRecommendation::parse_json(&line).map_err(|label| label.to_string())?;
    Ok(serde_json::to_value(&record)?)
}

fn empirical_report_value(
    candidates: &[RouteCandidate],
    requirements: &RouteRequirements,
    workload_class: &str,
    history: &PerformanceRegistry,
    captured_at: i64,
    strategy_enabled: bool,
) -> Result<Value, Box<dyn Error>> {
    let report = empirical_report(
        candidates,
        requirements,
        Some(workload_class),
        history,
        captured_at,
        strategy_enabled,
    )
    .map_err(|label| label.to_string())?;
    let line = report.to_json_line().map_err(|label| label.to_string())?;
    EmpiricalRankingReport::parse_json(&line).map_err(|label| label.to_string())?;
    Ok(serde_json::to_value(&report)?)
}

fn comparison_value(
    workload_class: &str,
    observations: &[MatchedObservation],
    evidence_class: EvidenceClass,
) -> Result<Value, Box<dyn Error>> {
    let comparison = compare_matched_strategies(workload_class, observations, evidence_class)
        .map_err(|label| label.to_string())?;
    let line = comparison
        .to_json_line()
        .map_err(|label| label.to_string())?;
    MatchedComparison::parse_json(&line).map_err(|label| label.to_string())?;
    Ok(serde_json::to_value(&comparison)?)
}

fn escalation_value(
    phase_class: PhaseClass,
    triggers: &[EscalationTrigger],
    effort: Option<Effort>,
    pinned: bool,
    handover_required: bool,
) -> Result<Value, Box<dyn Error>> {
    let decision = decide_escalation(phase_class, triggers, effort, pinned, handover_required)
        .map_err(|label| label.to_string())?;
    let line = decision.to_json_line().map_err(|label| label.to_string())?;
    EscalationEffortDecision::parse_json(&line).map_err(|label| label.to_string())?;
    Ok(serde_json::to_value(&decision)?)
}

#[allow(clippy::too_many_arguments)]
fn recommendation_value(
    task_id: &str,
    candidates: &[RouteCandidate],
    requirements: &RouteRequirements,
    workload_class: Option<&str>,
    history: Option<&PerformanceRegistry>,
    captured_at: i64,
    strategy_enabled: bool,
    estimate: Option<&TaskEstimate>,
    manual_selection: Option<&ManualSelection>,
) -> Result<Value, Box<dyn Error>> {
    let record = preview_task_recommendation(RecommendationRequest {
        task_id,
        candidates,
        requirements,
        workload_class,
        history,
        captured_at,
        strategy_enabled,
        estimate,
        manual_selection,
    })
    .map_err(|label| label.to_string())?;
    let line = record.to_json_line().map_err(|label| label.to_string())?;
    TaskAdvisoryRecommendation::parse_json(&line).map_err(|label| label.to_string())?;
    Ok(serde_json::to_value(&record)?)
}

fn matched_observation(
    task_id: &str,
    class: &str,
    cold_start: bool,
    rules_succeeded: bool,
    empirical_succeeded: bool,
) -> MatchedObservation {
    MatchedObservation {
        task_id: task_id.into(),
        workload_class: class.into(),
        cold_start,
        rules_succeeded,
        empirical_succeeded,
    }
}

fn insert(
    document: &mut serde_json::Map<String, Value>,
    key: &str,
    value: Result<Value, Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    document.insert(key.to_string(), value?);
    Ok(())
}

pub fn run() -> Result<String, Box<dyn Error>> {
    let simple = simple_workload();
    let complex = complex_workload();

    let mut pinned_requirements = complex_requirements();
    pinned_requirements.route_mode = RouteMode::Pinned;
    pinned_requirements.pinned_provider = Some(ProviderKind::OpenAi);
    pinned_requirements.pinned_model = Some("model-mid".into());

    let mut local_only_requirements = simple_requirements();
    local_only_requirements.policy = ProjectPolicy::LocalOnly;

    let mut refused = simple_workload();
    for route in &mut refused {
        route.consented = false;
    }
    refused[0].disclosure_refused = true;
    refused[0].quota = QuotaState::reported(100, 100, None);

    let mut consent_refused = candidate(ProviderKind::OpenAi, "guard-consent");
    consent_refused.consented = false;
    let consent_allowed = candidate(ProviderKind::OpenAi, "guard-consent");

    let mut disclosure_refused = candidate(ProviderKind::Anthropic, "guard-disclosure");
    disclosure_refused.disclosure_refused = true;
    let disclosure_allowed = candidate(ProviderKind::Anthropic, "guard-disclosure");

    let mut budget_refused = candidate(ProviderKind::Mistral, "guard-budget");
    budget_refused.cost_micros = 130;
    let budget_allowed = budget_refused.clone();
    let budget_refused_requirements = RouteRequirements {
        budget_remaining_micros: 120,
        ..RouteRequirements::default()
    };
    let budget_allowed_requirements = RouteRequirements {
        budget_remaining_micros: 200,
        ..RouteRequirements::default()
    };

    let mut quota_refused = candidate(ProviderKind::Kimi, "guard-quota");
    quota_refused.quota = QuotaState::reported(100, 100, None);
    let quota_allowed = candidate(ProviderKind::Kimi, "guard-quota");

    let mut empirical_refused = candidate(ProviderKind::Mistral, "model-c");
    empirical_refused.consented = false;
    let empirical_allowed = candidate(ProviderKind::Mistral, "model-c");

    // The capacity order conflicts with provider-identity order
    // (anthropic < ollama_local < openai), so deleting the capacity tier from
    // the rule key would reverse the expected cold-start ranking.
    let cold_start = vec![
        ordered_candidate(ProviderKind::Anthropic, "paid-api", false, true),
        ordered_candidate(ProviderKind::OllamaLocal, "local-capacity", false, false),
        ordered_candidate(ProviderKind::OpenAi, "subscription", true, true),
    ];
    let mut cold_start_reversed = cold_start.clone();
    cold_start_reversed.reverse();

    // Empirical fixtures: model-c (`mistral`) has history records; the rule
    // baseline otherwise ranks model-b (quality 5), model-c, model-a.
    let established = class_registry(CODING_CLASS, 30, 30, EvidenceClass::Established, Some(true))?;
    let developing = class_registry(CODING_CLASS, 10, 9, EvidenceClass::Developing, Some(true))?;
    let sparse = class_registry(CODING_CLASS, 3, 3, EvidenceClass::Preliminary, None)?;
    let stale = class_registry(CODING_CLASS, 30, 30, EvidenceClass::Stale, None)?;
    let empty = empty_registry()?;
    let research_established = class_registry(
        RESEARCH_CLASS,
        30,
        30,
        EvidenceClass::Established,
        Some(false),
    )?;

    let winning_observations = vec![
        matched_observation("t1", CODING_CLASS, false, true, true),
        matched_observation("t2", CODING_CLASS, false, true, true),
        matched_observation("t3", CODING_CLASS, false, true, true),
        matched_observation("t4", CODING_CLASS, false, false, false),
        matched_observation("t5", CODING_CLASS, false, false, true),
        matched_observation("t6", CODING_CLASS, true, true, true),
    ];
    let losing_observations = vec![
        matched_observation("r1", RESEARCH_CLASS, false, true, true),
        matched_observation("r2", RESEARCH_CLASS, false, true, true),
        matched_observation("r3", RESEARCH_CLASS, false, true, true),
        matched_observation("r4", RESEARCH_CLASS, false, false, false),
        matched_observation("r5", RESEARCH_CLASS, false, true, false),
        matched_observation("r6", RESEARCH_CLASS, true, false, false),
    ];
    let short_observations = vec![
        matched_observation("s1", "workflow:short", false, true, true),
        matched_observation("s2", "workflow:short", false, true, false),
    ];

    let mut document = serde_json::Map::new();
    document.insert(
        "contract_version".into(),
        json!(impkeeper_core::ADAPTIVE_ROUTING_CONTRACT_VERSION),
    );
    document.insert("rule_baseline_version".into(), json!(RULE_BASELINE_VERSION));
    document.insert("empirical_version".into(), json!(EMPIRICAL_SCORING_VERSION));
    document.insert(
        "escalation_policy_version".into(),
        json!(ESCALATION_POLICY_VERSION),
    );
    document.insert(
        "comparison_version".into(),
        json!(MATCHED_COMPARISON_VERSION),
    );
    document.insert(
        "recommendation_version".into(),
        json!(RECOMMENDATION_VERSION),
    );
    insert(
        &mut document,
        "simple",
        record(&simple, &simple_requirements()),
    )?;
    insert(
        &mut document,
        "complex",
        record(&complex, &complex_requirements()),
    )?;
    insert(
        &mut document,
        "pinned",
        record(&complex, &pinned_requirements),
    )?;
    insert(
        &mut document,
        "pinned_control",
        record(&complex, &complex_requirements()),
    )?;
    insert(
        &mut document,
        "local_only",
        record(&simple, &local_only_requirements),
    )?;
    insert(
        &mut document,
        "local_only_control",
        record(&simple, &simple_requirements()),
    )?;
    insert(
        &mut document,
        "no_candidate",
        record(&refused, &simple_requirements()),
    )?;
    insert(
        &mut document,
        "no_candidate_control",
        record(&simple, &simple_requirements()),
    )?;
    insert(
        &mut document,
        "consent_refused",
        record(&[consent_refused], &RouteRequirements::default()),
    )?;
    insert(
        &mut document,
        "consent_allowed",
        record(&[consent_allowed], &RouteRequirements::default()),
    )?;
    insert(
        &mut document,
        "disclosure_refused",
        record(&[disclosure_refused], &RouteRequirements::default()),
    )?;
    insert(
        &mut document,
        "disclosure_allowed",
        record(&[disclosure_allowed], &RouteRequirements::default()),
    )?;
    insert(
        &mut document,
        "budget_refused",
        record(&[budget_refused], &budget_refused_requirements),
    )?;
    insert(
        &mut document,
        "budget_allowed",
        record(&[budget_allowed], &budget_allowed_requirements),
    )?;
    insert(
        &mut document,
        "quota_refused",
        record(&[quota_refused], &RouteRequirements::default()),
    )?;
    insert(
        &mut document,
        "quota_allowed",
        record(&[quota_allowed], &RouteRequirements::default()),
    )?;
    insert(
        &mut document,
        "cold_start",
        record(&cold_start, &RouteRequirements::default()),
    )?;
    insert(
        &mut document,
        "cold_start_reversed",
        record(&cold_start_reversed, &RouteRequirements::default()),
    )?;
    insert(
        &mut document,
        "empirical_history_established",
        empirical_record(
            &simple,
            &simple_requirements(),
            CODING_CLASS,
            &established,
            CAPTURED_AT,
            true,
        ),
    )?;
    insert(
        &mut document,
        "empirical_history_established_report",
        empirical_report_value(
            &simple,
            &simple_requirements(),
            CODING_CLASS,
            &established,
            CAPTURED_AT,
            true,
        ),
    )?;
    insert(
        &mut document,
        "empirical_sparse",
        empirical_record(
            &simple,
            &simple_requirements(),
            CODING_CLASS,
            &sparse,
            CAPTURED_AT,
            true,
        ),
    )?;
    insert(
        &mut document,
        "empirical_sparse_report",
        empirical_report_value(
            &simple,
            &simple_requirements(),
            CODING_CLASS,
            &sparse,
            CAPTURED_AT,
            true,
        ),
    )?;
    insert(
        &mut document,
        "empirical_developing",
        empirical_record(
            &simple,
            &simple_requirements(),
            CODING_CLASS,
            &developing,
            CAPTURED_AT,
            true,
        ),
    )?;
    insert(
        &mut document,
        "empirical_developing_report",
        empirical_report_value(
            &simple,
            &simple_requirements(),
            CODING_CLASS,
            &developing,
            CAPTURED_AT,
            true,
        ),
    )?;
    insert(
        &mut document,
        "empirical_stale",
        empirical_record(
            &simple,
            &simple_requirements(),
            CODING_CLASS,
            &established,
            CAPTURED_AT + MAX_PERFORMANCE_STALE_AGE_SECONDS + 1,
            true,
        ),
    )?;
    insert(
        &mut document,
        "empirical_stale_control",
        empirical_record(
            &simple,
            &simple_requirements(),
            CODING_CLASS,
            &established,
            CAPTURED_AT,
            true,
        ),
    )?;
    insert(
        &mut document,
        "empirical_stored_stale",
        empirical_record(
            &simple,
            &simple_requirements(),
            CODING_CLASS,
            &stale,
            CAPTURED_AT,
            true,
        ),
    )?;
    insert(
        &mut document,
        "empirical_stale_report",
        empirical_report_value(
            &simple,
            &simple_requirements(),
            CODING_CLASS,
            &established,
            CAPTURED_AT + MAX_PERFORMANCE_STALE_AGE_SECONDS + 1,
            true,
        ),
    )?;
    insert(
        &mut document,
        "empirical_cold_start",
        empirical_record(
            &simple,
            &simple_requirements(),
            CODING_CLASS,
            &empty,
            CAPTURED_AT,
            true,
        ),
    )?;
    insert(
        &mut document,
        "empirical_cold_start_report",
        empirical_report_value(
            &simple,
            &simple_requirements(),
            CODING_CLASS,
            &empty,
            CAPTURED_AT,
            true,
        ),
    )?;
    insert(
        &mut document,
        "empirical_disabled",
        empirical_record(
            &simple,
            &simple_requirements(),
            RESEARCH_CLASS,
            &research_established,
            CAPTURED_AT,
            false,
        ),
    )?;
    insert(
        &mut document,
        "empirical_disabled_control",
        empirical_record(
            &simple,
            &simple_requirements(),
            RESEARCH_CLASS,
            &research_established,
            CAPTURED_AT,
            true,
        ),
    )?;
    insert(
        &mut document,
        "empirical_consent_refused",
        empirical_record(
            &[empirical_refused],
            &RouteRequirements::default(),
            CODING_CLASS,
            &established,
            CAPTURED_AT,
            true,
        ),
    )?;
    insert(
        &mut document,
        "empirical_consent_allowed",
        empirical_record(
            &[empirical_allowed],
            &RouteRequirements::default(),
            CODING_CLASS,
            &established,
            CAPTURED_AT,
            true,
        ),
    )?;
    insert(
        &mut document,
        "matched_win",
        comparison_value(
            CODING_CLASS,
            &winning_observations,
            EvidenceClass::Established,
        ),
    )?;
    insert(
        &mut document,
        "matched_lose",
        comparison_value(
            RESEARCH_CLASS,
            &losing_observations,
            EvidenceClass::Established,
        ),
    )?;
    insert(
        &mut document,
        "matched_insufficient",
        comparison_value(
            "workflow:short",
            &short_observations,
            EvidenceClass::Developing,
        ),
    )?;
    insert(
        &mut document,
        "escalation_failed_check",
        escalation_value(
            PhaseClass::Standard,
            &[EscalationTrigger::FailedCheck],
            Some(Effort::Medium),
            true,
            true,
        ),
    )?;
    insert(
        &mut document,
        "escalation_routine",
        escalation_value(PhaseClass::Routine, &[], Some(Effort::High), false, false),
    )?;
    insert(
        &mut document,
        "escalation_missing_capability",
        escalation_value(
            PhaseClass::Complex,
            &[EscalationTrigger::MissingCapability],
            Some(Effort::Low),
            false,
            true,
        ),
    )?;
    insert(
        &mut document,
        "escalation_keep",
        escalation_value(PhaseClass::Standard, &[], Some(Effort::Low), false, false),
    )?;
    let estimate = TaskEstimate {
        estimated_cost_micros: Some(450),
        estimated_tokens: Some(12_000),
        evidence_class: EvidenceClass::Preliminary,
    };
    let manual_selection = ManualSelection {
        provider: ProviderKind::Anthropic,
        model: "model-b".into(),
        effort: Some(Effort::High),
    };
    insert(
        &mut document,
        "recommendation_preview_history",
        recommendation_value(
            "task-preview-1",
            &simple,
            &simple_requirements(),
            Some(CODING_CLASS),
            Some(&established),
            CAPTURED_AT,
            true,
            Some(&estimate),
            None,
        ),
    )?;
    insert(
        &mut document,
        "recommendation_manual_wins",
        recommendation_value(
            "task-preview-1",
            &simple,
            &simple_requirements(),
            Some(CODING_CLASS),
            Some(&established),
            CAPTURED_AT,
            true,
            Some(&estimate),
            Some(&manual_selection),
        ),
    )?;
    insert(
        &mut document,
        "recommendation_pinned",
        recommendation_value(
            "task-preview-2",
            &complex,
            &pinned_requirements,
            None,
            None,
            CAPTURED_AT,
            true,
            None,
            None,
        ),
    )?;
    insert(
        &mut document,
        "recommendation_rule_baseline_unknown_estimate",
        recommendation_value(
            "task-preview-3",
            &simple,
            &simple_requirements(),
            None,
            None,
            CAPTURED_AT,
            true,
            None,
            None,
        ),
    )?;
    insert(
        &mut document,
        "recommendation_no_candidate",
        recommendation_value(
            "task-preview-4",
            &refused,
            &simple_requirements(),
            None,
            None,
            CAPTURED_AT,
            true,
            None,
            None,
        ),
    )?;
    Ok(serde_json::to_string(&Value::Object(document))?)
}
