use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::Args;
use serde_json::{Map, Value, json};

use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_core::live::{
    BillingAmount, LiveCallPolicy, LiveRouteKey, RouteBillingMode, valid_billing_currency,
    valid_live_model_id, valid_route_id,
};
use impkeeper_providers::adapters::ProviderAdapter;
use impkeeper_providers::capability::{ModelCapabilities, ProjectConstraints, ProviderRuntimeGate};
use impkeeper_providers::client::{
    CallContext, CredentialState, ProviderClient, StaticCredentialSource,
};
use impkeeper_providers::contract::{
    Message, Modality, ProviderKind, ProviderRequest, ResponseFormat, Role,
};
use impkeeper_providers::gemini_cloudcode::{
    GEMINI_CLOUDCODE_BASE_URL, load_code_assist_request, parse_load_code_assist_response,
};
use impkeeper_providers::live_smoke::{
    LiveSmokeLedger, LiveSmokeOutcome, LiveSmokePlan, plan_live_smoke_run, run_live_smoke,
};
use impkeeper_providers::live_transport::LiveHttpsTransport;
use impkeeper_providers::subscription::{
    SubscriptionEndpoints, SubscriptionRoute, SubscriptionTokenStore, TOKEN_REFRESH_SKEW_SECONDS,
    parse_token_response, refresh_request_with_client_secret,
};
use impkeeper_providers::transport::Transport;
use impkeeper_security::disclosure::DataClass;

/// Fixed smoke prompt: the live smoke command never accepts a free-text prompt.
pub const LIVE_SMOKE_PROMPT: &str = "Reply with the single word: ok";
/// Fixed request timeout for an explicit live smoke call.
pub const LIVE_SMOKE_TIMEOUT_MS: u64 = 30_000;
/// Maximum credential length: stays below the 4096-byte header value bound
/// including the longest auth scheme prefix (`Bearer ` or `x-api-key`).
pub const MAX_CREDENTIAL_BYTES: usize = 4_000;

/// Explicit live smoke command arguments. No secret is accepted on argv; the
/// credential is read only from the named environment variable.
#[derive(Debug, Args)]
pub struct LiveSmokeArgs {
    /// Ledger JSON file outside the tracked tree (for example under target/).
    #[arg(long)]
    pub ledger: PathBuf,
    /// Official API-key provider adapter id (deepseek, openai, anthropic, gemini, mistral, kimi).
    #[arg(long)]
    pub provider: String,
    /// Account id of the route rule in IMPKEEPER_LIVE_ROUTES.
    #[arg(long)]
    pub account_id: String,
    /// Model id sent to the provider.
    #[arg(long)]
    pub model: String,
    /// Recorded model version label.
    #[arg(long, default_value = "live")]
    pub model_version: String,
    /// Name of the environment variable holding the credential (never its value).
    /// Required for API-key routes; ignored for subscription routes.
    #[arg(long)]
    pub credential_env: Option<String>,
    /// Local token store outside the tracked tree (required for subscription routes).
    #[arg(long)]
    pub token_store: Option<PathBuf>,
    /// Optional environment variable overriding the embedded public OAuth client id (subscription refresh).
    #[arg(long, default_value = "IMPKEEPER_SUBSCRIPTION_CLIENT_ID")]
    pub client_id_env: String,
    /// Explicit per-provider/per-account opt-in for the experimental subscription route.
    #[arg(long)]
    pub experimental_opt_in: bool,
    /// Maximum output tokens for the single smoke request.
    #[arg(long, default_value_t = 16, value_parser = clap::value_parser!(u32).range(1..=64))]
    pub max_output_tokens: u32,
    /// Verified input price per million tokens for the model (API-key routes).
    #[arg(long)]
    pub input_price_per_million: Option<f64>,
    /// Verified output price per million tokens for the model (API-key routes).
    #[arg(long)]
    pub output_price_per_million: Option<f64>,
    /// Three-letter uppercase billing currency of the price snapshot.
    #[arg(long)]
    pub price_currency: Option<String>,
    /// Validate policy, ledger, model and price snapshot and print the plan without a call or write.
    #[arg(long)]
    pub plan_only: bool,
}

#[derive(Debug, Clone)]
struct PricingSnapshot {
    input_price_per_million: f64,
    output_price_per_million: f64,
    currency: String,
}

/// Owner review of a latched `cost_unknown` flag on one API-key route. It
/// clears only that flag after the owner confirmed at the provider that the
/// failed run was not billed; spend, the `over_limit` latch and all run
/// records stay unchanged.
#[derive(Debug, Args)]
pub struct LiveSmokeReviewArgs {
    /// Ledger JSON file written by `live-smoke`.
    #[arg(long)]
    pub ledger: PathBuf,
    /// Provider adapter id of the route.
    #[arg(long)]
    pub provider: String,
    /// Account id of the route.
    #[arg(long)]
    pub account_id: String,
    /// Required: the owner checked the provider's usage and billing records and
    /// confirms that the run which latched `cost_unknown` was not charged.
    #[arg(long)]
    pub confirm_no_charge: bool,
}

/// Clear the `cost_unknown` latch of one route after an explicit owner
/// confirmation. Refusals write nothing: an unconfirmed call, a route without
/// the latch and an invalid ledger all fail closed with a fixed label.
pub fn run_live_smoke_review_command(
    args: &LiveSmokeReviewArgs,
) -> Result<Value, Box<dyn std::error::Error>> {
    if !valid_route_id(&args.provider) || !valid_route_id(&args.account_id) {
        return Err(fixed_error("live_route_invalid"));
    }
    if !args.confirm_no_charge {
        return Err(fixed_error("live_review_confirmation_required"));
    }
    let mut ledger =
        LiveSmokeLedger::load(&args.ledger).map_err(|error| fixed_error(error.label()))?;
    let key = LiveRouteKey::new(&args.provider, &args.account_id).ledger_key();
    let Some(state) = ledger.routes.get_mut(&key) else {
        return Err(fixed_error("live_review_not_needed"));
    };
    if !state.cost_unknown {
        return Err(fixed_error("live_review_not_needed"));
    }
    state.cost_unknown = false;
    let (total_spent, over_limit) = (state.total_spent, state.over_limit);
    ledger
        .save(&args.ledger)
        .map_err(|error| fixed_error(error.label()))?;
    Ok(json!({
        "ok": true,
        "provider": args.provider,
        "account_id": args.account_id,
        "cost_unknown_cleared": true,
        "total_spent": total_spent,
        "over_limit": over_limit,
    }))
}

fn fixed_error(label: &'static str) -> Box<dyn std::error::Error> {
    label.into()
}

fn adapter_for(provider: &str) -> Option<ProviderAdapter> {
    match provider {
        "openai" => Some(ProviderAdapter::openai()),
        "anthropic" => Some(ProviderAdapter::anthropic()),
        "gemini" => Some(ProviderAdapter::gemini()),
        "mistral" => Some(ProviderAdapter::mistral()),
        "kimi" => Some(ProviderAdapter::kimi()),
        "deepseek" => Some(ProviderAdapter::deepseek()),
        _ => None,
    }
}

pub(crate) fn valid_credential_env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    match bytes.next() {
        Some(b) if b.is_ascii_uppercase() => {}
        _ => return false,
    }
    name.len() <= 64 && bytes.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

fn validate_credential_value(value: &str) -> Result<(), &'static str> {
    if value.is_empty()
        || value.len() > MAX_CREDENTIAL_BYTES
        || value.bytes().any(|b| !(0x21..=0x7e).contains(&b))
    {
        return Err("live_credential_invalid");
    }
    Ok(())
}

fn read_credential_with(
    env_name: &str,
    lookup: impl FnOnce(&str) -> Option<String>,
) -> Result<String, &'static str> {
    if !valid_credential_env_name(env_name) {
        return Err("live_credential_invalid");
    }
    let secret = lookup(env_name).ok_or("live_credential_invalid")?;
    validate_credential_value(&secret)?;
    Ok(secret)
}

fn valid_model_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 64
        && version.bytes().all(|b| b.is_ascii_graphic() && b != b' ')
}

fn resolve_pricing(
    args: &LiveSmokeArgs,
    total: &BillingAmount,
) -> Result<PricingSnapshot, &'static str> {
    let (Some(input), Some(output), Some(currency)) = (
        args.input_price_per_million,
        args.output_price_per_million,
        args.price_currency.as_deref(),
    ) else {
        return Err("live_pricing_missing");
    };
    if !input.is_finite() || input <= 0.0 || !output.is_finite() || output < 0.0 {
        return Err("live_pricing_invalid");
    }
    if !valid_billing_currency(currency) {
        return Err("live_pricing_invalid");
    }
    if currency != total.currency {
        return Err("live_currency_mismatch");
    }
    Ok(PricingSnapshot {
        input_price_per_million: input,
        output_price_per_million: output,
        currency: currency.to_string(),
    })
}

fn money_json(currency: &str, amount: f64) -> Value {
    json!({ "amount": amount, "currency": currency })
}

/// Route class label reported in plan/outcome JSON: the subscription routes are
/// experimental harness-emulation routes (ADR 0009).
fn route_class_for(route_mode: &str) -> (&'static str, bool) {
    if route_mode == "subscription" {
        ("experimental", true)
    } else {
        ("official", false)
    }
}

