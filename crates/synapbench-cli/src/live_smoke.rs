use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::Args;
use serde_json::{Map, Value, json};

use synapbench_core::clock::{Clock, SystemClock};
use synapbench_core::live::{
    LiveCallPolicy, LiveRouteKey, RouteBillingMode, valid_billing_currency, valid_live_model_id,
    valid_route_id,
};
use synapbench_providers::adapters::ProviderAdapter;
use synapbench_providers::capability::{
    ModelCapabilities, ProjectConstraints, ProviderRuntimeGate,
};
use synapbench_providers::client::{
    CallContext, CredentialState, ProviderClient, StaticCredentialSource,
};
use synapbench_providers::contract::{
    Message, Modality, ProviderKind, ProviderRequest, ResponseFormat, Role,
};
use synapbench_providers::live_smoke::{
    LiveSmokeLedger, LiveSmokeOutcome, LiveSmokePlan, plan_live_smoke_run, run_live_smoke,
};
use synapbench_providers::live_transport::LiveHttpsTransport;
use synapbench_providers::transport::Transport;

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
    /// Account id of the route rule in SYNAPBENCH_LIVE_ROUTES.
    #[arg(long)]
    pub account_id: String,
    /// Model id sent to the provider.
    #[arg(long)]
    pub model: String,
    /// Recorded model version label.
    #[arg(long, default_value = "live")]
    pub model_version: String,
    /// Name of the environment variable holding the credential (never its value).
    #[arg(long)]
    pub credential_env: String,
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

fn valid_credential_env_name(name: &str) -> bool {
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
    mode: &RouteBillingMode,
) -> Result<PricingSnapshot, &'static str> {
    let RouteBillingMode::ApiKey { total, .. } = mode else {
        return Err("live_subscription_route_unavailable");
    };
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

