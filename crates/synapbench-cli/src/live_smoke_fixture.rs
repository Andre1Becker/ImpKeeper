use std::path::Path;

use serde_json::{Value, json};

use synapbench_core::clock::FixedClock;
use synapbench_core::live::{
    LiveCallDenied, LiveCallPolicy, LiveRouteKey, RouteBillingMode, parse_live_routes,
};
use synapbench_providers::adapters::{ProviderAdapter, fixture_model_id, sample_request};
use synapbench_providers::capability::{
    ModelCapabilities, ProjectConstraints, ProviderRuntimeGate,
};
use synapbench_providers::client::{CallContext, ProviderClient, StaticCredentialSource};
use synapbench_providers::contract::{ProviderKind, ProviderRequest};
use synapbench_providers::fixture_server::{
    FixtureResponse, FixtureServer, sse_data_body, sse_named_body,
};
use synapbench_providers::live_smoke::{
    LiveSmokeError, LiveSmokeLedger, plan_live_smoke_run, run_live_smoke,
};
use synapbench_providers::transport::FixtureHttpTransport;

const CANARY: &str = "CANARY_LIVE_SMOKE_KEY_WP03_9C4F";
const NOW: i64 = 1_767_225_600;
const DAY: i64 = 86_400;

struct AllowFixtureGate;

impl ProviderRuntimeGate for AllowFixtureGate {
    fn is_model_enabled(
        &self,
        _provider: ProviderKind,
        _account_id: &str,
        _model_id: &str,
        _model_version: &str,
    ) -> bool {
        true
    }

    fn experimental_opt_in(&self, _provider: ProviderKind, _account_id: &str) -> bool {
        false
    }

    fn project_constraints(&self, _project_id: &str) -> Option<ProjectConstraints> {
        None
    }
}

static CHECK_COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn check(condition: bool, name: &str) -> Result<(), Box<dyn std::error::Error>> {
    CHECK_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if condition {
        Ok(())
    } else {
        Err(format!("live-smoke fixture check failed: {name}").into())
    }
}

fn chat_usage_body() -> Vec<u8> {
    sse_data_body(&[
        r#"{"id":"chatcmpl_fixture","choices":[{"delta":{"content":"Smoke"},"finish_reason":null}]}"#,
        r#"{"id":"chatcmpl_fixture","choices":[{"delta":{},"finish_reason":"stop"}]}"#,
        r#"{"id":"chatcmpl_fixture","choices":[],"usage":{"prompt_tokens":200000,"completion_tokens":40000,"total_tokens":240000}}"#,
        "[DONE]",
    ])
}

fn chat_no_usage_body() -> Vec<u8> {
    sse_data_body(&[
        r#"{"id":"chatcmpl_fixture","choices":[{"delta":{"content":"Smoke"},"finish_reason":null}]}"#,
        r#"{"id":"chatcmpl_fixture","choices":[{"delta":{},"finish_reason":"stop"}]}"#,
        "[DONE]",
    ])
}

fn anthropic_usage_body() -> Vec<u8> {
    sse_named_body(&[
        (
            "message_start",
            r#"{"type":"message_start","message":{"id":"msg_fixture","usage":{"input_tokens":12}}}"#,
        ),
        (
            "content_block_delta",
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Smoke"}}"#,
        ),
        (
            "message_delta",
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":3}}"#,
        ),
        ("message_stop", r#"{"type":"message_stop"}"#),
    ])
}

fn api_key_policy_json() -> &'static str {
    r#"[
        {"provider":"deepseek","account_id":"deepseek-api","mode":"api_key",
         "total":{"amount":10,"currency":"USD"},"per_run":{"amount":2,"currency":"USD"}},
        {"provider":"deepseek","account_id":"deepseek-tiny","mode":"api_key",
         "total":{"amount":1,"currency":"USD"},"per_run":{"amount":0.5,"currency":"USD"}},
        {"provider":"openai","account_id":"openai-sub","mode":"subscription"},
        {"provider":"anthropic","account_id":"anthropic-sub","mode":"subscription"}
    ]"#
}