fn plan_json(plan: &LiveSmokePlan) -> Value {
    let mut out = Map::new();
    out.insert("ok".into(), json!(true));
    out.insert("plan_only".into(), json!(true));
    out.insert("provider".into(), json!(plan.route.provider));
    out.insert("account_id".into(), json!(plan.route.account_id));
    out.insert("route_mode".into(), json!(plan.mode.as_str()));
    let (route_class, experimental) = route_class_for(plan.mode.as_str());
    out.insert("route_class".into(), json!(route_class));
    out.insert("experimental".into(), json!(experimental));
    out.insert("model_id".into(), json!(plan.model_id));
    out.insert("run_date".into(), json!(plan.run_date));
    match &plan.mode {
        RouteBillingMode::ApiKey { total, per_run } => {
            out.insert("total".into(), money_json(&total.currency, total.amount));
            out.insert(
                "per_run".into(),
                money_json(&per_run.currency, per_run.amount),
            );
            if let Some(thresholds) = &plan.abort_thresholds {
                out.insert(
                    "abort_thresholds".into(),
                    json!({
                        "total": money_json(&thresholds.total.currency, thresholds.total.amount),
                        "per_run": money_json(&thresholds.per_run.currency, thresholds.per_run.amount),
                    }),
                );
            } else {
                out.insert("abort_thresholds".into(), Value::Null);
            }
        }
        RouteBillingMode::Subscription => {
            out.insert("total".into(), Value::Null);
            out.insert("per_run".into(), Value::Null);
            out.insert("abort_thresholds".into(), Value::Null);
        }
    }
    Value::Object(out)
}

fn outcome_json(outcome: &LiveSmokeOutcome) -> Value {
    let record = &outcome.record;
    let mut out = Map::new();
    out.insert("ok".into(), json!(record.outcome == "completed"));
    out.insert("plan_only".into(), json!(false));
    out.insert("provider".into(), json!(record.provider));
    out.insert("account_id".into(), json!(record.account_id));
    out.insert("route_mode".into(), json!(record.route_mode));
    let (route_class, experimental) = route_class_for(&record.route_mode);
    out.insert("route_class".into(), json!(route_class));
    out.insert("experimental".into(), json!(experimental));
    out.insert("model_id".into(), json!(record.model_id));
    out.insert("run_date".into(), json!(record.run_date));
    out.insert("outcome".into(), json!(record.outcome));
    out.insert("failure_kind".into(), json!(record.failure_kind));
    out.insert("input_tokens".into(), json!(record.input_tokens));
    out.insert("output_tokens".into(), json!(record.output_tokens));
    out.insert("total_tokens".into(), json!(record.total_tokens));
    out.insert(
        "cost".into(),
        match &record.cost {
            Some(cost) => money_json(&cost.currency, cost.amount),
            None => Value::Null,
        },
    );
    out.insert("plan_quota_used".into(), json!(record.plan_quota_used));
    out.insert(
        "aborted_at_threshold".into(),
        json!(record.aborted_at_threshold),
    );
    out.insert("total_spent".into(), json!(outcome.total_spent));
    out.insert(
        "paid_fallback_authorized".into(),
        json!(outcome.paid_fallback_authorized),
    );
    Value::Object(out)
}

/// Runtime gate for exactly one explicit live smoke invocation: the explicit
/// command with its named route, model and version is the one-run consent.
/// Any other provider, account, model or version is denied.
struct InvocationGate {
    provider: ProviderKind,
    account_id: String,
    model_id: String,
    model_version: String,
    experimental_opt_in: bool,
}

impl ProviderRuntimeGate for InvocationGate {
    fn is_model_enabled(
        &self,
        provider: ProviderKind,
        account_id: &str,
        model_id: &str,
        model_version: &str,
    ) -> bool {
        provider == self.provider
            && account_id == self.account_id
            && model_id == self.model_id
            && model_version == self.model_version
    }

    fn experimental_opt_in(&self, provider: ProviderKind, account_id: &str) -> bool {
        self.experimental_opt_in && provider == self.provider && account_id == self.account_id
    }

    fn project_constraints(&self, _project_id: &str) -> Option<ProjectConstraints> {
        None
    }
}

fn live_request(model_id: &str, model_version: &str, max_output_tokens: u32) -> ProviderRequest {
    ProviderRequest {
        project_id: "live-smoke".into(),
        task_id: "live-smoke".into(),
        model_id: model_id.into(),
        model_version: model_version.into(),
        messages: vec![Message::new(Role::User, LIVE_SMOKE_PROMPT)],
        tools: Vec::new(),
        response_format: ResponseFormat::Text,
        modalities: vec![Modality::Text],
        max_output_tokens: Some(max_output_tokens),
        stream: true,
        effort: None,
        metadata: BTreeMap::new(),
    }
}

fn build_client(
    adapter: ProviderAdapter,
    transport: Arc<dyn Transport>,
    secret: String,
    args: &LiveSmokeArgs,
    pricing: Option<&PricingSnapshot>,
    experimental_opt_in: bool,
) -> ProviderClient {
    let kind = adapter.kind();
    let mut capabilities = ModelCapabilities::fixture_for(kind);
    if let Some(pricing) = pricing {
        capabilities.input_price_per_million = Some(pricing.input_price_per_million);
        capabilities.output_price_per_million = Some(pricing.output_price_per_million);
        capabilities.price_currency = Some(pricing.currency.clone());
    } else {
        capabilities.experimental = true;
    }
    let gate = InvocationGate {
        provider: kind,
        account_id: args.account_id.clone(),
        model_id: args.model.clone(),
        model_version: args.model_version.clone(),
        experimental_opt_in,
    };
    ProviderClient::new(
        adapter,
        transport,
        Arc::new(StaticCredentialSource::new(secret)),
        Arc::new(gate),
        capabilities,
    )
}

fn run_and_record(
    client: &ProviderClient,
    args: &LiveSmokeArgs,
    policy: &LiveCallPolicy,
    ledger: &mut LiveSmokeLedger,
    ledger_path: &Path,
    clock: &dyn Clock,
) -> Result<Value, Box<dyn std::error::Error>> {
    let request = live_request(&args.model, &args.model_version, args.max_output_tokens);
    let context = CallContext {
        project_id: "live-smoke".into(),
        task_id: "live-smoke".into(),
        agent: "live-smoke".into(),
        tool: "http".into(),
        operation: "generate".into(),
        account_id: args.account_id.clone(),
        credential_ref: Some("live-smoke-credential".into()),
        credential_state: CredentialState::Valid,
        workflow: None,
        // A built-in prompt without project data.
        data_class: DataClass::Public,
    };
    let outcome = run_live_smoke(client, &context, &request, policy, ledger, clock)
        .map_err(|error| fixed_error(error.label()))?;
    ledger
        .save(ledger_path)
        .map_err(|error| fixed_error(error.label()))?;
    Ok(outcome_json(&outcome))
}

/// Run the explicit live smoke command. Refusals write nothing and return the
/// fixed label as the error; a recorded smoke run returns the fixed JSON key
/// set without any credential, prompt or response text.
pub fn run_live_smoke_command(args: &LiveSmokeArgs) -> Result<Value, Box<dyn std::error::Error>> {
    let policy = LiveCallPolicy::from_env();
    run_live_smoke_with(
        args,
        &policy,
        adapter_for,
        |name| std::env::var(name).ok(),
        || {
            LiveHttpsTransport::from_native_roots(LIVE_SMOKE_TIMEOUT_MS)
                .map(|transport| Arc::new(transport) as Arc<dyn Transport>)
                .map_err(|_| fixed_error("live_transport_unavailable"))
        },
    )
}

/// Testable command seam: policy, adapter factory, credential lookup and
/// transport factory are injected so the full validation, build, gate, run and
/// ledger path can be exercised without a live provider or process env changes.
fn run_live_smoke_with(
    args: &LiveSmokeArgs,
    policy: &LiveCallPolicy,
    adapter_factory: impl FnOnce(&str) -> Option<ProviderAdapter>,
    env_lookup: impl FnOnce(&str) -> Option<String>,
    transport_factory: impl FnOnce() -> Result<Arc<dyn Transport>, Box<dyn std::error::Error>>,
) -> Result<Value, Box<dyn std::error::Error>> {
    run_live_smoke_with_base(
        args,
        policy,
        adapter_factory,
        env_lookup,
        transport_factory,
        None,
        &SystemClock,
    )
}

/// Subscription adapter for a route; `subscription_base` is an optional loopback
/// fixture override that roots both the adapter and the OAuth endpoints at a
/// scripted fixture server. `project_id` is the discovered Cloud Code project
/// of the Gemini / Antigravity route.
fn subscription_adapter(
    route: SubscriptionRoute,
    subscription_base: Option<&str>,
    project_id: Option<&str>,
) -> Option<ProviderAdapter> {
    let adapter = match route {
        SubscriptionRoute::OpenAiCodex => ProviderAdapter::openai_subscription(),
        SubscriptionRoute::AnthropicClaudeCode => ProviderAdapter::anthropic_subscription(),
        SubscriptionRoute::GeminiAntigravity => {
            ProviderAdapter::gemini_antigravity_subscription(project_id?)
        }
    };
    Some(match subscription_base {
        Some(base) => adapter.with_base_url(base),
        None => adapter,
    })
}

fn subscription_endpoints(
    route: SubscriptionRoute,
    subscription_base: Option<&str>,
) -> SubscriptionEndpoints {
    match subscription_base {
        Some(base) => route.endpoints_at(base),
        None => route.endpoints(),
    }
}