fn plan_json(plan: &LiveSmokePlan) -> Value {
    let RouteBillingMode::ApiKey { total, per_run } = &plan.mode else {
        return json!({ "ok": false, "error": "live_subscription_route_unavailable" });
    };
    let mut out = Map::new();
    out.insert("ok".into(), json!(true));
    out.insert("plan_only".into(), json!(true));
    out.insert("provider".into(), json!(plan.route.provider));
    out.insert("account_id".into(), json!(plan.route.account_id));
    out.insert("route_mode".into(), json!(plan.mode.as_str()));
    out.insert("model_id".into(), json!(plan.model_id));
    out.insert("run_date".into(), json!(plan.run_date));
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
    out.insert("model_id".into(), json!(record.model_id));
    out.insert("run_date".into(), json!(record.run_date));
    out.insert("outcome".into(), json!(record.outcome));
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

    fn experimental_opt_in(&self, _provider: ProviderKind, _account_id: &str) -> bool {
        false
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
        messages: vec![Message {
            role: Role::User,
            content: LIVE_SMOKE_PROMPT.into(),
        }],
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
    pricing: &PricingSnapshot,
) -> ProviderClient {
    let kind = adapter.kind();
    let mut capabilities = ModelCapabilities::fixture_for(kind);
    capabilities.input_price_per_million = Some(pricing.input_price_per_million);
    capabilities.output_price_per_million = Some(pricing.output_price_per_million);
    capabilities.price_currency = Some(pricing.currency.clone());
    let gate = InvocationGate {
        provider: kind,
        account_id: args.account_id.clone(),
        model_id: args.model.clone(),
        model_version: args.model_version.clone(),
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
    credential_lookup: impl FnOnce(&str) -> Option<String>,
    transport_factory: impl FnOnce() -> Result<Arc<dyn Transport>, Box<dyn std::error::Error>>,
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
    let secret =
        read_credential_with(&args.credential_env, credential_lookup).map_err(fixed_error)?;
    if !valid_live_model_id(&args.model) || !valid_model_version(&args.model_version) {
        return Err(fixed_error("live_model_invalid"));
    }
    if !valid_route_id(provider_kind.as_str()) || !valid_route_id(&args.account_id) {
        return Err(fixed_error("live_route_invalid"));
    }
    let mut ledger =
        LiveSmokeLedger::load(&args.ledger).map_err(|error| fixed_error(error.label()))?;
    let clock = SystemClock;
    let route = LiveRouteKey::new(provider_kind.as_str(), args.account_id.as_str());
    let plan = plan_live_smoke_run(policy, &ledger, &route, &args.model, &clock)
        .map_err(|error| fixed_error(error.label()))?;
    let pricing = resolve_pricing(args, &plan.mode).map_err(fixed_error)?;
    if args.plan_only {
        return Ok(plan_json(&plan));
    }
    let adapter =
        adapter_factory(&args.provider).ok_or_else(|| fixed_error("live_provider_unsupported"))?;
    let transport = transport_factory()?;
    let client = build_client(adapter, transport, secret, args, &pricing);
    run_and_record(&client, args, policy, &mut ledger, &args.ledger, &clock)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::sync::{Arc, Mutex};
    use std::thread;

    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use synapbench_core::clock::FixedClock;
    use synapbench_core::live::parse_live_routes;

    const CANARY: &str = "CANARY_LIVE_SMOKE_COMMAND_WP03_7B21";
    const NOW: i64 = 1_767_225_600;

    fn args_for(ledger: &Path, plan_only: bool) -> LiveSmokeArgs {
        LiveSmokeArgs {
            ledger: ledger.to_path_buf(),
            provider: "deepseek".into(),
            account_id: "deepseek-api".into(),
            model: "deepseek-chat".into(),
            model_version: "live".into(),
            credential_env: "SYNAPBENCH_TEST_KEY".into(),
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
        assert!(valid_credential_env_name("SYNAPBENCH_LIVE_KEY_1"));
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
            read_credential_with("SYNAPBENCH_TEST_KEY", |_| None),
            Err("live_credential_invalid")
        );
        assert_eq!(
            read_credential_with("SYNAPBENCH_TEST_KEY", |_| Some(String::new())),
            Err("live_credential_invalid")
        );
        assert_eq!(
            read_credential_with("SYNAPBENCH_TEST_KEY", |_| Some("abc\ndef".into())),
            Err("live_credential_invalid")
        );
        assert_eq!(
            read_credential_with("SYNAPBENCH_TEST_KEY", |_| Some("has space".into())),
            Err("live_credential_invalid")
        );
        assert_eq!(
            read_credential_with("SYNAPBENCH_TEST_KEY", |_| Some("token-value_123".into()))
                .as_deref(),
            Ok("token-value_123")
        );
        assert_eq!(
            read_credential_with("SYNAPBENCH_TEST_KEY", |_| Some(
                "x".repeat(MAX_CREDENTIAL_BYTES + 1)
            )),
            Err("live_credential_invalid")
        );
        assert!(
            read_credential_with("SYNAPBENCH_TEST_KEY", |_| Some(
                "x".repeat(MAX_CREDENTIAL_BYTES)
            ))
            .is_ok()
        );
    }

    #[test]
    fn pricing_resolution_rejects_subscription_and_bad_prices() {
        let mut args = args_for(Path::new("ledger.json"), true);
        let subscription = RouteBillingMode::Subscription;
        assert_eq!(
            resolve_pricing(&args, &subscription).err(),
            Some("live_subscription_route_unavailable")
        );
        let api_key = RouteBillingMode::ApiKey {
            total: synapbench_core::live::BillingAmount {
                currency: "USD".into(),
                amount: 10.0,
            },
            per_run: synapbench_core::live::BillingAmount {
                currency: "USD".into(),
                amount: 2.0,
            },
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
            |name| (name == "SYNAPBENCH_TEST_KEY").then(|| CANARY.to_string()),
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
            |name| (name == "SYNAPBENCH_TEST_KEY").then(|| CANARY.to_string()),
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
                "input_tokens",
                "model_id",
                "ok",
                "outcome",
                "output_tokens",
                "paid_fallback_authorized",
                "plan_only",
                "plan_quota_used",
                "provider",
                "route_mode",
                "run_date",
                "total_spent",
                "total_tokens",
            ]
        );
        assert_eq!(value["ok"], true);
        assert_eq!(value["plan_only"], false);
        assert_eq!(value["outcome"], "completed");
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
            |name| (name == "SYNAPBENCH_TEST_KEY").then(|| CANARY.to_string()),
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
            |name| (name == "SYNAPBENCH_TEST_KEY").then(|| CANARY.to_string()),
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
    }
}
