use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::live::{LiveCallPolicy, parse_live_routes};
use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer, sse_named_body};
use impkeeper_providers::oauth_client_discovery::resolve_client;
use impkeeper_providers::subscription::{
    DeviceCode, SubscriptionEndpoints, SubscriptionRoute, SubscriptionTokenStore,
    SubscriptionTokens, base64url_encode, pkce_code_challenge,
};
use impkeeper_providers::transport::{FixtureHttpTransport, Transport};
use serde_json::{Value, json};

use crate::live_smoke::{LIVE_SMOKE_PROMPT, LiveSmokeArgs, run_live_smoke_with_base};
use crate::subscription_auth::{
    AuthFlow, SubscriptionAuthArgs, run_subscription_auth_flow, run_subscription_auth_with,
};

const NOW: i64 = 1_767_225_600;
const CANARY: &str = "CANARY_SUBSCRIPTION_FIXTURE_WP03_5B9C";

const ROUTES: &str = r#"[
    {"provider":"openai","account_id":"openai-sub","mode":"subscription"},
    {"provider":"openai","account_id":"openai-revoked","mode":"subscription"},
    {"provider":"anthropic","account_id":"anthropic-sub","mode":"subscription"},
    {"provider":"gemini","account_id":"gemini-sub","mode":"subscription"}
]"#;

static CHECK_COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn check(condition: bool, name: &str) -> Result<(), Box<dyn Error>> {
    CHECK_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if condition {
        Ok(())
    } else {
        Err(format!("subscription fixture check failed: {name}").into())
    }
}

fn auth_args(provider: &str, account_id: &str, token_store: &Path) -> SubscriptionAuthArgs {
    SubscriptionAuthArgs {
        provider: provider.into(),
        account_id: account_id.into(),
        token_store: token_store.to_path_buf(),
        client_id_env: "IMPKEEPER_CLIENT_ID".into(),
        token_env: Some("CLAUDE_CODE_OAUTH_TOKEN".into()),
        poll_attempts: 5,
        poll_interval_secs: None,
    }
}

fn smoke_args(
    ledger: &Path,
    token_store: &Path,
    provider: &str,
    account_id: &str,
    model: &str,
    plan_only: bool,
) -> LiveSmokeArgs {
    LiveSmokeArgs {
        ledger: ledger.to_path_buf(),
        provider: provider.into(),
        account_id: account_id.into(),
        model: model.into(),
        model_version: "live".into(),
        credential_env: None,
        token_store: Some(token_store.to_path_buf()),
        client_id_env: "IMPKEEPER_CLIENT_ID".into(),
        experimental_opt_in: true,
        max_output_tokens: 16,
        input_price_per_million: None,
        output_price_per_million: None,
        price_currency: None,
        plan_only,
    }
}

