//! WP11 adaptive routing rule-baseline fixture (beta D9, adaptive routing
//! contract 1, ADR 0207). Deterministic rule ranking over the WP06
//! eligibility result with matched simple and complex workloads, exclusion
//! reasons, pin/consent/privacy/budget controls, no-candidate and cold-start
//! cases. Opens no database, constructs no provider client and makes no
//! network or provider request.

use std::error::Error;

use impkeeper_core::adaptive_routing::{
    ADAPTIVE_ROUTING_RECORD_LABEL, AdaptiveRouteRecommendation,
};
use impkeeper_core::quota::{ProjectPolicy, RouteMode};
use impkeeper_providers::adaptive_router::rank_routes;
use impkeeper_providers::contract::{Effort, ProviderKind, RouteClass};
use impkeeper_providers::quota_failover::{QuotaState, RouteCandidate, RouteRequirements};
use serde_json::{Value, json};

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

    let document = json!({
        "contract_version": impkeeper_core::ADAPTIVE_ROUTING_CONTRACT_VERSION,
        "rule_baseline_version": impkeeper_core::adaptive_routing::RULE_BASELINE_VERSION,
        "simple": record(&simple, &simple_requirements())?,
        "complex": record(&complex, &complex_requirements())?,
        "pinned": record(&complex, &pinned_requirements)?,
        "pinned_control": record(&complex, &complex_requirements())?,
        "local_only": record(&simple, &local_only_requirements)?,
        "local_only_control": record(&simple, &simple_requirements())?,
        "no_candidate": record(&refused, &simple_requirements())?,
        "no_candidate_control": record(&simple, &simple_requirements())?,
        "consent_refused": record(&[consent_refused], &RouteRequirements::default())?,
        "consent_allowed": record(&[consent_allowed], &RouteRequirements::default())?,
        "disclosure_refused": record(&[disclosure_refused], &RouteRequirements::default())?,
        "disclosure_allowed": record(&[disclosure_allowed], &RouteRequirements::default())?,
        "budget_refused": record(&[budget_refused], &budget_refused_requirements)?,
        "budget_allowed": record(&[budget_allowed], &budget_allowed_requirements)?,
        "quota_refused": record(&[quota_refused], &RouteRequirements::default())?,
        "quota_allowed": record(&[quota_allowed], &RouteRequirements::default())?,
        "cold_start": record(&cold_start, &RouteRequirements::default())?,
        "cold_start_reversed": record(&cold_start_reversed, &RouteRequirements::default())?,
    });
    Ok(serde_json::to_string(&document)?)
}
