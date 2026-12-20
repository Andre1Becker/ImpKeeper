use std::error::Error;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use clap::Args;
use serde_json::{Map, Value, json};

use synapbench_core::clock::{Clock, SystemClock};
use synapbench_core::ids::{RandomSource, SystemRandom};
use synapbench_core::live::valid_route_id;
use synapbench_providers::live_transport::LiveHttpsTransport;
use synapbench_providers::oauth_client_discovery::{
    ResolvedClient, default_client_config_path, resolve_client,
};
use synapbench_providers::subscription::{
    DeviceCode, DevicePollOutcome, GEMINI_ANTIGRAVITY_REDIRECT_PORT, SubscriptionEndpoints,
    SubscriptionRoute, SubscriptionTokenStore, SubscriptionTokens, authorize_url, base64url_encode,
    device_code_request, device_poll_request, google_token_exchange_request,
    parse_device_code_response, parse_device_poll_response, parse_token_response,
    pkce_code_challenge, token_exchange_request,
};
use synapbench_providers::transport::Transport;

/// Explicit local authentication command for the experimental subscription
/// routes (ADR 0009, Round 20 Q265): OpenAI Codex device-code login, Anthropic
/// Claude Code setup-token import or Gemini / Antigravity loopback PKCE login
/// into the local token store.
#[derive(Debug, Args)]
pub struct SubscriptionAuthArgs {
    /// Subscription provider id (`openai`, `anthropic` or `gemini`).
    #[arg(long)]
    pub provider: String,
    /// Account id of the route rule in SYNAPBENCH_LIVE_ROUTES.
    #[arg(long)]
    pub account_id: String,
    /// Local token store outside the tracked tree (created with mode 0600).
    #[arg(long)]
    pub token_store: PathBuf,
    /// Optional environment variable overriding the public OAuth client id
    /// (resolution chain: env override → local app source → built-in default).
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

/// Resolve the OAuth client id for a subscription route: a non-empty value of
/// the named environment variable overrides the embedded public route client
/// id; an explicitly empty or malformed override is refused.
pub(crate) fn resolve_client_id(
    route: SubscriptionRoute,
    env_name: &str,
    env_lookup: impl FnOnce(&str) -> Option<String>,
) -> Result<String, &'static str> {
    if !crate::live_smoke::valid_credential_env_name(env_name) {
        return Err("subscription_client_id_invalid");
    }
    match env_lookup(env_name) {
        Some(value)
            if value.is_empty()
                || value.len() > 256
                || value.bytes().any(|byte| !(0x21..=0x7e).contains(&byte)) =>
        {
            Err("subscription_client_id_invalid")
        }
        Some(value) => Ok(value),
        None => route
            .default_client_id()
            .map(str::to_string)
            .ok_or("subscription_client_id_unavailable"),
    }
}