pub(crate) fn run_live_smoke_with_base(
    args: &LiveSmokeArgs,
    policy: &LiveCallPolicy,
    adapter_factory: impl FnOnce(&str) -> Option<ProviderAdapter>,
    env_lookup: impl FnOnce(&str) -> Option<String>,
    transport_factory: impl FnOnce() -> Result<Arc<dyn Transport>, Box<dyn std::error::Error>>,
    subscription_base: Option<String>,
    clock: &dyn Clock,
) -> Result<Value, Box<dyn std::error::Error>> {
    let provider_kind = match args.provider.as_str() {
        "openai" => ProviderKind::OpenAi,
        "anthropic" => ProviderKind::Anthropic,
        "gemini" => ProviderKind::Gemini,
        "mistral" => ProviderKind::Mistral,
        "kimi" => ProviderKind::Kimi,
        "deepseek" => ProviderKind::DeepSeek,
        _ => return Err(fixed_error("live_provider_unsupported")),
    };
    if !valid_live_model_id(&args.model) || !valid_model_version(&args.model_version) {
        return Err(fixed_error("live_model_invalid"));
    }
    if !valid_route_id(provider_kind.as_str()) || !valid_route_id(&args.account_id) {
        return Err(fixed_error("live_route_invalid"));
    }
    let mut ledger =
        LiveSmokeLedger::load(&args.ledger).map_err(|error| fixed_error(error.label()))?;
    let route = LiveRouteKey::new(provider_kind.as_str(), args.account_id.as_str());
    let plan = plan_live_smoke_run(policy, &ledger, &route, &args.model, clock)
        .map_err(|error| fixed_error(error.label()))?;
    let env_lookup = env_lookup;
    match &plan.mode {
        RouteBillingMode::ApiKey { total, .. } => {
            let credential_env = args
                .credential_env
                .as_deref()
                .ok_or_else(|| fixed_error("live_credential_invalid"))?;
            let secret = read_credential_with(credential_env, env_lookup).map_err(fixed_error)?;
            let pricing = resolve_pricing(args, total).map_err(fixed_error)?;
            if args.plan_only {
                return Ok(plan_json(&plan));
            }
            let adapter = adapter_factory(&args.provider)
                .ok_or_else(|| fixed_error("live_provider_unsupported"))?;
            let transport = transport_factory()?;
            let client = build_client(adapter, transport, secret, args, Some(&pricing), false);
            run_and_record(&client, args, policy, &mut ledger, &args.ledger, clock)
        }
        RouteBillingMode::Subscription => {
            let subscription_route = SubscriptionRoute::for_provider(&args.provider)
                .ok_or_else(|| fixed_error("live_subscription_route_unavailable"))?;
            if !args.experimental_opt_in {
                return Err(fixed_error("live_experimental_opt_in_required"));
            }
            let token_store_path = args
                .token_store
                .as_deref()
                .ok_or_else(|| fixed_error("subscription_auth_missing"))?;
            let mut store = SubscriptionTokenStore::load(token_store_path)
                .map_err(|error| fixed_error(error.label()))?;
            let mut tokens = store
                .tokens_for(&args.provider, &args.account_id)
                .map_err(|error| fixed_error(error.label()))?;
            if args.plan_only {
                return Ok(plan_json(&plan));
            }
            let transport = transport_factory()?;
            let now_unix = clock.now_unix_seconds();
            if tokens.needs_refresh(now_unix, TOKEN_REFRESH_SKEW_SECONDS) {
                let refresh_token = tokens
                    .refresh_token
                    .clone()
                    .ok_or_else(|| fixed_error("subscription_refresh_unavailable"))?;
                if !valid_credential_env_name(&args.client_id_env) {
                    return Err(fixed_error("subscription_client_id_invalid"));
                }
                let client_id = crate::subscription_auth::resolve_client_id(
                    subscription_route,
                    &args.client_id_env,
                    env_lookup,
                )
                .map_err(fixed_error)?;
                let endpoints =
                    subscription_endpoints(subscription_route, subscription_base.as_deref());
                let client_secret = subscription_route.default_client_secret();
                let request = refresh_request_with_client_secret(
                    &endpoints,
                    &client_id,
                    client_secret.as_deref(),
                    &refresh_token,
                )
                .map_err(|error| fixed_error(error.label()))?;
                let response = transport
                    .send(&request)
                    .map_err(|_| fixed_error("subscription_transport_error"))?;
                let mut refreshed = parse_token_response(
                    subscription_route,
                    response.status,
                    &response.body,
                    now_unix,
                )
                .map_err(|error| fixed_error(error.label()))?;
                if refreshed.refresh_token.is_none() {
                    refreshed.refresh_token = Some(refresh_token);
                }
                refreshed.account_label = tokens.account_label.clone();
                store
                    .set(&args.provider, &args.account_id, &refreshed, true, now_unix)
                    .map_err(|error| fixed_error(error.label()))?;
                store
                    .save(token_store_path)
                    .map_err(|error| fixed_error(error.label()))?;
                tokens = refreshed;
            }
            let project_id = if subscription_route == SubscriptionRoute::GeminiAntigravity {
                // Cloud Code project discovery runs after token load/refresh
                // and before the pre-call ledger record; a refusal writes
                // nothing.
                let base = subscription_base
                    .as_deref()
                    .unwrap_or(GEMINI_CLOUDCODE_BASE_URL);
                let request = load_code_assist_request(base, &tokens.access_token)
                    .map_err(|error| fixed_error(error.label()))?;
                let response = transport
                    .send(&request)
                    .map_err(|_| fixed_error("subscription_transport_error"))?;
                let project = parse_load_code_assist_response(response.status, &response.body)
                    .map_err(|error| fixed_error(error.label()))?;
                Some(project)
            } else {
                None
            };
            let adapter = subscription_adapter(
                subscription_route,
                subscription_base.as_deref(),
                project_id.as_deref(),
            )
            .ok_or_else(|| fixed_error("subscription_route_unavailable"))?
            .with_experimental_opt_in(true);
            let client = build_client(adapter, transport, tokens.access_token, args, None, true);
            run_and_record(&client, args, policy, &mut ledger, &args.ledger, clock)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::sync::{Arc, Mutex};
    use std::thread;

    use impkeeper_core::clock::FixedClock;
    use impkeeper_core::live::parse_live_routes;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

    const CANARY: &str = "CANARY_LIVE_SMOKE_COMMAND_WP03_7B21";
    const NOW: i64 = 1_767_225_600;

    fn args_for(ledger: &Path, plan_only: bool) -> LiveSmokeArgs {
        LiveSmokeArgs {
            ledger: ledger.to_path_buf(),
            provider: "deepseek".into(),
            account_id: "deepseek-api".into(),
            model: "deepseek-chat".into(),
            model_version: "live".into(),
            credential_env: Some("IMPKEEPER_TEST_KEY".into()),
            token_store: None,
            client_id_env: "IMPKEEPER_SUBSCRIPTION_CLIENT_ID".into(),
            experimental_opt_in: false,
            max_output_tokens: 16,
            input_price_per_million: Some(1.0),
            output_price_per_million: Some(2.0),
            price_currency: Some("USD".into()),
            plan_only,
        }
    }

    fn api_key_policy() -> LiveCallPolicy {
        LiveCallPolicy::from_values(
            true,
            parse_live_routes(
                r#"[{"provider":"deepseek","account_id":"deepseek-api","mode":"api_key","total":{"amount":10,"currency":"USD"},"per_run":{"amount":2,"currency":"USD"}}]"#,
            )
            .expect("routes"),
        )
    }

    fn chat_usage_sse() -> Vec<u8> {
        [
            r#"data: {"id":"chatcmpl_live","choices":[{"delta":{"content":"ok"},"finish_reason":null}]}"#,
            "",
            r#"data: {"id":"chatcmpl_live","choices":[{"delta":{},"finish_reason":"stop"}]}"#,
            "",
            r#"data: {"id":"chatcmpl_live","choices":[],"usage":{"prompt_tokens":1000000,"completion_tokens":500000,"total_tokens":1500000}}"#,
            "",
            "data: [DONE]",
            "",
        ]
        .join("\n")
        .into_bytes()
    }

    fn ok_response_bytes() -> Vec<u8> {
        let body = chat_usage_sse();
        let mut out = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(&body);
        out
    }

    fn error_response_bytes() -> Vec<u8> {
        let body = br#"{"error":{"message":"fixture failure"}}"#.to_vec();
        let mut out = format!(
            "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(&body);
        out
    }

    fn spawn_tls_server(
        cert_chain: Vec<CertificateDer<'static>>,
        key: PrivateKeyDer<'static>,
        reply: Vec<u8>,
    ) -> (SocketAddr, thread::JoinHandle<()>, Arc<Mutex<Vec<u8>>>) {
        #[allow(deprecated)]
        let builder = rustls::ServerConfig::builder();
        let config = Arc::new(
            builder
                .with_no_client_auth()
                .with_single_cert(cert_chain, key)
                .expect("server config"),
        );
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let captured = Arc::new(Mutex::new(Vec::new()));
        let captured_for_thread = Arc::clone(&captured);
        let handle = thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let connection = rustls::ServerConnection::new(config).expect("server conn");
            let mut tls = rustls::StreamOwned::new(connection, stream);
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut header_end = None;
            let mut content_length = 0usize;
            while let Ok(read) = tls.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                buffer.extend_from_slice(&chunk[..read]);
                if header_end.is_none()
                    && let Some(position) =
                        buffer.windows(4).position(|window| window == b"\r\n\r\n")
                {
                    header_end = Some(position + 4);
                    let head = String::from_utf8_lossy(&buffer[..position]);
                    for line in head.split("\r\n") {
                        if let Some((name, value)) = line.split_once(':')
                            && name.eq_ignore_ascii_case("content-length")
                        {
                            content_length = value.trim().parse::<usize>().unwrap_or(0);
                        }
                    }
                }
                if let Some(end) = header_end
                    && buffer.len() >= end + content_length
                {
                    break;
                }
            }
            captured_for_thread
                .lock()
                .expect("capture lock")
                .extend_from_slice(&buffer);
            let _ = tls.write_all(&reply);
            let _ = tls.flush();
        });
        (addr, handle, captured)
    }

    fn cert_material() -> (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>) {
        let certified =
            rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).expect("cert");
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            certified.signing_key.serialize_der(),
        ));
        (vec![certified.cert.der().clone()], key)
    }

    #[test]
    fn credential_env_validation_is_fail_closed() {
        assert!(valid_credential_env_name("IMPKEEPER_LIVE_KEY_1"));
        assert!(!valid_credential_env_name("lower_case"));
        assert!(!valid_credential_env_name("1STARTS_WITH_DIGIT"));
        assert!(!valid_credential_env_name("HAS-DASH"));
        assert!(!valid_credential_env_name(""));
        assert_eq!(
            read_credential_with("missing var name", |name| {
                Some(format!("value-for-{name}"))
            }),
            Err("live_credential_invalid")
        );
        assert_eq!(
            read_credential_with("IMPKEEPER_TEST_KEY", |_| None),
            Err("live_credential_invalid")
        );
        assert_eq!(
            read_credential_with("IMPKEEPER_TEST_KEY", |_| Some(String::new())),
            Err("live_credential_invalid")
        );
        assert_eq!(
            read_credential_with("IMPKEEPER_TEST_KEY", |_| Some("abc\ndef".into())),
            Err("live_credential_invalid")
        );
        assert_eq!(
            read_credential_with("IMPKEEPER_TEST_KEY", |_| Some("has space".into())),
            Err("live_credential_invalid")
        );
        assert_eq!(
            read_credential_with("IMPKEEPER_TEST_KEY", |_| Some("token-value_123".into()))
                .as_deref(),
            Ok("token-value_123")
        );
        assert_eq!(
            read_credential_with("IMPKEEPER_TEST_KEY", |_| Some(
                "x".repeat(MAX_CREDENTIAL_BYTES + 1)
            )),
            Err("live_credential_invalid")
        );
        assert!(
            read_credential_with("IMPKEEPER_TEST_KEY", |_| Some(
                "x".repeat(MAX_CREDENTIAL_BYTES)
            ))
            .is_ok()
        );
    }

    #[test]
    fn pricing_resolution_rejects_bad_prices() {
        let mut args = args_for(Path::new("ledger.json"), true);
        let api_key = impkeeper_core::live::BillingAmount {
            currency: "USD".into(),
            amount: 10.0,
        };
        let pricing = resolve_pricing(&args, &api_key).expect("pricing");
        assert_eq!(pricing.input_price_per_million, 1.0);
        assert_eq!(pricing.currency, "USD");
        args.price_currency = Some("usd".into());
        assert_eq!(
            resolve_pricing(&args, &api_key).err(),
            Some("live_pricing_invalid")
        );
        args.price_currency = Some("EUR".into());
        assert_eq!(
            resolve_pricing(&args, &api_key).err(),
            Some("live_currency_mismatch")
        );
        args.price_currency = Some("USD".into());
        args.input_price_per_million = Some(f64::NAN);
        assert_eq!(
            resolve_pricing(&args, &api_key).err(),
            Some("live_pricing_invalid")
        );
        args.input_price_per_million = Some(1.0);
        args.output_price_per_million = None;
        assert_eq!(
            resolve_pricing(&args, &api_key).err(),
            Some("live_pricing_missing")
        );
    }

    #[test]
    fn invocation_gate_and_request_are_exactly_scoped() {
        let gate = InvocationGate {
            provider: ProviderKind::DeepSeek,
            account_id: "account-a".into(),
            model_id: "model-a".into(),
            model_version: "version-a".into(),
            experimental_opt_in: false,
        };
        assert!(gate.is_model_enabled(ProviderKind::DeepSeek, "account-a", "model-a", "version-a"));
        assert!(!gate.is_model_enabled(ProviderKind::OpenAi, "account-a", "model-a", "version-a"));
        assert!(!gate.is_model_enabled(
            ProviderKind::DeepSeek,
            "account-b",
            "model-a",
            "version-a"
        ));
        assert!(!gate.is_model_enabled(
            ProviderKind::DeepSeek,
            "account-a",
            "model-b",
            "version-a"
        ));
        assert!(!gate.is_model_enabled(
            ProviderKind::DeepSeek,
            "account-a",
            "model-a",
            "version-b"
        ));
        assert!(!gate.experimental_opt_in(ProviderKind::DeepSeek, "account-a"));
        assert!(gate.project_constraints("project-a").is_none());
        let opted_in = InvocationGate {
            provider: ProviderKind::OpenAi,
            account_id: "openai-sub".into(),
            model_id: "model-a".into(),
            model_version: "version-a".into(),
            experimental_opt_in: true,
        };
        assert!(opted_in.experimental_opt_in(ProviderKind::OpenAi, "openai-sub"));
        assert!(!opted_in.experimental_opt_in(ProviderKind::OpenAi, "other-account"));
        assert!(!opted_in.experimental_opt_in(ProviderKind::Anthropic, "openai-sub"));

        let request = live_request("deepseek-chat", "live", 16);
        assert_eq!(request.project_id, "live-smoke");
        assert_eq!(request.task_id, "live-smoke");
        assert_eq!(request.model_id, "deepseek-chat");
        assert_eq!(request.model_version, "live");
        assert_eq!(request.max_output_tokens, Some(16));
        assert!(request.stream);
        assert_eq!(request.effort, None);
        assert!(request.tools.is_empty());
        assert_eq!(request.response_format, ResponseFormat::Text);
        assert_eq!(request.modalities, vec![Modality::Text]);
        assert!(request.metadata.is_empty());
        assert_eq!(request.messages.len(), 1);
        assert_eq!(request.messages[0].role, Role::User);
        assert_eq!(request.messages[0].content, LIVE_SMOKE_PROMPT);
        assert_eq!(LIVE_SMOKE_PROMPT, "Reply with the single word: ok");
    }

    #[test]
    fn plan_only_validates_without_transport_or_ledger_write() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.json");
        let args = args_for(&ledger_path, true);
        let policy = api_key_policy();
        let transport_called = Cell::new(false);
        let value = run_live_smoke_with(
            &args,
            &policy,
            |_| None,
            |name| (name == "IMPKEEPER_TEST_KEY").then(|| CANARY.to_string()),
            || {
                transport_called.set(true);
                Err(fixed_error("transport must not be built for --plan-only"))
            },
        )
        .expect("plan");
        assert!(!transport_called.get());
        assert_eq!(value["ok"], true);
        assert_eq!(value["plan_only"], true);
        assert_eq!(value["provider"], "deepseek");
        assert_eq!(value["route_mode"], "api_key");
        assert_eq!(value["total"]["amount"], 10.0);
        assert_eq!(value["per_run"]["currency"], "USD");
        assert_eq!(value["abort_thresholds"]["total"]["amount"], 8.0);
        assert_eq!(value["abort_thresholds"]["per_run"]["amount"], 1.6);
        assert!(!ledger_path.exists());
        assert!(!value.to_string().contains(CANARY));
    }

    #[test]
    fn full_command_path_records_one_loopback_tls_run_with_fixed_request() {
        let (cert_chain, key) = cert_material();
        let (addr, handle, captured) =
            spawn_tls_server(cert_chain.clone(), key, ok_response_bytes());
        let port = addr.port();
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.json");
        let args = args_for(&ledger_path, false);
        let policy = api_key_policy();
        let value = run_live_smoke_with(
            &args,
            &policy,
            |provider| {
                adapter_for(provider)
                    .map(|adapter| adapter.with_base_url(format!("https://localhost:{port}")))
            },
            |name| (name == "IMPKEEPER_TEST_KEY").then(|| CANARY.to_string()),
            || {
                LiveHttpsTransport::with_root_certificates(cert_chain.clone(), 5_000, 1_048_576)
                    .map(|transport| Arc::new(transport) as Arc<dyn Transport>)
                    .map_err(|_| fixed_error("live_transport_unavailable"))
            },
        )
        .expect("run");
        handle.join().expect("server joined");

        let mut keys: Vec<&str> = value
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec![
                "aborted_at_threshold",
                "account_id",
                "cost",
                "experimental",
                "failure_kind",
                "input_tokens",
                "model_id",
                "ok",
                "outcome",
                "output_tokens",
                "paid_fallback_authorized",
                "plan_only",
                "plan_quota_used",
                "provider",
                "route_class",
                "route_mode",
                "run_date",
                "total_spent",
                "total_tokens",
            ]
        );
        assert_eq!(value["ok"], true);
        assert_eq!(value["plan_only"], false);
        assert_eq!(value["outcome"], "completed");
        assert_eq!(value["failure_kind"], Value::Null);
        assert_eq!(value["input_tokens"], 1_000_000);
        assert_eq!(value["output_tokens"], 500_000);
        assert_eq!(value["total_tokens"], 1_500_000);
        assert_eq!(value["cost"]["amount"], 2.0);
        assert_eq!(value["cost"]["currency"], "USD");
        assert_eq!(value["aborted_at_threshold"], true);
        assert_eq!(value["plan_quota_used"], false);
        assert_eq!(value["paid_fallback_authorized"], false);
        assert_eq!(value["total_spent"], 2.0);
        let text = value.to_string();
        assert!(!text.contains(CANARY));
        let ledger_text = std::fs::read_to_string(&ledger_path).expect("ledger file");
        assert!(!ledger_text.contains(CANARY));
        assert!(ledger_text.contains("deepseek/deepseek-api"));

        let request = String::from_utf8_lossy(&captured.lock().expect("lock")).to_string();
        assert!(request.starts_with("POST /chat/completions HTTP/1.1\r\n"));
        assert!(request.contains(&format!("Host: localhost:{port}\r\n")));
        assert!(request.contains("deepseek-chat"));
        assert!(request.contains(LIVE_SMOKE_PROMPT));
        assert!(request.contains("\"stream\":true"));
        assert!(request.contains("\"max_tokens\":16"));
        assert!(!request.contains("\"tools\":["));
        assert!(request.contains(CANARY), "credential must be injected");
    }

    #[test]
    fn full_command_path_records_failed_provider_run() {
        let (cert_chain, key) = cert_material();
        let (addr, handle, _captured) =
            spawn_tls_server(cert_chain.clone(), key, error_response_bytes());
        let port = addr.port();
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.json");
        let args = args_for(&ledger_path, false);
        let policy = api_key_policy();
        let value = run_live_smoke_with(
            &args,
            &policy,
            |provider| {
                adapter_for(provider)
                    .map(|adapter| adapter.with_base_url(format!("https://localhost:{port}")))
            },
            |name| (name == "IMPKEEPER_TEST_KEY").then(|| CANARY.to_string()),
            || {
                LiveHttpsTransport::with_root_certificates(cert_chain.clone(), 5_000, 1_048_576)
                    .map(|transport| Arc::new(transport) as Arc<dyn Transport>)
                    .map_err(|_| fixed_error("live_transport_unavailable"))
            },
        )
        .expect("failed run is still a recorded outcome");
        handle.join().expect("server joined");
        assert_eq!(value["ok"], false);
        assert_eq!(value["outcome"], "failed");
        assert_eq!(value["failure_kind"], "server_error");
        assert_eq!(value["cost"], Value::Null);
        assert_eq!(value["input_tokens"], Value::Null);
        let ledger_text = std::fs::read_to_string(&ledger_path).expect("ledger file");
        assert!(!ledger_text.contains(CANARY));
        let ledger: Value = serde_json::from_str(&ledger_text).expect("ledger json");
        assert_eq!(
            ledger["routes"]["deepseek/deepseek-api"]["cost_unknown"],
            true
        );
        assert_eq!(
            ledger["routes"]["deepseek/deepseek-api"]["total_spent"],
            0.0
        );
        assert_eq!(ledger["records"].as_array().expect("records").len(), 1);
        assert_eq!(ledger["records"][0]["outcome"], "failed");
        assert_eq!(ledger["records"][0]["failure_kind"], "server_error");
    }

    fn too_many_requests_response_bytes() -> Vec<u8> {
        let body = br#"{"error":{"code":"insufficient_quota","message":"fixture quota"}}"#.to_vec();
        let mut out = format!(
            "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(&body);
        out
    }

    fn review_args(ledger: &Path, confirm: bool) -> LiveSmokeReviewArgs {
        LiveSmokeReviewArgs {
            ledger: ledger.to_path_buf(),
            provider: "deepseek".into(),
            account_id: "deepseek-api".into(),
            confirm_no_charge: confirm,
        }
    }

    fn latched_ledger_json() -> &'static str {
        r#"{"version":1,"routes":{"deepseek/deepseek-api":{"currency":"USD","total_spent":0.25,"cost_unknown":true,"over_limit":true,"subscription_run_dates":[]}},"records":[{"provider":"deepseek","account_id":"deepseek-api","route_mode":"api_key","model_id":"deepseek-chat","run_date":"2026-01-01","outcome":"failed","failure_kind":"server_error","input_tokens":null,"output_tokens":null,"total_tokens":null,"cost":null,"plan_quota_used":false,"aborted_at_threshold":false}]}"#
    }

    #[test]
    fn provider_quota_refusal_before_output_does_not_latch_cost_unknown() {
        let (cert_chain, key) = cert_material();
        let (addr, handle, _captured) =
            spawn_tls_server(cert_chain.clone(), key, too_many_requests_response_bytes());
        let port = addr.port();
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.json");
        let args = args_for(&ledger_path, false);
        let policy = api_key_policy();
        let value = run_live_smoke_with(
            &args,
            &policy,
            |provider| {
                adapter_for(provider)
                    .map(|adapter| adapter.with_base_url(format!("https://localhost:{port}")))
            },
            |name| (name == "IMPKEEPER_TEST_KEY").then(|| CANARY.to_string()),
            || {
                LiveHttpsTransport::with_root_certificates(cert_chain.clone(), 5_000, 1_048_576)
                    .map(|transport| Arc::new(transport) as Arc<dyn Transport>)
                    .map_err(|_| fixed_error("live_transport_unavailable"))
            },
        )
        .expect("refusal is a recorded outcome");
        handle.join().expect("server joined");
        assert_eq!(value["outcome"], "failed");
        assert_eq!(value["failure_kind"], "quota_exhausted");
        assert_eq!(value["cost"], Value::Null);
        let ledger: Value =
            serde_json::from_str(&std::fs::read_to_string(&ledger_path).expect("ledger"))
                .expect("json");
        let route = &ledger["routes"]["deepseek/deepseek-api"];
        assert_eq!(route["cost_unknown"], false);
        assert_eq!(route["total_spent"], 0.0);
        assert_eq!(ledger["records"][0]["failure_kind"], "quota_exhausted");

        // The refusal did not block the route: the next preflight is allowed.
        let plan = run_live_smoke_with(
            &args_for(&ledger_path, true),
            &policy,
            adapter_for,
            |name| (name == "IMPKEEPER_TEST_KEY").then(|| CANARY.to_string()),
            || Err(fixed_error("live_transport_unavailable")),
        )
        .expect("plan-only after refusal");
        assert_eq!(plan["ok"], true);
    }

    #[test]
    fn refusal_kind_inside_a_successful_stream_still_latches_cost_unknown() {
        let (cert_chain, key) = cert_material();
        let body =
            "data: {\"error\":{\"code\":\"insufficient_quota\",\"message\":\"mid stream\"}}\n\n";
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes();
        let (addr, handle, _captured) = spawn_tls_server(cert_chain.clone(), key, reply);
        let port = addr.port();
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.json");
        let value = run_live_smoke_with(
            &args_for(&ledger_path, false),
            &api_key_policy(),
            |provider| {
                adapter_for(provider)
                    .map(|adapter| adapter.with_base_url(format!("https://localhost:{port}")))
            },
            |name| (name == "IMPKEEPER_TEST_KEY").then(|| CANARY.to_string()),
            || {
                LiveHttpsTransport::with_root_certificates(cert_chain.clone(), 5_000, 1_048_576)
                    .map(|transport| Arc::new(transport) as Arc<dyn Transport>)
                    .map_err(|_| fixed_error("live_transport_unavailable"))
            },
        )
        .expect("failed stream is a recorded outcome");
        handle.join().expect("server joined");
        assert_eq!(value["failure_kind"], "quota_exhausted");
        let ledger: Value =
            serde_json::from_str(&std::fs::read_to_string(&ledger_path).expect("ledger"))
                .expect("json");
        assert_eq!(
            ledger["routes"]["deepseek/deepseek-api"]["cost_unknown"],
            true
        );
    }

    #[test]
    fn review_clears_only_the_cost_unknown_latch_after_confirmation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("ledger.json");
        std::fs::write(&path, latched_ledger_json()).expect("write");
        let before: Value = serde_json::from_str(latched_ledger_json()).expect("json");

        let unconfirmed = run_live_smoke_review_command(&review_args(&path, false))
            .expect_err("unconfirmed review refuses");
        assert_eq!(unconfirmed.to_string(), "live_review_confirmation_required");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            latched_ledger_json()
        );

        let value = run_live_smoke_review_command(&review_args(&path, true)).expect("review");
        assert_eq!(value["ok"], true);
        assert_eq!(value["cost_unknown_cleared"], true);
        assert_eq!(value["total_spent"], 0.25);
        assert_eq!(value["over_limit"], true);
        let after: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
        let route = "deepseek/deepseek-api";
        assert_eq!(after["routes"][route]["cost_unknown"], false);
        assert_eq!(after["routes"][route]["over_limit"], true);
        assert_eq!(after["routes"][route]["total_spent"], 0.25);
        assert_eq!(after["records"], before["records"]);

        let again = run_live_smoke_review_command(&review_args(&path, true))
            .expect_err("second review has nothing to clear");
        assert_eq!(again.to_string(), "live_review_not_needed");
    }

    #[test]
    fn review_fails_closed_without_writing() {
        let dir = tempfile::tempdir().expect("tempdir");

        let missing = dir.path().join("missing.json");
        let error = run_live_smoke_review_command(&review_args(&missing, true))
            .expect_err("missing ledger has no latch");
        assert_eq!(error.to_string(), "live_review_not_needed");
        assert!(!missing.exists());

        let invalid = dir.path().join("invalid.json");
        std::fs::write(&invalid, "{\"version\":1,\"routes\":{},\"unknown\":1}").expect("write");
        let error = run_live_smoke_review_command(&review_args(&invalid, true))
            .expect_err("invalid ledger fails closed");
        assert_eq!(error.to_string(), "live_ledger_invalid");
        assert_eq!(
            std::fs::read_to_string(&invalid).expect("read"),
            "{\"version\":1,\"routes\":{},\"unknown\":1}"
        );

        let path = dir.path().join("other-route.json");
        std::fs::write(&path, latched_ledger_json()).expect("write");
        let mut other = review_args(&path, true);
        other.account_id = "other-api".into();
        let error = run_live_smoke_review_command(&other).expect_err("other route is not latched");
        assert_eq!(error.to_string(), "live_review_not_needed");
        let mut bad = review_args(&path, true);
        bad.provider = "Bad/Provider".into();
        let error = run_live_smoke_review_command(&bad).expect_err("invalid route id");
        assert_eq!(error.to_string(), "live_route_invalid");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            latched_ledger_json()
        );
    }

    #[test]
    fn transport_factory_failure_fails_closed_without_run_or_ledger() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.json");
        let args = args_for(&ledger_path, false);
        let policy = api_key_policy();
        let error = run_live_smoke_with(
            &args,
            &policy,
            adapter_for,
            |name| (name == "IMPKEEPER_TEST_KEY").then(|| CANARY.to_string()),
            || Err(fixed_error("live_transport_unavailable")),
        )
        .expect_err("transport failure must refuse");
        assert_eq!(error.to_string(), "live_transport_unavailable");
        assert!(!ledger_path.exists());
    }

    #[test]
    fn plan_json_maps_plan_fields() {
        let policy = api_key_policy();
        let ledger = LiveSmokeLedger::default();
        let clock = FixedClock::new(NOW);
        let route = LiveRouteKey::new("deepseek", "deepseek-api");
        let plan =
            plan_live_smoke_run(&policy, &ledger, &route, "deepseek-chat", &clock).expect("plan");
        let value = plan_json(&plan);
        assert_eq!(value["run_date"], "2026-01-01");
        assert_eq!(value["route_mode"], "api_key");
        assert_eq!(value["route_class"], "official");
        assert_eq!(value["experimental"], false);
    }

    fn subscription_policy() -> LiveCallPolicy {
        LiveCallPolicy::from_values(
            true,
            parse_live_routes(
                r#"[{"provider":"openai","account_id":"openai-sub","mode":"subscription"},{"provider":"anthropic","account_id":"anthropic-sub","mode":"subscription"}]"#,
            )
            .expect("routes"),
        )
    }

    fn subscription_args(
        ledger: &Path,
        token_store: Option<&Path>,
        plan_only: bool,
    ) -> LiveSmokeArgs {
        LiveSmokeArgs {
            ledger: ledger.to_path_buf(),
            provider: "openai".into(),
            account_id: "openai-sub".into(),
            model: "gpt-5-codex".into(),
            model_version: "live".into(),
            credential_env: None,
            token_store: token_store.map(Path::to_path_buf),
            client_id_env: "IMPKEEPER_CLIENT_ID".into(),
            experimental_opt_in: true,
            max_output_tokens: 16,
            input_price_per_million: None,
            output_price_per_million: None,
            price_currency: None,
            plan_only,
        }
    }

    fn seed_subscription_store(path: &Path, expires_at: Option<i64>, refresh_token: Option<&str>) {
        let mut store = SubscriptionTokenStore::default();
        store
            .set(
                "openai",
                "openai-sub",
                &impkeeper_providers::subscription::SubscriptionTokens {
                    access_token: "old-access-token".into(),
                    refresh_token: refresh_token.map(str::to_string),
                    expires_at,
                    account_label: None,
                },
                true,
                NOW - 100,
            )
            .expect("set");
        store.save(path).expect("save store");
    }

    fn openai_subscription_sse() -> Vec<u8> {
        impkeeper_providers::fixture_server::sse_named_body(&[
            (
                "response.created",
                r#"{"type":"response.created","response":{"id":"resp_sub","status":"in_progress"}}"#,
            ),
            (
                "response.output_text.delta",
                r#"{"type":"response.output_text.delta","output_index":0,"delta":"ok"}"#,
            ),
            (
                "response.completed",
                r#"{"type":"response.completed","response":{"id":"resp_sub","status":"completed","usage":{"input_tokens":12,"output_tokens":1,"total_tokens":13}}}"#,
            ),
        ])
    }

    #[test]
    fn subscription_plan_requires_opt_in_store_and_token_and_writes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger = dir.path().join("ledger.json");
        let store_path = dir.path().join("subscription-tokens.json");
        let policy = subscription_policy();

        let mut args = subscription_args(&ledger, Some(&store_path), true);
        args.experimental_opt_in = false;
        let error = run_live_smoke_with_base(
            &args,
            &policy,
            |_| None,
            |_| None,
            || Err(fixed_error("transport must not be built")),
            None,
            &FixedClock::new(NOW),
        )
        .expect_err("opt-in required");
        assert_eq!(error.to_string(), "live_experimental_opt_in_required");

        let mut args = subscription_args(&ledger, None, true);
        let error = run_live_smoke_with_base(
            &args,
            &policy,
            |_| None,
            |_| None,
            || Err(fixed_error("transport must not be built")),
            None,
            &FixedClock::new(NOW),
        )
        .expect_err("store path required");
        assert_eq!(error.to_string(), "subscription_auth_missing");

        args.token_store = Some(store_path.clone());
        let error = run_live_smoke_with_base(
            &args,
            &policy,
            |_| None,
            |_| None,
            || Err(fixed_error("transport must not be built")),
            None,
            &FixedClock::new(NOW),
        )
        .expect_err("missing token entry");
        assert_eq!(error.to_string(), "subscription_auth_missing");

        let mut store = SubscriptionTokenStore::default();
        store
            .set(
                "openai",
                "openai-sub",
                &impkeeper_providers::subscription::SubscriptionTokens {
                    access_token: CANARY.into(),
                    refresh_token: None,
                    expires_at: None,
                    account_label: None,
                },
                true,
                NOW,
            )
            .expect("set");
        store.save(&store_path).expect("save");
        let transport_called = Cell::new(false);
        let value = run_live_smoke_with_base(
            &args,
            &policy,
            |_| None,
            |_| None,
            || {
                transport_called.set(true);
                Err(fixed_error("transport must not be built for --plan-only"))
            },
            None,
            &FixedClock::new(NOW),
        )
        .expect("plan");
        assert!(!transport_called.get());
        assert_eq!(value["ok"], true);
        assert_eq!(value["plan_only"], true);
        assert_eq!(value["route_mode"], "subscription");
        assert_eq!(value["route_class"], "experimental");
        assert_eq!(value["experimental"], true);
        assert_eq!(value["total"], Value::Null);
        assert_eq!(value["per_run"], Value::Null);
        assert_eq!(value["abort_thresholds"], Value::Null);
        assert!(!ledger.exists());
        assert!(!value.to_string().contains(CANARY));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&store_path, std::fs::Permissions::from_mode(0o644))
                .expect("chmod");
            let error = run_live_smoke_with_base(
                &args,
                &policy,
                |_| None,
                |_| None,
                || Err(fixed_error("transport must not be built")),
                None,
                &FixedClock::new(NOW),
            )
            .expect_err("insecure store refused");
            assert_eq!(error.to_string(), "subscription_token_store_insecure");
        }
    }

    #[test]
    fn subscription_run_refreshes_expiring_token_and_records_plan_quota_use() {
        use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
        use impkeeper_providers::transport::FixtureHttpTransport;

        let server = FixtureServer::start(vec![
            FixtureResponse::json(
                200,
                &json!({
                    "access_token": format!("{CANARY}-new-access"),
                    "refresh_token": "new-refresh-token",
                    "expires_in": 3600,
                    "token_type": "Bearer"
                }),
            ),
            FixtureResponse::sse(openai_subscription_sse()),
        ]);
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.json");
        let store_path = dir.path().join("subscription-tokens.json");
        seed_subscription_store(&store_path, Some(NOW - 10), Some("old-refresh-token"));
        let policy = subscription_policy();
        let args = subscription_args(&ledger_path, Some(&store_path), false);
        let base = format!("http://127.0.0.1:{}", server.port());
        let value = run_live_smoke_with_base(
            &args,
            &policy,
            |_| None,
            |name| (name == "IMPKEEPER_CLIENT_ID").then(|| "client-1".to_string()),
            || Ok(Arc::new(FixtureHttpTransport::new(2_000)) as Arc<dyn Transport>),
            Some(base),
            &FixedClock::new(NOW),
        )
        .expect("subscription run");

        assert_eq!(value["ok"], true);
        assert_eq!(value["plan_only"], false);
        assert_eq!(value["provider"], "openai");
        assert_eq!(value["route_mode"], "subscription");
        assert_eq!(value["route_class"], "experimental");
        assert_eq!(value["experimental"], true);
        assert_eq!(value["outcome"], "completed");
        assert_eq!(value["plan_quota_used"], true);
        assert_eq!(value["cost"], Value::Null);
        assert_eq!(value["paid_fallback_authorized"], false);
        assert_eq!(value["run_date"], "2026-01-01");
        assert_eq!(value["input_tokens"], 12);
        assert_eq!(value["output_tokens"], 1);
        assert!(!value.to_string().contains(CANARY));

        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].path, "/oauth/token");
        let refresh_form = String::from_utf8_lossy(&requests[0].body).to_string();
        assert!(refresh_form.contains("grant_type=refresh_token"));
        assert!(refresh_form.contains("refresh_token=old-refresh-token"));
        assert!(refresh_form.contains("client_id=client-1"));
        assert_eq!(requests[1].path, "/responses");
        assert_eq!(
            requests[1].header("authorization"),
            Some(format!("Bearer {CANARY}-new-access").as_str())
        );
        assert_eq!(requests[1].header("originator"), Some("synapbench"));
        assert!(String::from_utf8_lossy(&requests[1].body).contains(LIVE_SMOKE_PROMPT));

        let ledger_text = std::fs::read_to_string(&ledger_path).expect("ledger file");
        assert!(!ledger_text.contains(CANARY));
        let ledger: Value = serde_json::from_str(&ledger_text).expect("ledger json");
        assert_eq!(
            ledger["routes"]["openai/openai-sub"]["subscription_run_dates"],
            json!(["2026-01-01"])
        );
        assert_eq!(
            ledger["routes"]["openai/openai-sub"]["currency"],
            Value::Null
        );
        assert_eq!(ledger["routes"]["openai/openai-sub"]["total_spent"], 0.0);
        assert_eq!(ledger["records"][0]["route_mode"], "subscription");
        assert_eq!(ledger["records"][0]["plan_quota_used"], true);
        assert_eq!(ledger["records"][0]["cost"], Value::Null);

        // Fill the recorded UTC date up to the daily cap (10 runs): the next
        // run on the same day is refused before any request or write.
        let mut capped = ledger.clone();
        if let Some(dates) =
            capped["routes"]["openai/openai-sub"]["subscription_run_dates"].as_array_mut()
        {
            while dates.len() < impkeeper_providers::live_smoke::subscription_daily_cap() as usize {
                dates.push(json!("2026-01-01"));
            }
        }
        std::fs::write(
            &ledger_path,
            serde_json::to_string(&capped).expect("ledger json"),
        )
        .expect("write capped ledger");

        let reloaded = SubscriptionTokenStore::load(&store_path).expect("reload store");
        let tokens = reloaded.tokens_for("openai", "openai-sub").expect("tokens");
        assert_eq!(tokens.access_token, format!("{CANARY}-new-access"));
        assert_eq!(tokens.refresh_token.as_deref(), Some("new-refresh-token"));
        assert_eq!(tokens.expires_at, Some(NOW + 3600));
        let entry = reloaded.routes.get("openai/openai-sub").expect("entry");
        assert!(entry.experimental_opt_in);
        assert_eq!(entry.recorded_at, NOW);

        // The second run on the same UTC day is refused by the daily cap and
        // performs no further request or write.
        let server_requests = server.request_count();
        let error = run_live_smoke_with_base(
            &args,
            &policy,
            |_| None,
            |name| (name == "IMPKEEPER_CLIENT_ID").then(|| "client-1".to_string()),
            || Ok(Arc::new(FixtureHttpTransport::new(2_000)) as Arc<dyn Transport>),
            Some(format!("http://127.0.0.1:{}", server.port())),
            &FixedClock::new(NOW),
        )
        .expect_err("daily cap");
        assert_eq!(error.to_string(), "live_subscription_daily_cap");
        assert_eq!(server.request_count(), server_requests);
    }

    #[test]
    fn subscription_refresh_rejection_is_revoked_and_writes_nothing() {
        use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
        use impkeeper_providers::transport::FixtureHttpTransport;

        let server = FixtureServer::start(vec![FixtureResponse::json(
            400,
            &json!({"error": "invalid_grant"}),
        )]);
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.json");
        let store_path = dir.path().join("subscription-tokens.json");
        seed_subscription_store(&store_path, Some(NOW - 10), Some("old-refresh-token"));
        let before = std::fs::read(&store_path).expect("store before");
        let policy = subscription_policy();
        let args = subscription_args(&ledger_path, Some(&store_path), false);
        let error = run_live_smoke_with_base(
            &args,
            &policy,
            |_| None,
            |name| (name == "IMPKEEPER_CLIENT_ID").then(|| "client-1".to_string()),
            || Ok(Arc::new(FixtureHttpTransport::new(2_000)) as Arc<dyn Transport>),
            Some(format!("http://127.0.0.1:{}", server.port())),
            &FixedClock::new(NOW),
        )
        .expect_err("refresh rejected");
        assert_eq!(error.to_string(), "subscription_auth_revoked");
        assert!(!ledger_path.exists());
        assert_eq!(std::fs::read(&store_path).expect("store after"), before);
    }

    #[test]
    fn subscription_refresh_without_rotation_keeps_refresh_token() {
        use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
        use impkeeper_providers::transport::FixtureHttpTransport;

        let server = FixtureServer::start(vec![
            FixtureResponse::json(
                200,
                &json!({"access_token": "fresh-access-token", "expires_in": 3600}),
            ),
            FixtureResponse::sse(openai_subscription_sse()),
        ]);
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.json");
        let store_path = dir.path().join("subscription-tokens.json");
        seed_subscription_store(&store_path, Some(NOW - 10), Some("old-refresh-token"));
        let policy = subscription_policy();
        let args = subscription_args(&ledger_path, Some(&store_path), false);
        let value = run_live_smoke_with_base(
            &args,
            &policy,
            |_| None,
            |_| None,
            || Ok(Arc::new(FixtureHttpTransport::new(2_000)) as Arc<dyn Transport>),
            Some(format!("http://127.0.0.1:{}", server.port())),
            &FixedClock::new(NOW),
        )
        .expect("refreshed run");
        assert_eq!(value["ok"], true);
        let refresh_form = String::from_utf8_lossy(&server.requests()[0].body).to_string();
        assert!(
            refresh_form.contains("client_id=app_EMoamEEZ73f0CkXaXp7hrann"),
            "refresh uses the embedded public Codex client id when no override is set: {refresh_form}"
        );
        let reloaded = SubscriptionTokenStore::load(&store_path).expect("reload store");
        let tokens = reloaded.tokens_for("openai", "openai-sub").expect("tokens");
        assert_eq!(tokens.access_token, "fresh-access-token");
        assert_eq!(tokens.refresh_token.as_deref(), Some("old-refresh-token"));
    }

    fn gemini_subscription_policy() -> LiveCallPolicy {
        LiveCallPolicy::from_values(
            true,
            parse_live_routes(
                r#"[{"provider":"gemini","account_id":"gemini-sub","mode":"subscription"}]"#,
            )
            .expect("routes"),
        )
    }

    fn gemini_subscription_args(
        ledger: &Path,
        token_store: Option<&Path>,
        plan_only: bool,
    ) -> LiveSmokeArgs {
        LiveSmokeArgs {
            ledger: ledger.to_path_buf(),
            provider: "gemini".into(),
            account_id: "gemini-sub".into(),
            model: "gemini-2.5-flash".into(),
            model_version: "live".into(),
            credential_env: None,
            token_store: token_store.map(Path::to_path_buf),
            client_id_env: "IMPKEEPER_CLIENT_ID".into(),
            experimental_opt_in: true,
            max_output_tokens: 16,
            input_price_per_million: None,
            output_price_per_million: None,
            price_currency: None,
            plan_only,
        }
    }

    fn seed_gemini_store(path: &Path, access_token: &str) {
        let mut store = SubscriptionTokenStore::default();
        store
            .set(
                "gemini",
                "gemini-sub",
                &impkeeper_providers::subscription::SubscriptionTokens {
                    access_token: access_token.into(),
                    refresh_token: Some("gemini-refresh-token".into()),
                    expires_at: Some(NOW + 3600),
                    account_label: None,
                },
                true,
                NOW - 100,
            )
            .expect("set");
        store.save(path).expect("save store");
    }

    fn gemini_cloudcode_sse() -> Vec<u8> {
        [
            r#"data: {"response":{"responseId":"resp-cloud-1","candidates":[{"content":{"parts":[{"text":"ok"}],"role":"model"}}]}}"#,
            "",
            r#"data: {"response":{"responseId":"resp-cloud-1","candidates":[{"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":1,"totalTokenCount":13}}}"#,
            "",
        ]
        .join("\n")
        .into_bytes()
    }

    #[test]
    fn gemini_plan_only_makes_no_discovery_or_provider_call() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger = dir.path().join("ledger.json");
        let store_path = dir.path().join("subscription-tokens.json");
        seed_gemini_store(&store_path, CANARY);
        let policy = gemini_subscription_policy();
        let args = gemini_subscription_args(&ledger, Some(&store_path), true);
        let transport_called = Cell::new(false);
        let value = run_live_smoke_with_base(
            &args,
            &policy,
            |_| None,
            |_| None,
            || {
                transport_called.set(true);
                Err(fixed_error("transport must not be built for --plan-only"))
            },
            Some("http://127.0.0.1:1".into()),
            &FixedClock::new(NOW),
        )
        .expect("plan");
        assert!(!transport_called.get());
        assert_eq!(value["ok"], true);
        assert_eq!(value["plan_only"], true);
        assert_eq!(value["provider"], "gemini");
        assert_eq!(value["route_mode"], "subscription");
        assert_eq!(value["route_class"], "experimental");
        assert_eq!(value["total"], Value::Null);
        assert!(!ledger.exists());
        assert!(!value.to_string().contains(CANARY));
    }

    #[test]
    fn gemini_subscription_run_discovers_project_and_records_plan_quota_use() {
        use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
        use impkeeper_providers::transport::FixtureHttpTransport;

        let server = FixtureServer::start(vec![
            FixtureResponse::json(
                200,
                &json!({"cloudaicompanionProject": "fixture-cloud-project"}),
            ),
            FixtureResponse::sse(gemini_cloudcode_sse()),
        ]);
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.json");
        let store_path = dir.path().join("subscription-tokens.json");
        seed_gemini_store(&store_path, CANARY);
        let policy = gemini_subscription_policy();
        let args = gemini_subscription_args(&ledger_path, Some(&store_path), false);
        let value = run_live_smoke_with_base(
            &args,
            &policy,
            |_| None,
            |_| None,
            || Ok(Arc::new(FixtureHttpTransport::new(2_000)) as Arc<dyn Transport>),
            Some(server.base_url()),
            &FixedClock::new(NOW),
        )
        .expect("gemini run");

        assert_eq!(value["ok"], true);
        assert_eq!(value["plan_only"], false);
        assert_eq!(value["provider"], "gemini");
        assert_eq!(value["route_mode"], "subscription");
        assert_eq!(value["route_class"], "experimental");
        assert_eq!(value["experimental"], true);
        assert_eq!(value["outcome"], "completed");
        assert_eq!(value["plan_quota_used"], true);
        assert_eq!(value["cost"], Value::Null);
        assert_eq!(value["paid_fallback_authorized"], false);
        assert_eq!(value["run_date"], "2026-01-01");
        assert_eq!(value["input_tokens"], 12);
        assert_eq!(value["output_tokens"], 1);
        assert!(!value.to_string().contains(CANARY));

        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].path, "/v1internal:loadCodeAssist");
        assert_eq!(
            requests[0].header("authorization"),
            Some(format!("Bearer {CANARY}").as_str())
        );
        assert_eq!(
            requests[0].header("user-agent"),
            Some("antigravity/cli/1.5.18")
        );
        let discovery: Value = requests[0].body_json().expect("discovery json");
        assert_eq!(discovery["metadata"]["ideType"], "ANTIGRAVITY");
        assert_eq!(
            requests[1].path,
            "/v1internal:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            requests[1].header("authorization"),
            Some(format!("Bearer {CANARY}").as_str())
        );
        assert_eq!(
            requests[1].header("user-agent"),
            Some("antigravity/cli/1.5.18")
        );
        assert_eq!(requests[1].header("accept"), Some("text/event-stream"));
        assert_eq!(requests[1].header("x-goog-api-client"), None);
        assert_eq!(requests[1].header("client-metadata"), None);
        let envelope: Value = requests[1].body_json().expect("envelope json");
        assert_eq!(envelope["project"], "fixture-cloud-project");
        assert_eq!(envelope["model"], "gemini-2.5-flash");
        assert_eq!(envelope["requestType"], "agent");
        assert_eq!(envelope["userAgent"], "antigravity");
        assert!(
            envelope["requestId"]
                .as_str()
                .is_some_and(|value| !value.is_empty() && value.len() <= 96)
        );
        assert_eq!(
            envelope["request"]["contents"][0]["parts"][0]["text"],
            LIVE_SMOKE_PROMPT
        );
        assert_eq!(
            envelope["request"]["generationConfig"]["maxOutputTokens"],
            16
        );

        let ledger_text = std::fs::read_to_string(&ledger_path).expect("ledger file");
        assert!(!ledger_text.contains(CANARY));
        let ledger: Value = serde_json::from_str(&ledger_text).expect("ledger json");
        assert_eq!(
            ledger["routes"]["gemini/gemini-sub"]["subscription_run_dates"],
            json!(["2026-01-01"])
        );
        assert_eq!(
            ledger["routes"]["gemini/gemini-sub"]["currency"],
            Value::Null
        );
        assert_eq!(ledger["records"][0]["route_mode"], "subscription");
        assert_eq!(ledger["records"][0]["plan_quota_used"], true);
        assert_eq!(ledger["records"][0]["cost"], Value::Null);

        // Fill the recorded UTC date up to the daily cap (10 runs): the next
        // run on the same day is refused before any discovery or request.
        let mut capped = ledger.clone();
        if let Some(dates) =
            capped["routes"]["gemini/gemini-sub"]["subscription_run_dates"].as_array_mut()
        {
            while dates.len() < impkeeper_providers::live_smoke::subscription_daily_cap() as usize {
                dates.push(json!("2026-01-01"));
            }
        }
        std::fs::write(
            &ledger_path,
            serde_json::to_string(&capped).expect("ledger json"),
        )
        .expect("write capped ledger");
        let before = server.request_count();
        let error = run_live_smoke_with_base(
            &args,
            &policy,
            |_| None,
            |_| None,
            || Ok(Arc::new(FixtureHttpTransport::new(2_000)) as Arc<dyn Transport>),
            Some(server.base_url()),
            &FixedClock::new(NOW),
        )
        .expect_err("daily cap");
        assert_eq!(error.to_string(), "live_subscription_daily_cap");
        assert_eq!(server.request_count(), before);
    }

    #[test]
    fn gemini_discovery_refusals_write_nothing() {
        use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
        use impkeeper_providers::transport::{FixtureHttpTransport, TransportError};

        struct FailingTransport;
        impl Transport for FailingTransport {
            fn send(
                &self,
                _request: &impkeeper_providers::transport::HttpRequest,
            ) -> Result<impkeeper_providers::transport::HttpResponse, TransportError> {
                Err(TransportError::Io("fixture refused".into()))
            }
        }

        let cases: Vec<(Option<(u16, Value)>, &'static str)> = vec![
            (
                Some((401, json!({"error": "unauthorized"}))),
                "subscription_auth_revoked",
            ),
            (
                Some((403, json!({"error": "blocked"}))),
                "subscription_route_unavailable",
            ),
            (
                Some((404, json!({"error": "not found"}))),
                "subscription_route_unavailable",
            ),
            (
                Some((429, json!({"error": "resource exhausted"}))),
                "subscription_route_unavailable",
            ),
            (
                Some((500, json!({"error": "internal"}))),
                "subscription_route_unavailable",
            ),
            (
                Some((200, json!({"cloudaicompanionProject": ""}))),
                "subscription_project_unavailable",
            ),
            (
                Some((200, json!({"tier": "free"}))),
                "subscription_project_unavailable",
            ),
            (
                Some((200, json!({"cloudaicompanionProject": 42}))),
                "subscription_project_unavailable",
            ),
            (None, "subscription_transport_error"),
        ];
        for (response, label) in cases {
            let dir = tempfile::tempdir().expect("tempdir");
            let ledger_path = dir.path().join("ledger.json");
            let store_path = dir.path().join("subscription-tokens.json");
            seed_gemini_store(&store_path, CANARY);
            let before = std::fs::read(&store_path).expect("store before");
            let policy = gemini_subscription_policy();
            let args = gemini_subscription_args(&ledger_path, Some(&store_path), false);
            let error = match response {
                Some((status, body)) => {
                    let server = FixtureServer::start(vec![FixtureResponse::json(status, &body)]);
                    run_live_smoke_with_base(
                        &args,
                        &policy,
                        |_| None,
                        |_| None,
                        || Ok(Arc::new(FixtureHttpTransport::new(2_000)) as Arc<dyn Transport>),
                        Some(server.base_url()),
                        &FixedClock::new(NOW),
                    )
                    .expect_err("discovery refusal")
                }
                None => run_live_smoke_with_base(
                    &args,
                    &policy,
                    |_| None,
                    |_| None,
                    || Ok(Arc::new(FailingTransport) as Arc<dyn Transport>),
                    Some("http://127.0.0.1:1".into()),
                    &FixedClock::new(NOW),
                )
                .expect_err("discovery transport error"),
            };
            assert_eq!(error.to_string(), label);
            assert!(!ledger_path.exists(), "no ledger write on {label}");
            assert_eq!(std::fs::read(&store_path).expect("store after"), before);
        }

        // A malformed discovery JSON body is refused as an invalid OAuth-style
        // response and also writes nothing.
        let server = FixtureServer::start(vec![FixtureResponse {
            status: 200,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: b"not json".to_vec(),
            delay_ms: 0,
            chunks: Vec::new(),
        }]);
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.json");
        let store_path = dir.path().join("subscription-tokens.json");
        seed_gemini_store(&store_path, CANARY);
        let args = gemini_subscription_args(&ledger_path, Some(&store_path), false);
        let error = run_live_smoke_with_base(
            &args,
            &gemini_subscription_policy(),
            |_| None,
            |_| None,
            || Ok(Arc::new(FixtureHttpTransport::new(2_000)) as Arc<dyn Transport>),
            Some(server.base_url()),
            &FixedClock::new(NOW),
        )
        .expect_err("malformed discovery");
        assert_eq!(error.to_string(), "subscription_oauth_invalid");
        assert!(!ledger_path.exists());
    }

    #[test]
    fn gemini_refreshes_expiring_token_once_before_discovery() {
        use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
        use impkeeper_providers::transport::FixtureHttpTransport;

        let server = FixtureServer::start(vec![
            FixtureResponse::json(
                200,
                &json!({
                    "access_token": format!("{CANARY}-new-access"),
                    "refresh_token": "new-gemini-refresh",
                    "expires_in": 3600,
                    "token_type": "Bearer"
                }),
            ),
            FixtureResponse::json(
                200,
                &json!({"cloudaicompanionProject": "fixture-cloud-project"}),
            ),
            FixtureResponse::sse(gemini_cloudcode_sse()),
        ]);
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.json");
        let store_path = dir.path().join("subscription-tokens.json");
        let mut store = SubscriptionTokenStore::default();
        store
            .set(
                "gemini",
                "gemini-sub",
                &impkeeper_providers::subscription::SubscriptionTokens {
                    access_token: "old-gemini-access".into(),
                    refresh_token: Some("old-gemini-refresh".into()),
                    expires_at: Some(NOW - 10),
                    account_label: None,
                },
                true,
                NOW - 100,
            )
            .expect("set");
        store.save(&store_path).expect("save store");
        let policy = gemini_subscription_policy();
        let args = gemini_subscription_args(&ledger_path, Some(&store_path), false);
        let value = run_live_smoke_with_base(
            &args,
            &policy,
            |_| None,
            |name| (name == "IMPKEEPER_CLIENT_ID").then(|| "client-1".to_string()),
            || Ok(Arc::new(FixtureHttpTransport::new(2_000)) as Arc<dyn Transport>),
            Some(server.base_url()),
            &FixedClock::new(NOW),
        )
        .expect("refreshed gemini run");

        assert_eq!(value["ok"], true);
        assert_eq!(value["plan_quota_used"], true);
        assert!(!value.to_string().contains(CANARY));

        let requests = server.requests();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0].path, "/token");
        let form = String::from_utf8_lossy(&requests[0].body).to_string();
        assert!(form.contains("grant_type=refresh_token"));
        assert!(form.contains("refresh_token=old-gemini-refresh"));
        assert!(form.contains("client_id=client-1"));
        assert_eq!(requests[1].path, "/v1internal:loadCodeAssist");
        assert_eq!(
            requests[1].header("authorization"),
            Some(format!("Bearer {CANARY}-new-access").as_str())
        );
        assert_eq!(
            requests[2].path,
            "/v1internal:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            requests[2].header("authorization"),
            Some(format!("Bearer {CANARY}-new-access").as_str())
        );

        let reloaded = SubscriptionTokenStore::load(&store_path).expect("reload store");
        let tokens = reloaded.tokens_for("gemini", "gemini-sub").expect("tokens");
        assert_eq!(tokens.access_token, format!("{CANARY}-new-access"));
        assert_eq!(tokens.refresh_token.as_deref(), Some("new-gemini-refresh"));
        assert_eq!(tokens.expires_at, Some(NOW + 3600));
    }
}
