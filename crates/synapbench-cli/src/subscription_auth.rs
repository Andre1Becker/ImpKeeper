use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use clap::Args;
use serde_json::{Map, Value, json};

use synapbench_core::clock::{Clock, SystemClock};
use synapbench_core::live::valid_route_id;
use synapbench_providers::live_transport::LiveHttpsTransport;
use synapbench_providers::subscription::{
    DeviceCode, DevicePollOutcome, SubscriptionEndpoints, SubscriptionRoute,
    SubscriptionTokenStore, SubscriptionTokens, device_code_request, device_poll_request,
    parse_device_code_response, parse_device_poll_response, parse_token_response,
    token_exchange_request,
};
use synapbench_providers::transport::Transport;

/// Explicit local authentication command for the experimental subscription
/// routes (ADR 0009, Round 20 Q265): OpenAI Codex device-code login or
/// Anthropic Claude Code setup-token import into the local token store.
#[derive(Debug, Args)]
pub struct SubscriptionAuthArgs {
    /// Subscription provider id (`openai` or `anthropic`).
    #[arg(long)]
    pub provider: String,
    /// Account id of the route rule in SYNAPBENCH_LIVE_ROUTES.
    #[arg(long)]
    pub account_id: String,
    /// Local token store outside the tracked tree (created with mode 0600).
    #[arg(long)]
    pub token_store: PathBuf,
    /// Name of the environment variable holding the OAuth client id (OpenAI device flow).
    #[arg(long, default_value = "SYNAPBENCH_SUBSCRIPTION_CLIENT_ID")]
    pub client_id_env: String,
    /// Name of the environment variable holding the Anthropic Claude Code setup token
    /// (never the token value on argv).
    #[arg(long)]
    pub token_env: Option<String>,
    /// Maximum device-code poll attempts (OpenAI device flow).
    #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u32).range(1..=180))]
    pub poll_attempts: u32,
    /// Device-code poll interval in seconds for this invocation (overrides the server hint).
    #[arg(long, value_parser = clap::value_parser!(u64).range(3..=60))]
    pub poll_interval_secs: Option<u64>,
}

fn fixed_error(label: &'static str) -> Box<dyn Error> {
    label.into()
}

fn auth_json(
    args: &SubscriptionAuthArgs,
    route: SubscriptionRoute,
    tokens: &SubscriptionTokens,
) -> Value {
    let mut out = Map::new();
    out.insert("ok".into(), json!(true));
    out.insert("provider".into(), json!(route.provider()));
    out.insert("account_id".into(), json!(args.account_id));
    out.insert("route_class".into(), json!("experimental"));
    out.insert("experimental".into(), json!(true));
    out.insert(
        "experimental_notice".into(),
        json!(route.experimental_notice()),
    );
    out.insert("permission_status".into(), json!(route.permission_status()));
    out.insert("access_token_present".into(), json!(true));
    out.insert(
        "refresh_token_present".into(),
        json!(tokens.refresh_token.is_some()),
    );
    out.insert("expires_at".into(), json!(tokens.expires_at));
    Value::Object(out)
}

/// Real command entry: native-root HTTPS transport, process environment and a
/// real sleep between device-code polls; the user code and verification URL
/// are printed to stderr (never a token value).
pub fn run_subscription_auth_command(args: &SubscriptionAuthArgs) -> Result<Value, Box<dyn Error>> {
    let route = SubscriptionRoute::for_provider(&args.provider)
        .ok_or_else(|| fixed_error("live_subscription_route_unavailable"))?;
    let transport: Arc<dyn Transport> =
        match LiveHttpsTransport::from_native_roots(crate::live_smoke::LIVE_SMOKE_TIMEOUT_MS) {
            Ok(transport) => Arc::new(transport),
            Err(_) => return Err(fixed_error("live_transport_unavailable")),
        };
    let now = SystemClock.now_unix_seconds();
    let env_lookup = |name: &str| std::env::var(name).ok();
    let mut sleep = |seconds: u64| std::thread::sleep(Duration::from_secs(seconds));
    let mut on_device_code = |device: &DeviceCode, endpoints: &SubscriptionEndpoints| {
        eprintln!(
            "Open this URL in your browser: {}/codex/device",
            endpoints.issuer
        );
        eprintln!("Enter this code: {}", device.user_code);
        eprintln!("Waiting for sign-in...");
    };
    run_subscription_auth_with(
        args,
        route,
        None,
        &env_lookup,
        transport,
        &mut sleep,
        now,
        &mut on_device_code,
    )
}