/// Discovery roots: the user's home (Hermes install) plus optional extra roots
/// from `SYNAPBENCH_OAUTH_DISCOVERY_ROOTS` (colon-separated, for example a
/// TokenApp checkout).
fn discovery_roots() -> (PathBuf, Vec<PathBuf>) {
    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    let extra = std::env::var("SYNAPBENCH_OAUTH_DISCOVERY_ROOTS")
        .map(|value| {
            value
                .split(':')
                .filter(|part| !part.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default();
    (home, extra)
}

/// Resolve the public OAuth client configuration for the real process
/// environment (env override → local application sources → built-in default).
pub(crate) fn resolve_client_from_env(
    route: SubscriptionRoute,
    env_name: &str,
) -> Result<ResolvedClient, &'static str> {
    let (home, extra) = discovery_roots();
    let client_config = default_client_config_path(&home, |name| std::env::var(name).ok());
    resolve_client(
        route,
        env_name,
        |name| std::env::var(name).ok(),
        client_config.as_deref(),
        &extra,
        &home,
    )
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

/// Report the resolved public OAuth client configuration of a route without
/// any secret material (`subscription-client-id` command).
pub fn run_subscription_client_id_command(provider: &str) -> Result<Value, Box<dyn Error>> {
    let route = SubscriptionRoute::for_provider(provider)
        .ok_or_else(|| fixed_error("live_subscription_route_unavailable"))?;
    let resolved =
        resolve_client_from_env(route, "SYNAPBENCH_SUBSCRIPTION_CLIENT_ID").map_err(fixed_error)?;
    Ok(json!({
        "ok": true,
        "provider": route.provider(),
        "route_class": "experimental",
        "experimental": true,
        "client_id": resolved.client_id,
        "client_id_source": resolved.source,
        "client_secret_present": resolved.client_secret.is_some(),
    }))
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok();
                match hex.and_then(|text| u8::from_str_radix(text, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        index += 3;
                    }
                    None => {
                        out.push(b'%');
                        index += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Extract one query parameter from a request target or absolute URL.
fn query_param(target: &str, name: &str) -> Option<String> {
    let (_path, query) = target.split_once('?')?;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if key == name {
            return Some(percent_decode(value));
        }
    }
    None
}

/// Real loopback callback wait for the Google/Antigravity PKCE flow: binds the
/// fixed loopback redirect port, prints the authorize URL and reads the single
/// redirect request, validating the `state` parameter.
fn authorize_via_loopback(url: &str) -> Result<String, String> {
    let expected_state = query_param(url, "state").ok_or_else(|| "missing state".to_string())?;
    let listener = TcpListener::bind(("127.0.0.1", GEMINI_ANTIGRAVITY_REDIRECT_PORT))
        .map_err(|_| "loopback bind failed".to_string())?;
    eprintln!("Open this URL in your browser to sign in: {url}");
    eprintln!("Waiting for the loopback callback on port {GEMINI_ANTIGRAVITY_REDIRECT_PORT}...");
    let (mut stream, _) = listener
        .accept()
        .map_err(|_| "callback failed".to_string())?;
    let mut buffer = [0u8; 8192];
    let read = stream
        .read(&mut buffer)
        .map_err(|_| "callback read failed".to_string())?;
    let request = String::from_utf8_lossy(&buffer[..read]);
    let target = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("")
        .to_string();
    let body = "SynapBench login complete. You can close this window.\n";
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
    let state = query_param(&target, "state").ok_or_else(|| "missing state".to_string())?;
    if state != expected_state {
        return Err("state mismatch".to_string());
    }
    query_param(&target, "code").ok_or_else(|| "missing code".to_string())
}

/// Injected inputs of one subscription authentication flow (testable seam).
pub(crate) struct AuthFlow<'a> {
    pub route: SubscriptionRoute,
    pub endpoints_override: Option<SubscriptionEndpoints>,
    pub resolved_override: Option<ResolvedClient>,
    pub env_lookup: &'a dyn Fn(&str) -> Option<String>,
    pub transport: Arc<dyn Transport>,
    pub sleep: &'a mut dyn FnMut(u64),
    pub now: i64,
    pub on_device_code: &'a mut dyn FnMut(&DeviceCode, &SubscriptionEndpoints),
    /// Called with the authorize URL of an authorization-code + PKCE route and
    /// returns the authorization code (real run: loopback callback; tests:
    /// scripted code).
    pub authorize: &'a mut dyn FnMut(&str) -> Result<String, String>,
    pub pkce_verifier: &'a str,
    pub pkce_state: &'a str,
}

/// Real command entry: native-root HTTPS transport, process environment,
/// public client resolution chain and a real sleep between device-code polls.
pub fn run_subscription_auth_command(args: &SubscriptionAuthArgs) -> Result<Value, Box<dyn Error>> {
    let route = SubscriptionRoute::for_provider(&args.provider)
        .ok_or_else(|| fixed_error("live_subscription_route_unavailable"))?;
    let transport: Arc<dyn Transport> =
        match LiveHttpsTransport::from_native_roots(crate::live_smoke::LIVE_SMOKE_TIMEOUT_MS) {
            Ok(transport) => Arc::new(transport),
            Err(_) => return Err(fixed_error("live_transport_unavailable")),
        };
    let resolved = if route == SubscriptionRoute::AnthropicClaudeCode {
        None
    } else {
        Some(resolve_client_from_env(route, &args.client_id_env).map_err(fixed_error)?)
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
    let mut random = SystemRandom;
    let mut verifier_bytes = [0u8; 32];
    let mut state_bytes = [0u8; 16];
    random
        .fill(&mut verifier_bytes)
        .map_err(|_| fixed_error("subscription_oauth_invalid"))?;
    random
        .fill(&mut state_bytes)
        .map_err(|_| fixed_error("subscription_oauth_invalid"))?;
    let verifier = base64url_encode(&verifier_bytes);
    let state = base64url_encode(&state_bytes);
    let mut authorize = |url: &str| authorize_via_loopback(url);
    run_subscription_auth_flow(
        args,
        &mut AuthFlow {
            route,
            endpoints_override: None,
            resolved_override: resolved,
            env_lookup: &env_lookup,
            transport,
            sleep: &mut sleep,
            now,
            on_device_code: &mut on_device_code,
            authorize: &mut authorize,
            pkce_verifier: &verifier,
            pkce_state: &state,
        },
    )
}

/// Testable seam: endpoint override, environment lookup, transport, sleep,
/// authorize callback, PKCE values and clock are injected so the full flow
/// (and its refusals) runs over loopback fixtures with no real credential or
/// provider call.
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
    let mut authorize = |_url: &str| Err("authorize callback not configured".to_string());
    run_subscription_auth_flow(
        args,
        &mut AuthFlow {
            route,
            endpoints_override,
            resolved_override: None,
            env_lookup,
            transport,
            sleep,
            now,
            on_device_code,
            authorize: &mut authorize,
            pkce_verifier: "",
            pkce_state: "",
        },
    )
}

/// Run one subscription authentication flow.
pub(crate) fn run_subscription_auth_flow(
    args: &SubscriptionAuthArgs,
    flow: &mut AuthFlow<'_>,
) -> Result<Value, Box<dyn Error>> {
    let route = flow.route;
    if !valid_route_id(route.provider()) || !valid_route_id(&args.account_id) {
        return Err(fixed_error("live_route_invalid"));
    }
    let endpoints = flow
        .endpoints_override
        .clone()
        .unwrap_or_else(|| route.endpoints());
    let (client_id, client_secret) = match &flow.resolved_override {
        Some(resolved) => (
            resolved.client_id.clone(),
            resolved
                .client_secret
                .clone()
                .or_else(|| route.default_client_secret()),
        ),
        None => (
            resolve_client_id(route, &args.client_id_env, |name| (flow.env_lookup)(name))
                .map_err(fixed_error)?,
            route.default_client_secret(),
        ),
    };
    let mut store = SubscriptionTokenStore::load(&args.token_store)
        .map_err(|error| fixed_error(error.label()))?;
    let transport = Arc::clone(&flow.transport);
    let tokens = match route {
        SubscriptionRoute::OpenAiCodex => {
            let request = device_code_request(&endpoints, &client_id)
                .map_err(|error| fixed_error(error.label()))?;
            let response = transport
                .send(&request)
                .map_err(|_| fixed_error("subscription_transport_error"))?;
            let device = parse_device_code_response(response.status, &response.body)
                .map_err(|error| fixed_error(error.label()))?;
            (flow.on_device_code)(&device, &endpoints);
            let interval = args.poll_interval_secs.unwrap_or(device.interval_secs);
            let mut authorized = None;
            for _ in 0..args.poll_attempts {
                (flow.sleep)(interval);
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
            let tokens = parse_token_response(route, response.status, &response.body, flow.now)
                .map_err(|error| fixed_error(error.label()))?;
            store
                .set(&args.provider, &args.account_id, &tokens, true, flow.now)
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
            let token = (flow.env_lookup)(token_env)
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
                .set(&args.provider, &args.account_id, &tokens, true, flow.now)
                .map_err(|error| fixed_error(error.label()))?;
            tokens
        }
        SubscriptionRoute::GeminiAntigravity => {
            let client_secret =
                client_secret.ok_or_else(|| fixed_error("subscription_client_id_unavailable"))?;
            let redirect_uri = endpoints
                .redirect_uri
                .clone()
                .ok_or_else(|| fixed_error("subscription_route_unavailable"))?;
            let challenge = pkce_code_challenge(flow.pkce_verifier);
            let url = authorize_url(
                route,
                &endpoints,
                &client_id,
                &redirect_uri,
                &challenge,
                flow.pkce_state,
            )
            .map_err(|error| fixed_error(error.label()))?;
            let authorization_code =
                (flow.authorize)(&url).map_err(|_| fixed_error("subscription_oauth_invalid"))?;
            if authorization_code.is_empty() || authorization_code.len() > 512 {
                return Err(fixed_error("subscription_oauth_invalid"));
            }
            let exchange = google_token_exchange_request(
                &endpoints,
                &client_id,
                &client_secret,
                &authorization_code,
                flow.pkce_verifier,
                &redirect_uri,
            )
            .map_err(|error| fixed_error(error.label()))?;
            let response = transport
                .send(&exchange)
                .map_err(|_| fixed_error("subscription_transport_error"))?;
            let tokens = parse_token_response(route, response.status, &response.body, flow.now)
                .map_err(|error| fixed_error(error.label()))?;
            store
                .set(&args.provider, &args.account_id, &tokens, true, flow.now)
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

    #[test]
    fn callback_query_params_are_decoded() {
        assert_eq!(
            query_param("/oauth-callback?state=s-1&code=c%2F1", "code").as_deref(),
            Some("c/1")
        );
        assert_eq!(query_param("/oauth-callback?state=s-1", "code"), None);
    }

    #[test]
    fn gemini_pkce_login_exchanges_code_with_public_secret() {
        let server = FixtureServer::start(vec![FixtureResponse::json(
            200,
            &json!({
                "access_token": "google-fixture-access-1",
                "refresh_token": "1//refresh-1",
                "expires_in": 3600,
                "token_type": "Bearer"
            }),
        )]);
        let dir = tempfile::tempdir().expect("tempdir");
        let store = dir.path().join("subscription-tokens.json");
        let gemini_args = args("gemini", &store);
        let route = SubscriptionRoute::GeminiAntigravity;
        let gemini_client_id = format!(
            "{}{}{}",
            "1071006060591-", "fixtureclient1234567890", ".apps.googleusercontent.com"
        );
        let gemini_secret = format!("{}{}", "GOCS", "PX-fixture-secret-0123456789ABCDEF");
        let endpoints = route.endpoints_at(&server.base_url());
        let transport: Arc<dyn Transport> = Arc::new(FixtureHttpTransport::new(2_000));
        let resolved = ResolvedClient {
            client_id: gemini_client_id.clone(),
            client_secret: Some(gemini_secret.clone()),
            source: "local-config:fixture".into(),
        };
        let mut shown = String::new();
        let mut authorize = |url: &str| -> Result<String, String> {
            shown = url.to_string();
            Ok("code-9".into())
        };
        let mut sleep = |_s: u64| {};
        let mut on_device = |_d: &DeviceCode, _e: &SubscriptionEndpoints| {};
        let value = run_subscription_auth_flow(
            &gemini_args,
            &mut AuthFlow {
                route,
                endpoints_override: Some(endpoints),
                resolved_override: Some(resolved),
                env_lookup: &|_| None,
                transport,
                sleep: &mut sleep,
                now: 1_767_225_600,
                on_device_code: &mut on_device,
                authorize: &mut authorize,
                pkce_verifier: "verifier-9",
                pkce_state: "state-9",
            },
        )
        .expect("gemini login");
        assert_eq!(value["ok"], true);
        assert_eq!(value["provider"], "gemini");
        assert_eq!(value["route_class"], "experimental");
        assert_eq!(value["refresh_token_present"], true);
        assert_eq!(value["expires_at"], 1_767_225_600 + 3600);
        assert!(shown.contains("state=state-9"));
        assert!(shown.contains("code_challenge_method=S256"));
        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].path, "/token");
        let form = String::from_utf8_lossy(&requests[0].body).to_string();
        assert!(form.contains("code=code-9"));
        assert!(form.contains("code_verifier=verifier-9"));
        assert!(form.contains(&format!("client_secret={gemini_secret}")));
        assert!(form.contains("redirect_uri=http%3A%2F%2Flocalhost%3A51121%2Foauth-callback"));
        let loaded = SubscriptionTokenStore::load(&store).expect("load");
        assert_eq!(
            loaded
                .tokens_for("gemini", "gemini-sub")
                .expect("tokens")
                .access_token,
            "google-fixture-access-1"
        );

        // Authorize refusal maps to subscription_oauth_invalid and writes nothing.
        let dir = tempfile::tempdir().expect("tempdir");
        let store = dir.path().join("subscription-tokens.json");
        let refused_args = args("gemini", &store);
        let server = FixtureServer::start(vec![]);
        let endpoints = route.endpoints_at(&server.base_url());
        let transport: Arc<dyn Transport> = Arc::new(FixtureHttpTransport::new(2_000));
        let resolved = ResolvedClient {
            client_id: gemini_client_id.clone(),
            client_secret: Some(gemini_secret.clone()),
            source: "local-config:fixture".into(),
        };
        let mut authorize = |_url: &str| -> Result<String, String> { Err("denied".into()) };
        let error = run_subscription_auth_flow(
            &refused_args,
            &mut AuthFlow {
                route,
                endpoints_override: Some(endpoints),
                resolved_override: Some(resolved),
                env_lookup: &|_| None,
                transport,
                sleep: &mut sleep,
                now: 1_767_225_600,
                on_device_code: &mut on_device,
                authorize: &mut authorize,
                pkce_verifier: "verifier-9",
                pkce_state: "state-9",
            },
        )
        .expect_err("denied authorize");
        assert_eq!(error.to_string(), "subscription_oauth_invalid");
        assert!(!store.exists());
        assert_eq!(server.request_count(), 0);
    }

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
    fn device_flow_login_uses_embedded_public_client_id_when_no_override_is_set() {
        let server = FixtureServer::start(vec![
            FixtureResponse::json(
                200,
                &json!({"user_code": "ABCD-1234", "device_auth_id": "dev-1", "interval": 3}),
            ),
            FixtureResponse::json(
                200,
                &json!({"authorization_code": "ac-1", "code_verifier": "cv-1"}),
            ),
            FixtureResponse::json(
                200,
                &json!({"access_token": "sub-access-token-9", "expires_in": 3600}),
            ),
        ]);
        let dir = tempfile::tempdir().expect("tempdir");
        let store = dir.path().join("subscription-tokens.json");
        let args = args("openai", &store);
        let route = SubscriptionRoute::OpenAiCodex;
        let endpoints = route.endpoints_at(&server.base_url());
        let transport: Arc<dyn Transport> = Arc::new(FixtureHttpTransport::new(2_000));
        let mut sleep = |_seconds: u64| {};
        let mut on_device = |_device: &DeviceCode, _endpoints: &SubscriptionEndpoints| {};
        let value = run_subscription_auth_with(
            &args,
            route,
            Some(endpoints),
            &|_name| None,
            transport,
            &mut sleep,
            1_767_225_600,
            &mut on_device,
        )
        .expect("login with embedded client id");
        assert_eq!(value["ok"], true);
        let requests = server.requests();
        let first_body: Value = serde_json::from_slice(&requests[0].body).expect("json");
        assert_eq!(
            first_body["client_id"], "app_EMoamEEZ73f0CkXaXp7hrann",
            "device-code request uses the embedded public Codex client id"
        );
        let form = String::from_utf8_lossy(&requests[2].body).to_string();
        assert!(form.contains("client_id=app_EMoamEEZ73f0CkXaXp7hrann"));

        // An explicitly empty override is refused instead of falling back.
        let server = FixtureServer::start(vec![]);
        let endpoints = route.endpoints_at(&server.base_url());
        let transport: Arc<dyn Transport> = Arc::new(FixtureHttpTransport::new(2_000));
        let error = run_subscription_auth_with(
            &args,
            route,
            Some(endpoints),
            &|_name| Some(String::new()),
            transport,
            &mut sleep,
            1_767_225_600,
            &mut on_device,
        )
        .expect_err("empty override refused");
        assert_eq!(error.to_string(), "subscription_client_id_invalid");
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