fn deepseek_request() -> ProviderRequest {
    let (model_id, model_version) = fixture_model_id(ProviderKind::DeepSeek);
    sample_request(model_id, model_version)
}

fn anthropic_request() -> ProviderRequest {
    let (model_id, model_version) = fixture_model_id(ProviderKind::Anthropic);
    sample_request(model_id, model_version)
}

fn openai_request() -> ProviderRequest {
    let (model_id, model_version) = fixture_model_id(ProviderKind::OpenAi);
    sample_request(model_id, model_version)
}

fn priced_capabilities(kind: ProviderKind) -> ModelCapabilities {
    let mut capabilities = ModelCapabilities::fixture_for(kind);
    capabilities.input_price_per_million = Some(5.0);
    capabilities.output_price_per_million = Some(15.0);
    capabilities.price_currency = Some("USD".into());
    capabilities
}

/// Reproducible WP03 live-smoke policy/harness fixture. Loopback fixtures and
/// a synthetic canary credential only; no live provider, network or spend.
pub fn run_live_smoke_fixture(
    dir: &Path,
    reset: bool,
) -> Result<Value, Box<dyn std::error::Error>> {
    std::fs::create_dir_all(dir)?;
    let ledger_path = dir.join("live-smoke-ledger.json");
    if ledger_path.exists() {
        if !reset {
            return Err(format!(
                "live-smoke ledger already exists at {}; pass --reset to overwrite it",
                ledger_path.display()
            )
            .into());
        }
        std::fs::remove_file(&ledger_path)?;
    }
    CHECK_COUNT.store(0, std::sync::atomic::Ordering::Relaxed);

    // Policy configuration and fail-closed defaults.
    let rules = parse_live_routes(api_key_policy_json())?;
    let policy = LiveCallPolicy::from_values(true, rules);
    check(policy.is_any_authorized(), "valid_policy_authorizes")?;
    check(policy.route_count() == 4, "route_count")?;
    let denied_default = LiveCallPolicy::deny_all();
    check(!denied_default.is_any_authorized(), "default_denies")?;
    let deepseek_route = LiveRouteKey::new("deepseek", "deepseek-api");
    check(
        denied_default.authorize(&deepseek_route) == Err(LiveCallDenied::NotAllowed),
        "default_denial_label",
    )?;
    check(
        policy.authorize(&LiveRouteKey::new("openai", "unknown-account"))
            == Err(LiveCallDenied::MissingRoutePolicy),
        "unknown_route_denied",
    )?;
    let authorized = policy.authorize(&deepseek_route)?;
    let thresholds = authorized.abort_thresholds().expect("thresholds");
    check(
        thresholds.total.currency == "USD"
            && thresholds.total.amount == 8.0
            && thresholds.per_run.amount == 1.6,
        "api_key_abort_thresholds_at_80_percent",
    )?;
    let subscription = policy.authorize(&LiveRouteKey::new("anthropic", "anthropic-sub"))?;
    check(
        matches!(subscription.mode, RouteBillingMode::Subscription)
            && subscription.abort_thresholds().is_none()
            && !subscription.paid_fallback_authorized(),
        "subscription_plan_quota_only",
    )?;
    check(
        parse_live_routes(
            r#"[{"provider":"deepseek","account_id":"deepseek-api","mode":"api_key","total":{"amount":10,"currency":"EUR"},"per_run":{"amount":2,"currency":"usd"}}]"#,
        ) == Err(LiveCallDenied::InvalidCurrency),
        "lowercase_currency_refused",
    )?;

    let server = FixtureServer::start(vec![
        FixtureResponse::sse(chat_usage_body()),
        FixtureResponse::sse(chat_usage_body()),
        FixtureResponse::sse(chat_usage_body()),
        FixtureResponse::sse(chat_usage_body()),
        FixtureResponse::sse(chat_usage_body()),
        FixtureResponse::sse(anthropic_usage_body()),
        FixtureResponse::sse(anthropic_usage_body()),
        FixtureResponse::json(500, &json!({"error": {"message": "fixture failure"}})),
        FixtureResponse::sse(chat_no_usage_body()),
        FixtureResponse::json(500, &json!({"error": {"message": "fixture failure"}})),
        FixtureResponse::sse(chat_usage_body()),
    ]);
    let base_url = server.base_url();

    let deepseek_caps = priced_capabilities(ProviderKind::DeepSeek);
    let deepseek_client = ProviderClient::new(
        ProviderAdapter::deepseek().with_base_url(base_url.clone()),
        std::sync::Arc::new(FixtureHttpTransport::default()),
        std::sync::Arc::new(StaticCredentialSource::new(CANARY)),
        std::sync::Arc::new(AllowFixtureGate),
        deepseek_caps.clone(),
    );
    let anthropic_client = ProviderClient::new(
        ProviderAdapter::anthropic().with_base_url(base_url.clone()),
        std::sync::Arc::new(FixtureHttpTransport::default()),
        std::sync::Arc::new(StaticCredentialSource::new(CANARY)),
        std::sync::Arc::new(AllowFixtureGate),
        ModelCapabilities::fixture_for(ProviderKind::Anthropic),
    );
    let openai_client = ProviderClient::new(
        ProviderAdapter::openai().with_base_url(base_url.clone()),
        std::sync::Arc::new(FixtureHttpTransport::default()),
        std::sync::Arc::new(StaticCredentialSource::new(CANARY)),
        std::sync::Arc::new(AllowFixtureGate),
        ModelCapabilities::fixture_for(ProviderKind::OpenAi),
    );
    let unpriced_client = ProviderClient::new(
        ProviderAdapter::deepseek().with_base_url(base_url.clone()),
        std::sync::Arc::new(FixtureHttpTransport::default()),
        std::sync::Arc::new(StaticCredentialSource::new(CANARY)),
        std::sync::Arc::new(AllowFixtureGate),
        ModelCapabilities::fixture_for(ProviderKind::DeepSeek),
    );

    let day_one = FixedClock::new(NOW);
    let day_two = FixedClock::new(NOW + DAY);
    let request = deepseek_request();
    let mut ledger = LiveSmokeLedger::default();
    let context = CallContext::fixture("project-a", "deepseek-api");

    // Preflight without a provider call.
    let plan = plan_live_smoke_run(
        &policy,
        &ledger,
        &deepseek_route,
        &request.model_id,
        &day_one,
    )?;
    check(
        plan.run_date == "2026-01-01" && server.request_count() == 0,
        "preflight_performs_no_call",
    )?;
    check(
        plan_live_smoke_run(&policy, &ledger, &deepseek_route, "bad model", &day_one).err()
            == Some(LiveSmokeError::Denied(LiveCallDenied::InvalidModel)),
        "invalid_model_denied",
    )?;
    check(
        run_live_smoke(
            &unpriced_client,
            &context,
            &request,
            &policy,
            &mut ledger,
            &day_one,
        )
        .err()
            == Some(LiveSmokeError::Denied(LiveCallDenied::MissingPricing)),
        "missing_pricing_denied",
    )?;
    check(
        server.request_count() == 0 && ledger.records.is_empty(),
        "denials_write_nothing",
    )?;

    // API-key ceiling runs: 1.6 USD each, abort flag at the per-run 80 % mark.
    let mut api_key_runs = 0u32;
    let mut last_outcome = None;
    for _ in 0..5 {
        let outcome = run_live_smoke(
            &deepseek_client,
            &context,
            &request,
            &policy,
            &mut ledger,
            &day_one,
        )?;
        check(
            outcome.record.outcome == "completed"
                && outcome
                    .record
                    .cost
                    .as_ref()
                    .is_some_and(|cost| cost.currency == "USD" && cost.amount == 1.6)
                && outcome.record.aborted_at_threshold
                && !outcome.paid_fallback_authorized,
            "api_key_run_cost_and_abort_flag",
        )?;
        api_key_runs += 1;
        last_outcome = Some(outcome);
    }
    check(api_key_runs == 5, "api_key_run_count")?;
    check(
        last_outcome
            .as_ref()
            .and_then(|outcome| outcome.total_spent)
            == Some(8.0)
            && server.request_count() == 5,
        "total_spend_reaches_abort_threshold",
    )?;
    let denied = plan_live_smoke_run(
        &policy,
        &ledger,
        &deepseek_route,
        &request.model_id,
        &day_one,
    );
    check(
        denied.err()
            == Some(LiveSmokeError::Denied(
                LiveCallDenied::TotalAbortThresholdReached,
            ))
            && server.request_count() == 5,
        "total_abort_threshold_denies_next_run",
    )?;

    // Currency drift, cost-unknown latch and ceiling denial on ledger copies.
    let mut drifted = LiveSmokeLedger::default();
    drifted.routes.insert(
        deepseek_route.ledger_key(),
        synapbench_providers::live_smoke::LiveRouteSpend {
            currency: Some("EUR".into()),
            total_spent: 1.0,
            cost_unknown: false,
            over_limit: false,
            subscription_run_dates: Vec::new(),
        },
    );
    check(
        plan_live_smoke_run(
            &policy,
            &drifted,
            &deepseek_route,
            &request.model_id,
            &day_one,
        )
        .err()
            == Some(LiveSmokeError::Denied(LiveCallDenied::CurrencyMismatch)),
        "currency_drift_denied",
    )?;
    let mut unknown = ledger.clone();
    if let Some(state) = unknown.routes.get_mut(&deepseek_route.ledger_key()) {
        state.cost_unknown = true;
        state.total_spent = 0.0;
    }
    check(
        plan_live_smoke_run(
            &policy,
            &unknown,
            &deepseek_route,
            &request.model_id,
            &day_one,
        )
        .err()
            == Some(LiveSmokeError::Denied(LiveCallDenied::CostUnknown)),
        "cost_unknown_latch_denied",
    )?;
    let mut saturated = ledger.clone();
    if let Some(state) = saturated.routes.get_mut(&deepseek_route.ledger_key()) {
        state.total_spent = 10.5;
    }
    check(
        plan_live_smoke_run(
            &policy,
            &saturated,
            &deepseek_route,
            &request.model_id,
            &day_one,
        )
        .err()
            == Some(LiveSmokeError::Denied(LiveCallDenied::CeilingReached)),
        "total_ceiling_denied",
    )?;

    // Subscription route: one run per UTC day, plan-quota only, no cost.
    let anthropic_route = LiveRouteKey::new("anthropic", "anthropic-sub");
    let anthropic_context = CallContext::fixture("project-a", "anthropic-sub");
    let anthropic_req = anthropic_request();
    let first = run_live_smoke(
        &anthropic_client,
        &anthropic_context,
        &anthropic_req,
        &policy,
        &mut ledger,
        &day_one,
    )?;
    check(
        first.record.outcome == "completed"
            && first.record.plan_quota_used
            && first.record.cost.is_none()
            && first.total_spent.is_none()
            && !first.paid_fallback_authorized
            && first.record.route_mode == "subscription",
        "subscription_run_plan_quota_only",
    )?;
    // At the daily cap (10 runs per UTC date) the next run on the same UTC day
    // is denied without a request.
    let mut capped = ledger.clone();
    if let Some(state) = capped.routes.get_mut(&anthropic_route.ledger_key()) {
        while state.subscription_run_dates.len()
            < synapbench_providers::live_smoke::subscription_daily_cap() as usize
        {
            state.subscription_run_dates.push("2026-01-01".to_string());
        }
    }
    let second_same_day = plan_live_smoke_run(
        &policy,
        &capped,
        &anthropic_route,
        &anthropic_req.model_id,
        &day_one,
    );
    check(
        second_same_day.err()
            == Some(LiveSmokeError::Denied(
                LiveCallDenied::SubscriptionDailyCapReached,
            ))
            && server.request_count() == 6,
        "subscription_daily_cap_same_day",
    )?;
    let next_day = run_live_smoke(
        &anthropic_client,
        &anthropic_context,
        &anthropic_req,
        &policy,
        &mut ledger,
        &day_two,
    )?;
    check(
        next_day.record.outcome == "completed"
            && next_day.record.run_date == "2026-01-02"
            && server.request_count() == 7,
        "subscription_next_day_authorized",
    )?;

    // A failed subscription call consumes the daily slot and adds no spend.
    let openai_route = LiveRouteKey::new("openai", "openai-sub");
    let openai_context = CallContext::fixture("project-a", "openai-sub");
    let openai_req = openai_request();
    let failed = run_live_smoke(
        &openai_client,
        &openai_context,
        &openai_req,
        &policy,
        &mut ledger,
        &day_one,
    )?;
    check(
        failed.record.outcome == "failed"
            && failed.record.plan_quota_used
            && failed.record.cost.is_none()
            && failed.total_spent.is_none()
            && ledger
                .routes
                .get(&openai_route.ledger_key())
                .is_some_and(|state| {
                    state
                        .subscription_run_dates
                        .iter()
                        .filter(|date| date.as_str() == "2026-01-01")
                        .count()
                        == 1
                }),
        "failed_subscription_consumes_slot_without_spend",
    )?;
    let mut capped_failed = ledger.clone();
    if let Some(state) = capped_failed.routes.get_mut(&openai_route.ledger_key()) {
        while state.subscription_run_dates.len()
            < synapbench_providers::live_smoke::subscription_daily_cap() as usize
        {
            state.subscription_run_dates.push("2026-01-01".to_string());
        }
    }
    check(
        plan_live_smoke_run(
            &policy,
            &capped_failed,
            &openai_route,
            &openai_req.model_id,
            &day_one,
        )
        .err()
            == Some(LiveSmokeError::Denied(
                LiveCallDenied::SubscriptionDailyCapReached,
            )),
        "failed_subscription_slot_consumed",
    )?;
    check(
        server.request_count() == 8 && ledger.records.len() == 8,
        "record_count_matches_requests",
    )?;

    // An API-key run without measurable usage latches cost_unknown and blocks
    // later runs on its own ledger.
    let mut no_usage_ledger = LiveSmokeLedger::default();
    let no_usage = run_live_smoke(
        &deepseek_client,
        &context,
        &request,
        &policy,
        &mut no_usage_ledger,
        &day_one,
    )?;
    check(
        no_usage.record.outcome == "failed"
            && no_usage.record.cost.is_none()
            && no_usage.total_spent.is_none()
            && no_usage_ledger
                .routes
                .get(&deepseek_route.ledger_key())
                .is_some_and(|state| state.cost_unknown)
            && server.request_count() == 9,
        "missing_usage_latches_cost_unknown",
    )?;
    check(
        plan_live_smoke_run(
            &policy,
            &no_usage_ledger,
            &deepseek_route,
            &request.model_id,
            &day_one,
        )
        .err()
            == Some(LiveSmokeError::Denied(LiveCallDenied::CostUnknown)),
        "cost_unknown_latch_blocks_later_runs",
    )?;

    // A failed API-key provider call latches cost_unknown and records a failed
    // run without spend.
    let mut failed_ledger = LiveSmokeLedger::default();
    let api_failed = run_live_smoke(
        &deepseek_client,
        &context,
        &request,
        &policy,
        &mut failed_ledger,
        &day_one,
    )?;
    check(
        api_failed.record.outcome == "failed"
            && api_failed.record.cost.is_none()
            && failed_ledger
                .routes
                .get(&deepseek_route.ledger_key())
                .is_some_and(|state| state.cost_unknown)
            && server.request_count() == 10,
        "failed_api_key_call_latches_cost_unknown",
    )?;

    // A run whose measured cost exceeds the per-run or total ceiling fails,
    // latches over_limit and blocks later runs.
    let tiny_route = LiveRouteKey::new("deepseek", "deepseek-tiny");
    let tiny_policy = LiveCallPolicy::from_values(
        true,
        parse_live_routes(
            r#"[{"provider":"deepseek","account_id":"deepseek-tiny","mode":"api_key","total":{"amount":1,"currency":"USD"},"per_run":{"amount":0.5,"currency":"USD"}}]"#,
        )?,
    );
    let tiny_context = CallContext::fixture("project-a", "deepseek-tiny");
    let mut tiny_ledger = LiveSmokeLedger::default();
    let tiny_run = run_live_smoke(
        &deepseek_client,
        &tiny_context,
        &request,
        &tiny_policy,
        &mut tiny_ledger,
        &day_one,
    )?;
    check(
        tiny_run.record.outcome == "failed"
            && tiny_run.record.aborted_at_threshold
            && tiny_run
                .record
                .cost
                .as_ref()
                .is_some_and(|cost| cost.currency == "USD" && cost.amount == 1.6)
            && tiny_ledger
                .routes
                .get(&tiny_route.ledger_key())
                .is_some_and(|state| state.over_limit && state.total_spent == 1.6)
            && server.request_count() == 11,
        "over_limit_run_fails_and_latches",
    )?;
    check(
        plan_live_smoke_run(
            &tiny_policy,
            &tiny_ledger,
            &tiny_route,
            &request.model_id,
            &day_one,
        )
        .err()
            == Some(LiveSmokeError::Denied(LiveCallDenied::CeilingReached)),
        "over_limit_blocks_later_runs",
    )?;

    // Persistence, reload and fail-closed ledger validation.
    ledger.save(&ledger_path)?;
    let reloaded = LiveSmokeLedger::load(&ledger_path)?;
    check(reloaded == ledger, "ledger_round_trip")?;
    let ledger_text = std::fs::read_to_string(&ledger_path)?;
    let prompt_absent = request
        .messages
        .iter()
        .all(|message| message.content.is_empty() || !ledger_text.contains(&message.content));
    let canary_absent = !ledger_text.contains(CANARY) && prompt_absent;
    let canary_probe = json!({"canary_absent": canary_absent});
    check(
        !serde_json::to_string(&canary_probe)?.contains(CANARY) && canary_absent,
        "canary_absent",
    )?;
    let tampered = dir.join("live-smoke-ledger-tampered.json");
    std::fs::write(
        &tampered,
        serde_json::to_vec(&json!({
            "version": 2,
            "routes": {},
            "records": []
        }))?,
    )?;
    check(
        LiveSmokeLedger::load(&tampered).err() == Some(LiveSmokeError::LedgerInvalid),
        "wrong_ledger_version_refused",
    )?;
    std::fs::write(
        &tampered,
        serde_json::to_vec(&json!({
            "version": 1,
            "routes": {},
            "records": [],
            "extra": true
        }))?,
    )?;
    check(
        LiveSmokeLedger::load(&tampered).err() == Some(LiveSmokeError::LedgerInvalid),
        "unknown_ledger_key_refused",
    )?;
    std::fs::write(
        &tampered,
        serde_json::to_vec(&json!({
            "version": 1,
            "routes": {"badkey": {"currency": null, "total_spent": 0.0, "cost_unknown": false, "over_limit": false, "subscription_run_dates": []}},
            "records": []
        }))?,
    )?;
    check(
        LiveSmokeLedger::load(&tampered).err() == Some(LiveSmokeError::LedgerInvalid),
        "malformed_route_key_refused",
    )?;
    let subscription_runs = ledger
        .records
        .iter()
        .filter(|record| record.route_mode == "subscription")
        .count();
    let key_runs = ledger
        .records
        .iter()
        .filter(|record| record.route_mode == "api_key")
        .count();
    let total_spent_usd = ledger
        .routes
        .get(&deepseek_route.ledger_key())
        .map(|state| state.total_spent)
        .unwrap_or(0.0);
    Ok(json!({
        "ok": true,
        "checks": CHECK_COUNT.load(std::sync::atomic::Ordering::Relaxed),
        "routes": policy.route_count(),
        "api_key_runs": key_runs,
        "total_spent_usd": total_spent_usd,
        "subscription_runs": subscription_runs,
        "canary_absent": canary_absent,
        "ledger_version": reloaded.version,
    }))
}