/// Testable seam: endpoint override, environment lookup, transport, sleep and
/// clock are injected so the full flow (and its refusals) runs over loopback
/// fixtures with no real credential or provider call.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_subscription_auth_with(
    args: &SubscriptionAuthArgs,
    route: SubscriptionRoute,
    endpoints_override: Option<SubscriptionEndpoints>,
    env_lookup: &dyn Fn(&str) -> Option<String>,
    transport: Arc<dyn Transport>,
    sleep: &mut dyn FnMut(u64),
    now: i64,
    on_device_code: &mut dyn FnMut(&DeviceCode, &SubscriptionEndpoints),
) -> Result<Value, Box<dyn Error>> {
    if !valid_route_id(route.provider()) || !valid_route_id(&args.account_id) {
        return Err(fixed_error("live_route_invalid"));
    }
    let endpoints = endpoints_override.unwrap_or_else(|| route.endpoints());
    let mut store = SubscriptionTokenStore::load(&args.token_store)
        .map_err(|error| fixed_error(error.label()))?;
    let tokens = match route {
        SubscriptionRoute::OpenAiCodex => {
            if !crate::live_smoke::valid_credential_env_name(&args.client_id_env) {
                return Err(fixed_error("subscription_client_id_invalid"));
            }
            let client_id = env_lookup(&args.client_id_env)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| fixed_error("subscription_client_id_invalid"))?;
            let request = device_code_request(&endpoints, &client_id)
                .map_err(|error| fixed_error(error.label()))?;
            let response = transport
                .send(&request)
                .map_err(|_| fixed_error("subscription_transport_error"))?;
            let device = parse_device_code_response(response.status, &response.body)
                .map_err(|error| fixed_error(error.label()))?;
            on_device_code(&device, &endpoints);
            let interval = args.poll_interval_secs.unwrap_or(device.interval_secs);
            let mut authorized = None;
            for _ in 0..args.poll_attempts {
                sleep(interval);
                let poll =
                    device_poll_request(&endpoints, &device.device_auth_id, &device.user_code)
                        .map_err(|error| fixed_error(error.label()))?;
                let response = transport
                    .send(&poll)
                    .map_err(|_| fixed_error("subscription_transport_error"))?;
                match parse_device_poll_response(response.status, &response.body)
                    .map_err(|error| fixed_error(error.label()))?
                {
                    DevicePollOutcome::Pending => continue,
                    DevicePollOutcome::Authorized {
                        authorization_code,
                        code_verifier,
                    } => {
                        authorized = Some((authorization_code, code_verifier));
                        break;
                    }
                }
            }
            let Some((authorization_code, code_verifier)) = authorized else {
                return Err(fixed_error("subscription_oauth_invalid"));
            };
            let exchange =
                token_exchange_request(&endpoints, &client_id, &authorization_code, &code_verifier)
                    .map_err(|error| fixed_error(error.label()))?;
            let response = transport
                .send(&exchange)
                .map_err(|_| fixed_error("subscription_transport_error"))?;
            let tokens = parse_token_response(route, response.status, &response.body, now)
                .map_err(|error| fixed_error(error.label()))?;
            store
                .set(&args.provider, &args.account_id, &tokens, true, now)
                .map_err(|error| fixed_error(error.label()))?;
            tokens
        }
        SubscriptionRoute::AnthropicClaudeCode => {
            let token_env = args
                .token_env
                .as_deref()
                .ok_or_else(|| fixed_error("subscription_auth_missing"))?;
            if !crate::live_smoke::valid_credential_env_name(token_env) {
                return Err(fixed_error("subscription_token_invalid"));
            }
            let token = env_lookup(token_env)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| fixed_error("subscription_auth_missing"))?;
            let tokens = SubscriptionTokens {
                access_token: token,
                refresh_token: None,
                expires_at: None,
                account_label: None,
            };
            tokens
                .validate(route)
                .map_err(|error| fixed_error(error.label()))?;
            store
                .set(&args.provider, &args.account_id, &tokens, true, now)
                .map_err(|error| fixed_error(error.label()))?;
            tokens
        }
    };
    store
        .save(&args.token_store)
        .map_err(|error| fixed_error(error.label()))?;
    Ok(auth_json(args, route, &tokens))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    use synapbench_providers::fixture_server::{FixtureResponse, FixtureServer};
    use synapbench_providers::transport::FixtureHttpTransport;

    const CANARY: &str = "CANARY_SUBSCRIPTION_AUTH_WP03_8D2E";

    fn args(provider: &str, store: &std::path::Path) -> SubscriptionAuthArgs {
        SubscriptionAuthArgs {
            provider: provider.into(),
            account_id: format!("{provider}-sub"),
            token_store: store.to_path_buf(),
            client_id_env: "SYNAP_CLIENT_ID".into(),
            token_env: None,
            poll_attempts: 5,
            poll_interval_secs: None,
        }
    }

    #[test]
    fn device_flow_login_completes_over_loopback_fixture() {
        let server = FixtureServer::start(vec![
            FixtureResponse::json(
                200,
                &json!({"user_code": "ABCD-1234", "device_auth_id": "dev-1", "interval": 3}),
            ),
            FixtureResponse::json(403, &json!({"error": "pending"})),
            FixtureResponse::json(404, &json!({"error": "pending"})),
            FixtureResponse::json(
                200,
                &json!({"authorization_code": "ac-1", "code_verifier": "cv-1"}),
            ),
            FixtureResponse::json(
                200,
                &json!({
                    "access_token": format!("{CANARY}-access"),
                    "refresh_token": format!("{CANARY}-refresh"),
                    "expires_in": 3600,
                    "token_type": "Bearer"
                }),
            ),
        ]);
        let dir = tempfile::tempdir().expect("tempdir");
        let store = dir.path().join("nested").join("subscription-tokens.json");
        let args = args("openai", &store);
        let route = SubscriptionRoute::OpenAiCodex;
        let endpoints = route.endpoints_at(&server.base_url());
        let transport: Arc<dyn Transport> = Arc::new(FixtureHttpTransport::new(2_000));
        let mut sleeps = Vec::new();
        let mut sleep = |seconds: u64| sleeps.push(seconds);
        let mut shown: Vec<(String, String)> = Vec::new();
        let mut on_device = |device: &DeviceCode, endpoints: &SubscriptionEndpoints| {
            shown.push((device.user_code.clone(), endpoints.issuer.clone()));
        };
        let now = 1_767_225_600;
        let value = run_subscription_auth_with(
            &args,
            route,
            Some(endpoints),
            &|name| (name == "SYNAP_CLIENT_ID").then(|| "client-1".to_string()),
            transport,
            &mut sleep,
            now,
            &mut on_device,
        )
        .expect("login");

        assert_eq!(value["ok"], true);
        assert_eq!(value["provider"], "openai");
        assert_eq!(value["route_class"], "experimental");
        assert_eq!(value["experimental"], true);
        assert_eq!(value["access_token_present"], true);
        assert_eq!(value["refresh_token_present"], true);
        assert_eq!(value["expires_at"], now + 3600);
        assert!(!value.to_string().contains(CANARY));
        assert_eq!(sleeps, vec![3, 3, 3]);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].0, "ABCD-1234");

        let requests = server.requests();
        assert_eq!(requests.len(), 5);
        assert_eq!(requests[0].path, "/api/accounts/deviceauth/usercode");
        assert_eq!(requests[1].path, "/api/accounts/deviceauth/token");
        assert_eq!(requests[4].path, "/oauth/token");
        let form = String::from_utf8_lossy(&requests[4].body).to_string();
        assert!(form.contains("grant_type=authorization_code"));
        assert!(form.contains("code=ac-1"));
        assert!(form.contains("code_verifier=cv-1"));
        assert!(form.contains("client_id=client-1"));

        let loaded = SubscriptionTokenStore::load(&store).expect("load store");
        let tokens = loaded.tokens_for("openai", "openai-sub").expect("tokens");
        assert_eq!(tokens.access_token, format!("{CANARY}-access"));
        assert_eq!(tokens.expires_at, Some(now + 3600));
        assert!(loaded.routes["openai/openai-sub"].experimental_opt_in);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&store)
                .expect("meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn device_flow_times_out_after_poll_attempts_without_writing() {
        let server = FixtureServer::start(vec![
            FixtureResponse::json(
                200,
                &json!({"user_code": "ABCD-1234", "device_auth_id": "dev-1"}),
            ),
            FixtureResponse::json(403, &json!({"error": "pending"})),
            FixtureResponse::json(403, &json!({"error": "pending"})),
        ]);
        let dir = tempfile::tempdir().expect("tempdir");
        let store = dir.path().join("subscription-tokens.json");
        let mut args = args("openai", &store);
        args.poll_attempts = 2;
        let route = SubscriptionRoute::OpenAiCodex;
        let endpoints = route.endpoints_at(&server.base_url());
        let transport: Arc<dyn Transport> = Arc::new(FixtureHttpTransport::new(2_000));
        let polls = Cell::new(0u32);
        let mut sleep = |_seconds: u64| polls.set(polls.get() + 1);
        let mut on_device = |_device: &DeviceCode, _endpoints: &SubscriptionEndpoints| {};
        let error = run_subscription_auth_with(
            &args,
            route,
            Some(endpoints),
            &|name| (name == "SYNAP_CLIENT_ID").then(|| "client-1".to_string()),
            transport,
            &mut sleep,
            1_767_225_600,
            &mut on_device,
        )
        .expect_err("poll timeout");
        assert_eq!(error.to_string(), "subscription_oauth_invalid");
        assert_eq!(polls.get(), 2);
        assert!(!store.exists());
    }

    #[test]
    fn anthropic_import_validates_token_shape_and_refuses_api_keys() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = dir.path().join("subscription-tokens.json");
        let mut args = args("anthropic", &store);
        args.token_env = Some("CLAUDE_CODE_OAUTH_TOKEN".into());
        let route = SubscriptionRoute::AnthropicClaudeCode;
        let transport: Arc<dyn Transport> = Arc::new(FixtureHttpTransport::new(2_000));
        let mut sleep = |_seconds: u64| {};
        let mut on_device = |_device: &DeviceCode, _endpoints: &SubscriptionEndpoints| {};

        let error = run_subscription_auth_with(
            &args,
            route,
            None,
            &|name| (name == "CLAUDE_CODE_OAUTH_TOKEN").then(|| "sk-ant-api03-key".to_string()),
            Arc::clone(&transport),
            &mut sleep,
            1_767_225_600,
            &mut on_device,
        )
        .expect_err("api key refused on oauth route");
        assert_eq!(error.to_string(), "subscription_token_invalid");
        assert!(!store.exists());

        let value = run_subscription_auth_with(
            &args,
            route,
            None,
            &|name| (name == "CLAUDE_CODE_OAUTH_TOKEN").then(|| format!("sk-ant-oat01-{CANARY}")),
            transport,
            &mut sleep,
            1_767_225_600,
            &mut on_device,
        )
        .expect("import");
        assert_eq!(value["ok"], true);
        assert_eq!(value["provider"], "anthropic");
        assert_eq!(value["refresh_token_present"], false);
        assert_eq!(value["expires_at"], Value::Null);
        assert!(!value.to_string().contains(CANARY));
        let loaded = SubscriptionTokenStore::load(&store).expect("load store");
        let tokens = loaded
            .tokens_for("anthropic", "anthropic-sub")
            .expect("tokens");
        assert_eq!(tokens.access_token, format!("sk-ant-oat01-{CANARY}"));
    }
}