fn openai_subscription_sse() -> Vec<u8> {
    sse_named_body(&[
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

fn env_lookup(name: &str) -> Option<String> {
    match name {
        "CLAUDE_CODE_OAUTH_TOKEN" => Some(format!("sk-ant-oat01-{CANARY}")),
        _ => None,
    }
}

/// Deterministic loopback fixture of the experimental subscription OAuth
/// routes: device-code login, setup-token import, token store permissions,
/// refresh, revocation, subscription live-smoke run, daily cap and canary
/// absence. No live provider call, credential or paid spend.
pub fn run_subscription_fixture(dir: &Path, reset: bool) -> Result<Value, Box<dyn Error>> {
    let token_store = dir.join("subscription-tokens.json");
    let ledger = dir.join("live-smoke-ledger.json");
    if token_store.exists() && !reset {
        return Err(
            "refusing to overwrite an existing subscription token store; pass --reset to recreate the fixture store"
                .into(),
        );
    }
    if reset {
        let _ = std::fs::remove_file(&token_store);
        let _ = std::fs::remove_file(&ledger);
    }
    if !dir.exists() {
        std::fs::create_dir_all(dir)?;
    }

    let policy = LiveCallPolicy::from_values(true, parse_live_routes(ROUTES)?);
    let clock = FixedClock::new(NOW);

    // 1) OpenAI Codex device-code login over a loopback fixture server.
    let login_server = FixtureServer::start(vec![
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
                "access_token": "sub-access-token-1",
                "refresh_token": "sub-refresh-token-1",
                "expires_in": 60,
                "token_type": "Bearer"
            }),
        ),
    ]);
    let route = SubscriptionRoute::OpenAiCodex;
    let endpoints = route.endpoints_at(&login_server.base_url());
    let login_args = auth_args("openai", "openai-sub", &token_store);
    let transport: Arc<dyn Transport> = Arc::new(FixtureHttpTransport::new(2_000));
    let mut sleeps = Vec::new();
    let mut sleep = |seconds: u64| sleeps.push(seconds);
    let mut shown: Vec<String> = Vec::new();
    let mut on_device = |device: &DeviceCode, _endpoints: &SubscriptionEndpoints| {
        shown.push(device.user_code.clone());
    };
    let login = run_subscription_auth_with(
        &login_args,
        route,
        Some(endpoints),
        &env_lookup,
        Arc::clone(&transport),
        &mut sleep,
        NOW,
        &mut on_device,
    )?;
    check(login["ok"] == json!(true), "device login ok")?;
    check(
        login["provider"] == json!("openai"),
        "device login provider",
    )?;
    check(
        login["route_class"] == json!("experimental") && login["experimental"] == json!(true),
        "device login experimental label",
    )?;
    check(
        login["refresh_token_present"] == json!(true),
        "device login refresh token",
    )?;
    check(
        login["expires_at"] == json!(NOW + 60),
        "device login expiry",
    )?;
    check(
        !login.to_string().contains(CANARY),
        "device login output canary absent",
    )?;
    check(
        login_server.request_count() == 5,
        "device login request count",
    )?;
    check(
        login_server.requests()[0].path == "/api/accounts/deviceauth/usercode"
            && login_server.requests()[4].path == "/oauth/token",
        "device login request paths",
    )?;
    let last_form = String::from_utf8_lossy(&login_server.requests()[4].body).to_string();
    check(
        last_form.contains("grant_type=authorization_code")
            && last_form.contains("code=ac-1")
            && last_form.contains("code_verifier=cv-1")
            && last_form.contains("client_id=app_EMoamEEZ73f0CkXaXp7hrann"),
        "device login exchange form",
    )?;
    check(
        login_server.requests()[1].path == "/api/accounts/deviceauth/token",
        "device poll path",
    )?;
    check(sleeps == vec![3, 3, 3], "device poll intervals")?;
    check(
        shown == vec!["ABCD-1234".to_string()],
        "device code shown once",
    )?;

    // 2) Store written with mode 0600, tokens and explicit opt-in recorded.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&token_store)?.permissions().mode() & 0o777;
        check(mode == 0o600, "token store mode 0600")?;
    }
    let store = SubscriptionTokenStore::load(&token_store)?;
    let tokens = store.tokens_for("openai", "openai-sub")?;
    check(
        tokens.access_token == "sub-access-token-1",
        "device login access token stored",
    )?;
    check(
        tokens.refresh_token.as_deref() == Some("sub-refresh-token-1"),
        "device login refresh token stored",
    )?;
    check(
        tokens.expires_at == Some(NOW + 60),
        "device login expiry stored",
    )?;
    check(
        store.routes["openai/openai-sub"].experimental_opt_in,
        "device login opt-in recorded",
    )?;

    // 3) Anthropic Claude Code setup-token import and API-key refusal.
    let import_args = auth_args("anthropic", "anthropic-sub", &token_store);
    let mut no_sleep = |_seconds: u64| {};
    let mut no_show = |_device: &DeviceCode, _endpoints: &SubscriptionEndpoints| {};
    let anthropic = SubscriptionRoute::AnthropicClaudeCode;
    let import = run_subscription_auth_with(
        &import_args,
        anthropic,
        None,
        &env_lookup,
        Arc::clone(&transport),
        &mut no_sleep,
        NOW,
        &mut no_show,
    )?;
    check(import["ok"] == json!(true), "anthropic import ok")?;
    check(
        import["route_class"] == json!("experimental"),
        "anthropic import label",
    )?;
    check(
        import["refresh_token_present"] == json!(false),
        "anthropic import no refresh token",
    )?;
    check(
        !import.to_string().contains(CANARY),
        "anthropic import output canary absent",
    )?;
    let api_key_error = run_subscription_auth_with(
        &import_args,
        anthropic,
        None,
        &|name| (name == "CLAUDE_CODE_OAUTH_TOKEN").then(|| "sk-ant-api03-paid-key".to_string()),
        Arc::clone(&transport),
        &mut no_sleep,
        NOW,
        &mut no_show,
    )
    .expect_err("api key must be refused on the oauth route");
    check(
        api_key_error.to_string() == "subscription_token_invalid",
        "anthropic api key refused",
    )?;
    let store = SubscriptionTokenStore::load(&token_store)?;
    check(store.routes.len() == 2, "store holds two routes")?;

    // 4) Insecure permissions fail closed and are restored.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&token_store, std::fs::Permissions::from_mode(0o644))?;
        let insecure = SubscriptionTokenStore::load(&token_store)
            .err()
            .map(|error| error.label());
        std::fs::set_permissions(&token_store, std::fs::Permissions::from_mode(0o600))?;
        check(
            insecure == Some("subscription_token_store_insecure"),
            "insecure store refused",
        )?;
    }

    // 5) Subscription live-smoke run refreshes the expiring token, then records
    // one plan-quota-only run for the UTC day.
    let run_server = FixtureServer::start(vec![
        FixtureResponse::json(
            200,
            &json!({
                "access_token": "sub-access-token-2",
                "refresh_token": "sub-refresh-token-2",
                "expires_in": 3600,
                "token_type": "Bearer"
            }),
        ),
        FixtureResponse::sse(openai_subscription_sse()),
    ]);
    let run_base = Some(run_server.base_url());
    let args = smoke_args(
        &ledger,
        &token_store,
        "openai",
        "openai-sub",
        "gpt-5-codex",
        false,
    );
    let value = run_live_smoke_with_base(
        &args,
        &policy,
        |_| None,
        env_lookup,
        || Ok(Arc::new(FixtureHttpTransport::new(2_000)) as Arc<dyn Transport>),
        run_base.clone(),
        &clock,
    )?;
    check(value["ok"] == json!(true), "subscription run ok")?;
    check(
        value["route_mode"] == json!("subscription")
            && value["route_class"] == json!("experimental")
            && value["experimental"] == json!(true),
        "subscription run labels",
    )?;
    check(
        value["plan_quota_used"] == json!(true),
        "subscription run plan quota used",
    )?;
    check(
        value["cost"].is_null(),
        "subscription run has no monetary cost",
    )?;
    check(
        value["paid_fallback_authorized"] == json!(false),
        "subscription run never authorizes paid fallback",
    )?;
    check(
        value["run_date"] == json!("2026-01-01"),
        "subscription run UTC date",
    )?;
    check(
        !value.to_string().contains(CANARY),
        "subscription run output canary absent",
    )?;
    let requests = run_server.requests();
    check(requests.len() == 2, "subscription run requests")?;
    check(
        requests[0].path == "/oauth/token",
        "subscription refresh path",
    )?;
    let refresh_form = String::from_utf8_lossy(&requests[0].body).to_string();
    check(
        refresh_form.contains("grant_type=refresh_token")
            && refresh_form.contains("refresh_token=sub-refresh-token-1")
            && refresh_form.contains("client_id=app_EMoamEEZ73f0CkXaXp7hrann"),
        "subscription refresh form",
    )?;
    check(
        requests[1].path == "/responses"
            && requests[1].header("authorization") == Some("Bearer sub-access-token-2")
            && requests[1].header("originator") == Some("synapbench"),
        "subscription request endpoint and headers",
    )?;
    check(
        String::from_utf8_lossy(&requests[1].body).contains(LIVE_SMOKE_PROMPT),
        "subscription request carries the fixed prompt",
    )?;
    let rotated = SubscriptionTokenStore::load(&token_store)?;
    let rotated_tokens = rotated.tokens_for("openai", "openai-sub")?;
    check(
        rotated_tokens.access_token == "sub-access-token-2"
            && rotated_tokens.refresh_token.as_deref() == Some("sub-refresh-token-2")
            && rotated_tokens.expires_at == Some(NOW + 3600),
        "rotated tokens persisted",
    )?;
    let ledger_text = std::fs::read_to_string(&ledger)?;
    check(!ledger_text.contains(CANARY), "ledger canary absent")?;
    let ledger_value: Value = serde_json::from_str(&ledger_text)?;
    check(
        ledger_value["routes"]["openai/openai-sub"]["subscription_run_dates"]
            == json!(["2026-01-01"]),
        "ledger records the UTC run date",
    )?;
    check(
        ledger_value["records"].as_array().map(Vec::len) == Some(1)
            && ledger_value["records"][0]["route_mode"] == json!("subscription")
            && ledger_value["records"][0]["plan_quota_used"] == json!(true)
            && ledger_value["records"][0]["cost"].is_null(),
        "ledger subscription record shape",
    )?;

    // 6) At the daily cap (10 runs per UTC date) the next run on the same UTC
    // day is denied and performs no request. Fill the recorded date up to the
    // cap first.
    let mut capped_ledger = ledger_value.clone();
    if let Some(dates) =
        capped_ledger["routes"]["openai/openai-sub"]["subscription_run_dates"].as_array_mut()
    {
        while dates.len() < impkeeper_providers::live_smoke::subscription_daily_cap() as usize {
            dates.push(json!("2026-01-01"));
        }
    }
    std::fs::write(&ledger, serde_json::to_string_pretty(&capped_ledger)?)?;
    let before_requests = run_server.request_count();
    let cap_error = run_live_smoke_with_base(
        &args,
        &policy,
        |_| None,
        env_lookup,
        || Ok(Arc::new(FixtureHttpTransport::new(2_000)) as Arc<dyn Transport>),
        run_base.clone(),
        &clock,
    )
    .expect_err("second run on the same UTC day must be denied");
    check(
        cap_error.to_string() == "live_subscription_daily_cap",
        "subscription daily cap",
    )?;
    check(
        run_server.request_count() == before_requests,
        "daily cap denial performs no request",
    )?;

    // 7) Plan-only subscription for the Anthropic route: no transport, no write.
    let anthropic_args = smoke_args(
        &ledger,
        &token_store,
        "anthropic",
        "anthropic-sub",
        "claude-sonnet-4-5",
        true,
    );
    let plan = run_live_smoke_with_base(
        &anthropic_args,
        &policy,
        |_| None,
        env_lookup,
        || Err("transport must not be built for --plan-only".into()),
        None,
        &clock,
    )?;
    check(
        plan["ok"] == json!(true)
            && plan["plan_only"] == json!(true)
            && plan["route_class"] == json!("experimental")
            && plan["experimental"] == json!(true),
        "anthropic plan labels",
    )?;
    check(
        plan["total"].is_null() && plan["per_run"].is_null() && plan["abort_thresholds"].is_null(),
        "anthropic plan has no monetary ceilings",
    )?;

    // 8) Missing explicit opt-in is refused before any token read or request.
    let mut no_opt_in = smoke_args(
        &ledger,
        &token_store,
        "anthropic",
        "anthropic-sub",
        "claude-sonnet-4-5",
        true,
    );
    no_opt_in.experimental_opt_in = false;
    let opt_in_error = run_live_smoke_with_base(
        &no_opt_in,
        &policy,
        |_| None,
        env_lookup,
        || Err("transport must not be built without opt-in".into()),
        None,
        &clock,
    )
    .expect_err("opt-in must be required");
    check(
        opt_in_error.to_string() == "live_experimental_opt_in_required",
        "subscription opt-in required",
    )?;

    // 9) Rejected refresh is revoked and writes nothing.
    let revoked_server = FixtureServer::start(vec![FixtureResponse::json(
        400,
        &json!({"error": "invalid_grant"}),
    )]);
    let mut store = SubscriptionTokenStore::load(&token_store)?;
    store.set(
        "openai",
        "openai-revoked",
        &SubscriptionTokens {
            access_token: "revoked-access".into(),
            refresh_token: Some("revoked-refresh".into()),
            expires_at: Some(NOW - 10),
            account_label: None,
        },
        true,
        NOW - 100,
    )?;
    store.save(&token_store)?;
    let ledger_before = std::fs::read(&ledger)?;
    let revoked_args = smoke_args(
        &ledger,
        &token_store,
        "openai",
        "openai-revoked",
        "gpt-5-codex",
        false,
    );
    let revoked_error = run_live_smoke_with_base(
        &revoked_args,
        &policy,
        |_| None,
        env_lookup,
        || Ok(Arc::new(FixtureHttpTransport::new(2_000)) as Arc<dyn Transport>),
        Some(revoked_server.base_url()),
        &clock,
    )
    .expect_err("rejected refresh must be revoked");
    check(
        revoked_error.to_string() == "subscription_auth_revoked",
        "revoked refresh label",
    )?;
    check(
        std::fs::read(&ledger)? == ledger_before,
        "revoked refresh writes no ledger record",
    )?;

    // 10) Gemini / Antigravity: OAuth client discovery from an installed app
    // source, loopback PKCE login over fixture endpoints, plan-only dry check
    // and a live-smoke run through Cloud Code project discovery and the
    // wrapped SSE stream endpoint.
    let app_root = dir.join("fixture-apps");
    let app_source = app_root.join("app/src/main/java/com/tokenapp/mobile/oauth/OAuthProvider.kt");
    std::fs::create_dir_all(app_source.parent().expect("parent dir"))?;
    let fixture_secret = format!("{}{}", "GOCS", "PX-fixturesecret0123456789AB");
    let gemini_client_id = format!(
        "{}{}{}",
        "1071006060591-", "fixtureclient1234567890", ".apps.googleusercontent.com"
    );
    std::fs::write(
        &app_source,
        format!(
            "val GEMINI = OAuthProviderConfig(\n  clientId = \"{gemini_client_id}\",\n  clientSecret = String(Base64.getDecoder().decode(\"{}\"), Charsets.UTF_8),\n)\n",
            base64url_encode(fixture_secret.as_bytes())
        ),
    )?;
    let empty_home = dir.join("empty-home");
    let discovered = resolve_client(
        SubscriptionRoute::GeminiAntigravity,
        "IMPKEEPER_CLIENT_ID",
        |_| None,
        None,
        std::slice::from_ref(&app_root),
        &empty_home,
    )
    .map_err(|label| label.to_string())?;
    check(
        discovered.client_id == gemini_client_id,
        "gemini discovery client id",
    )?;
    check(
        discovered.client_secret.as_deref() == Some(fixture_secret.as_str()),
        "gemini discovery public client secret",
    )?;
    check(
        discovered.source.starts_with("local:"),
        "gemini discovery local source",
    )?;
    // The owner's local client config file (outside the repository, mode 0600)
    // resolves the Google client configuration without any app source scan.
    let local_config = dir.join("oauth-clients.json");
    std::fs::write(
        &local_config,
        format!(
            "{{\"version\":1,\"clients\":{{\"gemini\":{{\"client_id\":\"{gemini_client_id}\",\"client_secret\":\"{fixture_secret}\"}}}}}}"
        ),
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&local_config, std::fs::Permissions::from_mode(0o600))?;
    }
    let configured = resolve_client(
        SubscriptionRoute::GeminiAntigravity,
        "IMPKEEPER_CLIENT_ID",
        |_| None,
        Some(&local_config),
        &[],
        &empty_home,
    )
    .map_err(|label| label.to_string())?;
    check(
        configured.client_id == gemini_client_id
            && configured.client_secret.as_deref() == Some(fixture_secret.as_str())
            && configured
                .source
                .starts_with(&format!("local-config:{}", local_config.display())),
        "gemini local client config",
    )?;
    check(
        resolve_client(
            SubscriptionRoute::GeminiAntigravity,
            "IMPKEEPER_CLIENT_ID",
            |_| None,
            None,
            &[],
            &empty_home,
        ) == Err("subscription_client_id_unavailable"),
        "gemini unconfigured route fails closed",
    )?;

    let gemini_server = FixtureServer::start(vec![FixtureResponse::json(
        200,
        &json!({
            "access_token": "google-fixture-fixture-access-1",
            "refresh_token": "1//fixture-refresh-1",
            "expires_in": 3600,
            "token_type": "Bearer"
        }),
    )]);
    let gemini = SubscriptionRoute::GeminiAntigravity;
    let gemini_endpoints = gemini.endpoints_at(&gemini_server.base_url());
    let gemini_args = auth_args("gemini", "gemini-sub", &token_store);
    let verifier = "verifier-fixture-1";
    let mut shown_url = String::new();
    let mut authorize = |url: &str| -> Result<String, String> {
        shown_url = url.to_string();
        Ok("google-code-1".to_string())
    };
    let mut no_sleep = |_seconds: u64| {};
    let mut no_show = |_device: &DeviceCode, _endpoints: &SubscriptionEndpoints| {};
    let gemini_login = run_subscription_auth_flow(
        &gemini_args,
        &mut AuthFlow {
            route: gemini,
            endpoints_override: Some(gemini_endpoints),
            resolved_override: Some(discovered.clone()),
            env_lookup: &|_| None,
            transport: Arc::clone(&transport),
            sleep: &mut no_sleep,
            now: NOW,
            on_device_code: &mut no_show,
            authorize: &mut authorize,
            pkce_verifier: verifier,
            pkce_state: "state-fixture-1",
        },
    )?;
    check(
        gemini_login["ok"] == json!(true) && gemini_login["provider"] == json!("gemini"),
        "gemini login ok",
    )?;
    check(
        gemini_login["refresh_token_present"] == json!(true)
            && gemini_login["expires_at"] == json!(NOW + 3600),
        "gemini login refresh and expiry",
    )?;
    check(
        !gemini_login.to_string().contains(CANARY),
        "gemini login output canary absent",
    )?;
    let expected_challenge = pkce_code_challenge(verifier);
    check(
        shown_url.contains("/o/oauth2/v2/auth?")
            && shown_url.contains("response_type=code")
            && shown_url.contains("code_challenge_method=S256")
            && shown_url.contains(&format!("code_challenge={expected_challenge}"))
            && shown_url.contains("access_type=offline")
            && shown_url.contains("prompt=consent")
            && shown_url.contains("state=state-fixture-1")
            && shown_url.contains("scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcloud-platform")
            && shown_url.contains(&format!("client_id={gemini_client_id}")),
        "gemini authorize url shape",
    )?;
    let gemini_requests = gemini_server.requests();
    check(
        gemini_requests.len() == 1 && gemini_requests[0].path == "/token",
        "gemini exchange path",
    )?;
    let gemini_form = String::from_utf8_lossy(&gemini_requests[0].body).to_string();
    check(
        gemini_form.contains("grant_type=authorization_code")
            && gemini_form.contains("code=google-code-1")
            && gemini_form.contains("code_verifier=verifier-fixture-1")
            && gemini_form.contains(&format!("client_secret={fixture_secret}"))
            && gemini_form.contains(&format!("client_id={gemini_client_id}")),
        "gemini exchange form",
    )?;
    let gemini_store = SubscriptionTokenStore::load(&token_store)?;
    let gemini_tokens = gemini_store.tokens_for("gemini", "gemini-sub")?;
    check(
        gemini_tokens.access_token == "google-fixture-fixture-access-1"
            && gemini_tokens.refresh_token.as_deref() == Some("1//fixture-refresh-1"),
        "gemini tokens stored",
    )?;

    let gemini_plan_args = smoke_args(
        &ledger,
        &token_store,
        "gemini",
        "gemini-sub",
        "gemini-2.5-flash",
        true,
    );
    let gemini_plan = run_live_smoke_with_base(
        &gemini_plan_args,
        &policy,
        |_| None,
        env_lookup,
        || Err("transport must not be built for --plan-only".into()),
        None,
        &clock,
    )?;
    check(
        gemini_plan["ok"] == json!(true)
            && gemini_plan["plan_only"] == json!(true)
            && gemini_plan["route_class"] == json!("experimental")
            && gemini_plan["total"].is_null(),
        "gemini plan labels",
    )?;

    // Gemini / Antigravity Cloud Code inference: project discovery through
    // `v1internal:loadCodeAssist` followed by the wrapped SSE smoke call over
    // the same loopback fixture server.
    let gemini_run_server = FixtureServer::start(vec![
        FixtureResponse::json(
            200,
            &json!({"cloudaicompanionProject": "fixture-cloud-project"}),
        ),
        FixtureResponse::sse(gemini_cloudcode_sse()),
    ]);
    let gemini_run_args = smoke_args(
        &ledger,
        &token_store,
        "gemini",
        "gemini-sub",
        "gemini-2.5-flash",
        false,
    );
    let gemini_run = run_live_smoke_with_base(
        &gemini_run_args,
        &policy,
        |_| None,
        env_lookup,
        || Ok(Arc::new(FixtureHttpTransport::new(2_000)) as Arc<dyn Transport>),
        Some(gemini_run_server.base_url()),
        &clock,
    )?;
    check(
        gemini_run["ok"] == json!(true)
            && gemini_run["route_mode"] == json!("subscription")
            && gemini_run["route_class"] == json!("experimental")
            && gemini_run["experimental"] == json!(true)
            && gemini_run["plan_quota_used"] == json!(true)
            && gemini_run["cost"].is_null()
            && gemini_run["paid_fallback_authorized"] == json!(false)
            && gemini_run["run_date"] == json!("2026-01-01")
            && gemini_run["input_tokens"] == json!(12)
            && gemini_run["output_tokens"] == json!(1),
        "gemini run labels and usage",
    )?;
    check(
        !gemini_run.to_string().contains(CANARY),
        "gemini run output canary absent",
    )?;
    let gemini_requests = gemini_run_server.requests();
    check(
        gemini_requests.len() == 2
            && gemini_requests[0].path == "/v1internal:loadCodeAssist"
            && gemini_requests[1].path == "/v1internal:streamGenerateContent?alt=sse",
        "gemini discovery and stream paths",
    )?;
    let discovery_body = gemini_requests[0].body_json().expect("discovery json");
    check(
        gemini_requests[0].header("authorization")
            == Some("Bearer google-fixture-fixture-access-1")
            && gemini_requests[0].header("user-agent") == Some("antigravity/cli/1.5.18")
            && discovery_body["metadata"]["ideType"] == json!("ANTIGRAVITY")
            && discovery_body["metadata"]["ideName"] == json!("antigravity")
            && discovery_body["metadata"]["extensionName"] == json!("antigravity")
            && discovery_body["metadata"]["locale"] == json!("en"),
        "gemini discovery request shape",
    )?;
    let envelope = gemini_requests[1].body_json().expect("envelope json");
    check(
        envelope["project"] == json!("fixture-cloud-project")
            && envelope["model"] == json!("gemini-2.5-flash")
            && envelope["requestType"] == json!("agent")
            && envelope["userAgent"] == json!("antigravity")
            && envelope["requestId"]
                .as_str()
                .map(|value| !value.is_empty())
                == Some(true)
            && envelope["request"]["contents"][0]["parts"][0]["text"] == json!(LIVE_SMOKE_PROMPT)
            && envelope["request"]["generationConfig"]["maxOutputTokens"] == json!(16)
            && gemini_requests[1].header("authorization")
                == Some("Bearer google-fixture-fixture-access-1")
            && gemini_requests[1].header("user-agent") == Some("antigravity/cli/1.5.18")
            && gemini_requests[1].header("accept") == Some("text/event-stream")
            && gemini_requests[1].header("x-goog-api-client").is_none()
            && gemini_requests[1].header("client-metadata").is_none(),
        "gemini Cloud Code envelope and headers",
    )?;
    let gemini_ledger: Value = serde_json::from_str(&std::fs::read_to_string(&ledger)?)?;
    check(
        gemini_ledger["routes"]["gemini/gemini-sub"]["subscription_run_dates"]
            == json!(["2026-01-01"])
            && gemini_ledger["records"].as_array().map(Vec::len) == Some(2)
            && gemini_ledger["records"][1]["provider"] == json!("gemini")
            && gemini_ledger["records"][1]["plan_quota_used"] == json!(true)
            && gemini_ledger["records"][1]["cost"].is_null(),
        "gemini ledger subscription record",
    )?;
    let ledger_text = std::fs::read_to_string(&ledger)?;

    let canary_absent = !ledger_text.contains(CANARY)
        && !std::fs::read_to_string(&token_store)
            .map(|text| text.contains("CANARY_SUBSCRIPTION_FIXTURE_PAYLOAD"))
            .unwrap_or(false)
        && !run_server
            .requests()
            .iter()
            .any(|request| String::from_utf8_lossy(&request.body).contains(CANARY));
    check(
        canary_absent,
        "fixture canary absent from ledger and provider requests",
    )?;

    Ok(json!({
        "ok": true,
        "checks": CHECK_COUNT.load(std::sync::atomic::Ordering::Relaxed),
        "routes": 4,
        "subscription_runs": 2,
        "ledger_version": 1,
        "canary_absent": canary_absent,
    }))
}
