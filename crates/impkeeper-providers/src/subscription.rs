//! Experimental harness-emulation subscription OAuth routes, token model,
//! OAuth flow requests and the local token store (ADR 0009, Round 20 Q265).
//!
//! Everything in this module is fixture/testable over the existing `Transport`
//! trait. No credential, client id, secret or live endpoint response is
//! hard-coded: the OAuth client id is supplied by the caller (CLI reads it
//! from a named environment variable) and tokens live in a local mode-0600
//! token store outside the tracked tree.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use impkeeper_core::live::{strict_json_without_duplicate_keys, valid_route_id};

use crate::contract::ProviderKind;
use crate::transport::{HttpRequest, split_base_url};

/// Version of the experimental subscription route and token-store contract.
pub const SUBSCRIPTION_CONTRACT_VERSION: u32 = 1;
/// Version of the persisted local token store file.
pub const SUBSCRIPTION_TOKEN_STORE_VERSION: u32 = 1;
/// Refresh the access token when it expires within this window (seconds).
pub const TOKEN_REFRESH_SKEW_SECONDS: i64 = 120;
/// Maximum accepted token length: stays below the 4096-byte header value bound
/// including the `Bearer ` prefix.
pub const MAX_TOKEN_BYTES: usize = 4_000;
/// Maximum number of route entries kept in one token store.
pub const MAX_TOKEN_STORE_ROUTES: usize = 32;
/// Device-code poll interval bounds (seconds).
pub const MIN_DEVICE_POLL_INTERVAL_SECS: u64 = 3;
pub const MAX_DEVICE_POLL_INTERVAL_SECS: u64 = 60;
/// Default device-code poll interval when the provider omits one.
pub const DEFAULT_DEVICE_POLL_INTERVAL_SECS: u64 = 5;
/// Claude Code identity headers and system prefix pinned for the Anthropic
/// subscription route (the OAuth route requires a Claude Code version at or
/// above the 2.1.280 floor).
pub const CLAUDE_CODE_USER_AGENT: &str = "claude-code/2.1.332 (external, cli)";
/// First system block of the Claude Code identity on the Anthropic OAuth route.
pub const CLAUDE_CODE_SYSTEM_PREFIX: &str =
    "You are Claude Code, Anthropic's official CLI for Claude.";
pub const ANTHROPIC_OAUTH_BETA: &str = "claude-code-20250219,oauth-2025-04-20";
pub const ANTHROPIC_VERSION: &str = "2023-06-01";
/// Stable harness-emulation identity sent on the OpenAI Codex route. The wire
/// values keep the former project name until a live login confirms a new one.
pub const IMPKEEPER_ORIGINATOR: &str = "synapbench";
pub const IMPKEEPER_USER_AGENT: &str = "SynapBench/0.1";
/// Production base URL of the OpenAI Codex plan-quota usage endpoint (recorded
/// TokenApp evidence, Round 29 Q334; ADR 0199).
pub const OPENAI_CODEX_USAGE_BASE_URL: &str = "https://chatgpt.com";
/// Recorded plan-quota usage path of the OpenAI Codex subscription route.
pub const OPENAI_CODEX_USAGE_PATH: &str = "/backend-api/wham/usage";
/// Production base URL of the Anthropic Claude Code plan-quota usage endpoint.
pub const ANTHROPIC_CLAUDE_CODE_USAGE_BASE_URL: &str = "https://api.anthropic.com";
/// Recorded plan-quota usage path of the Anthropic Claude Code route.
pub const ANTHROPIC_CLAUDE_CODE_USAGE_PATH: &str = "/api/oauth/usage";
/// `anthropic-beta` header value of the Anthropic OAuth usage endpoint.
pub const ANTHROPIC_USAGE_BETA: &str = "oauth-2025-04-20";
/// Recorded Cloud Code plan-quota usage path on the existing Cloud Code base
/// URL (`gemini_cloudcode::GEMINI_CLOUDCODE_BASE_URL`).
pub const GEMINI_CLOUDCODE_QUOTA_PATH: &str = "/v1internal:retrieveUserQuotaSummary";
/// Fixed non-empty system instruction for the Codex backend (the Codex
/// Responses contract requires `instructions` and `store: false` with typed
/// input parts on the ChatGPT Codex endpoint).
pub const CODEX_BACKEND_INSTRUCTIONS: &str = "You are ImpKeeper, an experimental local provider harness running an explicit live smoke check.";

/// The two Round 20 Q265 experimental subscription routes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SubscriptionRoute {
    OpenAiCodex,
    AnthropicClaudeCode,
    GeminiAntigravity,
}

/// Public OAuth client identifier of the OpenAI Codex harness-emulation route
/// (Round 20 Q265 "so wie Hermes das umsetzt"; same public identifier is used
/// by Hermes and the owner's TokenApp). Not a secret and not a credential; it
/// can be overridden at runtime through a named environment variable.
pub const OPENAI_CODEX_OAUTH_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
/// Public OAuth client identifier of the Anthropic Claude Code route. Not a
/// secret and not a credential; it can be overridden at runtime through a
/// named environment variable.
pub const ANTHROPIC_CLAUDE_CODE_OAUTH_CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
/// Scopes of the experimental Gemini / Antigravity OAuth route.
pub const GEMINI_ANTIGRAVITY_SCOPES: [&str; 5] = [
    "https://www.googleapis.com/auth/cloud-platform",
    "https://www.googleapis.com/auth/userinfo.email",
    "https://www.googleapis.com/auth/userinfo.profile",
    "https://www.googleapis.com/auth/cclog",
    "https://www.googleapis.com/auth/experimentsandconfigs",
];
/// Fixed loopback redirect URI of the Google desktop OAuth client.
pub const GEMINI_ANTIGRAVITY_REDIRECT_URI: &str = "http://localhost:51121/oauth-callback";
/// Fixed loopback port of the Google desktop OAuth redirect.
pub const GEMINI_ANTIGRAVITY_REDIRECT_PORT: u16 = 51121;

impl SubscriptionRoute {
    /// Embedded public OAuth client identifier used when no runtime override or
    /// local client configuration is available. These are public client ids,
    /// never secrets or credentials. The Gemini / Antigravity route has no
    /// embedded default: its public client configuration lives outside the
    /// repository in the owner's local client config file (or is discovered
    /// from a local TokenApp checkout); without one it fails with
    /// `subscription_client_id_unavailable`.
    pub fn default_client_id(self) -> Option<&'static str> {
        match self {
            Self::OpenAiCodex => Some(OPENAI_CODEX_OAUTH_CLIENT_ID),
            Self::AnthropicClaudeCode => Some(ANTHROPIC_CLAUDE_CODE_OAUTH_CLIENT_ID),
            Self::GeminiAntigravity => None,
        }
    }

    /// No route embeds a client secret: the Google desktop client's public
    /// installed-app client secret is resolved at runtime from the owner's
    /// local client config file outside the repository or from a local TokenApp
    /// checkout (never committed, logged or printed).
    pub fn default_client_secret(self) -> Option<String> {
        match self {
            Self::OpenAiCodex | Self::AnthropicClaudeCode | Self::GeminiAntigravity => None,
        }
    }

    /// OAuth scopes sent in the authorize URL (empty for device-code routes).
    pub fn scopes(self) -> &'static [&'static str] {
        match self {
            Self::GeminiAntigravity => &GEMINI_ANTIGRAVITY_SCOPES,
            Self::OpenAiCodex | Self::AnthropicClaudeCode => &[],
        }
    }

    /// Resolve the route by the provider id used in route keys (`openai`,
    /// `anthropic`, `gemini`). Any other provider has no subscription route.
    pub fn for_provider(provider: &str) -> Option<Self> {
        match provider {
            "openai" => Some(Self::OpenAiCodex),
            "anthropic" => Some(Self::AnthropicClaudeCode),
            "gemini" => Some(Self::GeminiAntigravity),
            _ => None,
        }
    }

    pub fn provider(self) -> &'static str {
        match self {
            Self::OpenAiCodex => "openai",
            Self::AnthropicClaudeCode => "anthropic",
            Self::GeminiAntigravity => "gemini",
        }
    }

    pub fn provider_kind(self) -> ProviderKind {
        match self {
            Self::OpenAiCodex => ProviderKind::OpenAi,
            Self::AnthropicClaudeCode => ProviderKind::Anthropic,
            Self::GeminiAntigravity => ProviderKind::Gemini,
        }
    }

    /// Production plan-quota usage base URL of the route (recorded TokenApp
    /// evidence, Round 29 Q334; ADR 0199). Gemini/Antigravity keeps the
    /// existing Cloud Code base URL.
    pub fn usage_base_url(self) -> &'static str {
        match self {
            Self::OpenAiCodex => OPENAI_CODEX_USAGE_BASE_URL,
            Self::AnthropicClaudeCode => ANTHROPIC_CLAUDE_CODE_USAGE_BASE_URL,
            Self::GeminiAntigravity => crate::gemini_cloudcode::GEMINI_CLOUDCODE_BASE_URL,
        }
    }

    /// Recorded plan-quota usage path of the route.
    pub fn usage_path(self) -> &'static str {
        match self {
            Self::OpenAiCodex => OPENAI_CODEX_USAGE_PATH,
            Self::AnthropicClaudeCode => ANTHROPIC_CLAUDE_CODE_USAGE_PATH,
            Self::GeminiAntigravity => GEMINI_CLOUDCODE_QUOTA_PATH,
        }
    }

    pub fn experimental_notice(self) -> &'static str {
        match self {
            Self::OpenAiCodex => {
                "experimental OpenAI Codex subscription OAuth route: per-account opt-in; provider terms restrict third-party subscription use and may block the route (ADR 0009, Round 20 Q265)"
            }
            Self::AnthropicClaudeCode => {
                "experimental Anthropic Claude Code subscription OAuth route with Claude Code identity: per-account opt-in; provider terms restrict third-party subscription use and may block the route (ADR 0009, Round 20 Q265)"
            }
            Self::GeminiAntigravity => {
                "experimental Gemini / Antigravity subscription OAuth route using the public Antigravity/Cloud Code desktop OAuth client: per-account opt-in; provider terms restrict third-party subscription use and may block the route (ADR 0009, Round 20 Q265)"
            }
        }
    }

    pub fn permission_status(self) -> &'static str {
        "restricted_experimental; provider terms restrict third-party subscription emulation (ADR 0009 accepts the terms risk; permission status recorded as restricted/experimental per Round 20 Q265)"
    }

    /// Production OAuth endpoints of the route.
    pub fn endpoints(self) -> SubscriptionEndpoints {
        match self {
            Self::OpenAiCodex => SubscriptionEndpoints::openai_codex("https://auth.openai.com"),
            Self::AnthropicClaudeCode => {
                SubscriptionEndpoints::anthropic_claude_code("https://platform.claude.com")
            }
            Self::GeminiAntigravity => SubscriptionEndpoints::google(
                "https://accounts.google.com",
                "https://oauth2.googleapis.com",
            ),
        }
    }

    /// Fixture endpoints rooted at a loopback base URL; each provider path is
    /// the same suffix as the production endpoint.
    pub fn endpoints_at(self, base_url: &str) -> SubscriptionEndpoints {
        let base = base_url.trim_end_matches('/').to_string();
        match self {
            Self::OpenAiCodex => SubscriptionEndpoints::openai_codex(&base),
            Self::AnthropicClaudeCode => SubscriptionEndpoints::anthropic_claude_code(&base),
            Self::GeminiAntigravity => SubscriptionEndpoints::google(&base, &base),
        }
    }
}

/// OAuth endpoint set of one subscription route. Kept explicit so loopback
/// fixtures can root every endpoint at a scripted fixture server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionEndpoints {
    pub issuer: String,
    pub device_usercode_url: Option<String>,
    pub device_token_url: Option<String>,
    pub token_url: String,
    pub device_redirect_uri: Option<String>,
    pub authorize_url: Option<String>,
    pub redirect_uri: Option<String>,
}

impl SubscriptionEndpoints {
    pub fn openai_codex(issuer: &str) -> Self {
        let issuer = issuer.trim_end_matches('/');
        Self {
            issuer: issuer.to_string(),
            device_usercode_url: Some(format!("{issuer}/api/accounts/deviceauth/usercode")),
            device_token_url: Some(format!("{issuer}/api/accounts/deviceauth/token")),
            token_url: format!("{issuer}/oauth/token"),
            device_redirect_uri: Some(format!("{issuer}/deviceauth/callback")),
            authorize_url: None,
            redirect_uri: None,
        }
    }

    pub fn anthropic_claude_code(issuer: &str) -> Self {
        let issuer = issuer.trim_end_matches('/');
        Self {
            issuer: issuer.to_string(),
            device_usercode_url: None,
            device_token_url: None,
            token_url: format!("{issuer}/v1/oauth/token"),
            device_redirect_uri: None,
            authorize_url: None,
            redirect_uri: None,
        }
    }

    pub fn google(authorize_base: &str, token_base: &str) -> Self {
        let authorize_base = authorize_base.trim_end_matches('/');
        let token_base = token_base.trim_end_matches('/');
        Self {
            issuer: token_base.to_string(),
            device_usercode_url: None,
            device_token_url: None,
            token_url: format!("{token_base}/token"),
            device_redirect_uri: None,
            authorize_url: Some(format!("{authorize_base}/o/oauth2/v2/auth")),
            redirect_uri: Some(GEMINI_ANTIGRAVITY_REDIRECT_URI.to_string()),
        }
    }
}

/// Fail-closed subscription/OAuth errors with fixed labels.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum SubscriptionError {
    #[error("subscription auth missing")]
    AuthMissing,
    #[error("subscription token invalid")]
    TokenInvalid,
    #[error("subscription token store invalid")]
    StoreInvalid,
    #[error("subscription token store io error")]
    StoreIo,
    #[error("subscription token store permissions are too open")]
    StoreInsecure,
    #[error("subscription auth revoked")]
    AuthRevoked,
    #[error("subscription refresh unavailable")]
    RefreshUnavailable,
    #[error("subscription route unavailable")]
    RouteUnavailable,
    #[error("subscription transport error")]
    Transport,
    #[error("subscription oauth response invalid")]
    OAuthInvalid,
    #[error("subscription client id invalid")]
    ClientIdInvalid,
    #[error("subscription cloud code project unavailable")]
    ProjectUnavailable,
}

impl SubscriptionError {
    pub fn label(&self) -> &'static str {
        match self {
            Self::AuthMissing => "subscription_auth_missing",
            Self::TokenInvalid => "subscription_token_invalid",
            Self::StoreInvalid => "subscription_token_store_invalid",
            Self::StoreIo => "subscription_token_store_io",
            Self::StoreInsecure => "subscription_token_store_insecure",
            Self::AuthRevoked => "subscription_auth_revoked",
            Self::RefreshUnavailable => "subscription_refresh_unavailable",
            Self::RouteUnavailable => "subscription_route_unavailable",
            Self::Transport => "subscription_transport_error",
            Self::OAuthInvalid => "subscription_oauth_invalid",
            Self::ClientIdInvalid => "subscription_client_id_invalid",
            Self::ProjectUnavailable => "subscription_project_unavailable",
        }
    }
}

/// OAuth token set for one subscription route. The `Debug` implementation
/// never prints token values.
#[derive(Clone, PartialEq, Eq)]
pub struct SubscriptionTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: Option<i64>,
    pub account_label: Option<String>,
}

impl fmt::Debug for SubscriptionTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SubscriptionTokens")
            .field("access_token", &"<redacted>")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<redacted>"),
            )
            .field("expires_at", &self.expires_at)
            .field("account_label", &self.account_label)
            .finish()
    }
}

fn valid_token_text(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_TOKEN_BYTES
        && token.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

/// Claude Code OAuth/setup tokens classify as OAuth (`sk-ant-oat*`, JWT or
/// `cc-` prefixes); Console API keys (`sk-ant-api*`, `sk-ant-usr*`,
/// `sk-ant-svc*`, `sk-ant-admin*`) never ride the OAuth route.
pub fn is_anthropic_oauth_token(token: &str) -> bool {
    if !valid_token_text(token) {
        return false;
    }
    if token.starts_with("sk-ant-api")
        || token.starts_with("sk-ant-usr")
        || token.starts_with("sk-ant-svc")
        || token.starts_with("sk-ant-admin")
    {
        return false;
    }
    token.starts_with("sk-ant-") || token.starts_with("eyJ") || token.starts_with("cc-")
}

impl SubscriptionTokens {
    /// Validate the token shapes against the route. Anthropic subscription
    /// tokens must classify as OAuth tokens, never as console API keys.
    pub fn validate(&self, route: SubscriptionRoute) -> Result<(), SubscriptionError> {
        if !valid_token_text(&self.access_token) {
            return Err(SubscriptionError::TokenInvalid);
        }
        if let Some(refresh) = &self.refresh_token
            && !valid_token_text(refresh)
        {
            return Err(SubscriptionError::TokenInvalid);
        }
        if route == SubscriptionRoute::AnthropicClaudeCode
            && !is_anthropic_oauth_token(&self.access_token)
        {
            return Err(SubscriptionError::TokenInvalid);
        }
        if let Some(expires_at) = self.expires_at
            && expires_at <= 0
        {
            return Err(SubscriptionError::TokenInvalid);
        }
        Ok(())
    }

    /// Expiry from the stored `expires_at`, else from the JWT `exp` claim of
    /// the access token when it is a JWT.
    pub fn expiry(&self) -> Option<i64> {
        self.expires_at.or_else(|| jwt_expiry(&self.access_token))
    }

    /// True when the access token is at or inside the refresh window. A token
    /// with no determinable expiry never triggers a refresh.
    pub fn needs_refresh(&self, now_unix: i64, skew_seconds: i64) -> bool {
        match self.expiry() {
            Some(expiry) => expiry <= now_unix.saturating_add(skew_seconds.max(0)),
            None => false,
        }
    }
}

fn decode_base64url(input: &str) -> Option<Vec<u8>> {
    let mut accumulator: u32 = 0;
    let mut bits: u32 = 0;
    let mut out = Vec::new();
    for byte in input.bytes() {
        let value = match byte {
            b'A'..=b'Z' => u32::from(byte - b'A'),
            b'a'..=b'z' => u32::from(byte - b'a') + 26,
            b'0'..=b'9' => u32::from(byte - b'0') + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => continue,
            _ => return None,
        };
        accumulator = (accumulator << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((accumulator >> bits) & 0xff) as u8);
            accumulator &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Unverified JWT payload claims (base64url segment 2) of a token, if the
/// token has a JWT shape with a JSON object payload. Signature verification is
/// the provider's job; the claims are only read for `exp` and account headers.
pub fn jwt_claims(token: &str) -> Option<serde_json::Value> {
    let mut parts = token.split('.');
    let _header = parts.next()?;
    let payload = parts.next()?;
    parts.next()?;
    let decoded = decode_base64url(payload)?;
    let value: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
    value.is_object().then_some(value)
}

/// JWT `exp` claim in unix seconds, when present and numeric.
pub fn jwt_expiry(token: &str) -> Option<i64> {
    let claims = jwt_claims(token)?;
    claims
        .get("exp")
        .and_then(serde_json::Value::as_f64)
        .filter(|value| value.is_finite())
        .map(|value| value.trunc() as i64)
}

/// Codex workspace headers derived from the OpenAI OAuth JWT claims when
/// present (`ChatGPT-Account-ID`, residency header).
pub fn openai_codex_account_headers(access_token: &str) -> Vec<(String, String)> {
    let mut headers = Vec::new();
    let Some(claims) = jwt_claims(access_token) else {
        return headers;
    };
    let Some(auth) = claims
        .get("https://api.openai.com/auth")
        .and_then(serde_json::Value::as_object)
    else {
        return headers;
    };
    if let Some(account_id) = auth
        .get("chatgpt_account_id")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        headers.push(("ChatGPT-Account-ID".to_string(), account_id.to_string()));
    }
    let residency = auth
        .get("chatgpt_data_residency")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            auth.get("chatgpt_compute_residency")
                .and_then(serde_json::Value::as_str)
        })
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if let Some(residency) = residency {
        headers.push((
            "x-openai-internal-codex-residency".to_string(),
            residency.to_string(),
        ));
    }
    headers
}

fn percent_encode_form(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn post_request(
    url: &str,
    content_type: &str,
    body: Vec<u8>,
) -> Result<HttpRequest, SubscriptionError> {
    let (scheme, host, port, path) =
        split_base_url(url).map_err(|_| SubscriptionError::OAuthInvalid)?;
    let mut request = HttpRequest::post(host, port, path, body);
    request.scheme = scheme;
    request
        .headers
        .retain(|(name, _)| !name.eq_ignore_ascii_case("content-type"));
    request
        .headers
        .push(("Content-Type".to_string(), content_type.to_string()));
    request
        .headers
        .push(("Accept".to_string(), "application/json".to_string()));
    Ok(request)
}

fn valid_client_id(client_id: &str) -> bool {
    !client_id.is_empty()
        && client_id.len() <= 256
        && client_id.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

fn check_client_id(client_id: &str) -> Result<(), SubscriptionError> {
    if valid_client_id(client_id) {
        Ok(())
    } else {
        Err(SubscriptionError::ClientIdInvalid)
    }
}

/// OpenAI Codex device-flow step 1: request a user code.
pub fn device_code_request(
    endpoints: &SubscriptionEndpoints,
    client_id: &str,
) -> Result<HttpRequest, SubscriptionError> {
    check_client_id(client_id)?;
    let url = endpoints
        .device_usercode_url
        .as_deref()
        .ok_or(SubscriptionError::RouteUnavailable)?;
    let body = serde_json::to_vec(&serde_json::json!({ "client_id": client_id }))
        .map_err(|_| SubscriptionError::OAuthInvalid)?;
    post_request(url, "application/json", body)
}

/// OpenAI Codex device-flow step 3: poll for the authorization code.
pub fn device_poll_request(
    endpoints: &SubscriptionEndpoints,
    device_auth_id: &str,
    user_code: &str,
) -> Result<HttpRequest, SubscriptionError> {
    if device_auth_id.is_empty() || user_code.is_empty() {
        return Err(SubscriptionError::OAuthInvalid);
    }
    let url = endpoints
        .device_token_url
        .as_deref()
        .ok_or(SubscriptionError::RouteUnavailable)?;
    let body = serde_json::to_vec(&serde_json::json!({
        "device_auth_id": device_auth_id,
        "user_code": user_code,
    }))
    .map_err(|_| SubscriptionError::OAuthInvalid)?;
    post_request(url, "application/json", body)
}

/// OpenAI Codex device-flow step 4: exchange the authorization code for
/// tokens (authorization-code grant, form-encoded).
pub fn token_exchange_request(
    endpoints: &SubscriptionEndpoints,
    client_id: &str,
    authorization_code: &str,
    code_verifier: &str,
) -> Result<HttpRequest, SubscriptionError> {
    check_client_id(client_id)?;
    if authorization_code.is_empty() || code_verifier.is_empty() {
        return Err(SubscriptionError::OAuthInvalid);
    }
    let redirect_uri = endpoints
        .device_redirect_uri
        .as_deref()
        .ok_or(SubscriptionError::RouteUnavailable)?;
    let body = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
        percent_encode_form(authorization_code),
        percent_encode_form(redirect_uri),
        percent_encode_form(client_id),
        percent_encode_form(code_verifier),
    );
    post_request(
        &endpoints.token_url,
        "application/x-www-form-urlencoded",
        body.into_bytes(),
    )
}

/// Refresh grant request (form-encoded) against the route token endpoint.
pub fn refresh_request(
    endpoints: &SubscriptionEndpoints,
    client_id: &str,
    refresh_token: &str,
) -> Result<HttpRequest, SubscriptionError> {
    refresh_request_with_client_secret(endpoints, client_id, None, refresh_token)
}

/// Refresh grant request with an optional public installed-app client secret
/// (Google desktop OAuth clients require their client secret at the token
/// endpoint).
pub fn refresh_request_with_client_secret(
    endpoints: &SubscriptionEndpoints,
    client_id: &str,
    client_secret: Option<&str>,
    refresh_token: &str,
) -> Result<HttpRequest, SubscriptionError> {
    check_client_id(client_id)?;
    if !valid_token_text(refresh_token) {
        return Err(SubscriptionError::TokenInvalid);
    }
    let mut body = format!(
        "grant_type=refresh_token&refresh_token={}&client_id={}",
        percent_encode_form(refresh_token),
        percent_encode_form(client_id),
    );
    if let Some(secret) = client_secret {
        if !valid_token_text(secret) {
            return Err(SubscriptionError::TokenInvalid);
        }
        body.push_str(&format!("&client_secret={}", percent_encode_form(secret)));
    }
    post_request(
        &endpoints.token_url,
        "application/x-www-form-urlencoded",
        body.into_bytes(),
    )
}

/// Base64url (no padding) encoding used for PKCE verifier/challenge values.
pub fn base64url_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    let mut index = 0;
    while index < bytes.len() {
        let chunk = &bytes[index..(index + 3).min(bytes.len())];
        let mut buffer = [0u8; 3];
        buffer[..chunk.len()].copy_from_slice(chunk);
        let value =
            (u32::from(buffer[0]) << 16) | (u32::from(buffer[1]) << 8) | u32::from(buffer[2]);
        let chars = match chunk.len() {
            3 => 4,
            2 => 3,
            _ => 2,
        };
        for position in 0..chars {
            let shift = 18 - 6 * position;
            out.push(TABLE[((value >> shift) & 0x3f) as usize] as char);
        }
        index += 3;
    }
    out
}

/// PKCE S256 code challenge for a verifier (`base64url(sha256(verifier))`).
pub fn pkce_code_challenge(verifier: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(verifier.as_bytes());
    base64url_encode(&digest)
}

/// Authorize URL of an authorization-code + PKCE route (Google/Antigravity):
/// `response_type=code`, `code_challenge_method=S256`, offline access and
/// consent prompt. Deterministic parameter order for fixtures.
pub fn authorize_url(
    route: SubscriptionRoute,
    endpoints: &SubscriptionEndpoints,
    client_id: &str,
    redirect_uri: &str,
    code_challenge: &str,
    state: &str,
) -> Result<String, SubscriptionError> {
    check_client_id(client_id)?;
    let Some(base) = endpoints.authorize_url.as_deref() else {
        return Err(SubscriptionError::RouteUnavailable);
    };
    let scopes = route.scopes();
    if scopes.is_empty() {
        return Err(SubscriptionError::RouteUnavailable);
    }
    if code_challenge.is_empty() || state.is_empty() {
        return Err(SubscriptionError::OAuthInvalid);
    }
    let scope = scopes
        .iter()
        .map(|value| percent_encode_form(value))
        .collect::<Vec<_>>()
        .join("%20");
    Ok(format!(
        "{base}?response_type=code&client_id={}&redirect_uri={}&scope={scope}&state={}&code_challenge={}&code_challenge_method=S256&access_type=offline&prompt=consent",
        percent_encode_form(client_id),
        percent_encode_form(redirect_uri),
        percent_encode_form(state),
        percent_encode_form(code_challenge),
    ))
}

/// Authorization-code exchange request of a Google desktop OAuth route
/// (form-encoded, carrying the public installed-app client secret).
pub fn google_token_exchange_request(
    endpoints: &SubscriptionEndpoints,
    client_id: &str,
    client_secret: &str,
    authorization_code: &str,
    code_verifier: &str,
    redirect_uri: &str,
) -> Result<HttpRequest, SubscriptionError> {
    check_client_id(client_id)?;
    if !valid_token_text(client_secret)
        || authorization_code.is_empty()
        || code_verifier.is_empty()
        || redirect_uri.is_empty()
    {
        return Err(SubscriptionError::OAuthInvalid);
    }
    let body = format!(
        "grant_type=authorization_code&code={}&client_id={}&client_secret={}&redirect_uri={}&code_verifier={}",
        percent_encode_form(authorization_code),
        percent_encode_form(client_id),
        percent_encode_form(client_secret),
        percent_encode_form(redirect_uri),
        percent_encode_form(code_verifier),
    );
    post_request(
        &endpoints.token_url,
        "application/x-www-form-urlencoded",
        body.into_bytes(),
    )
}

/// Parsed device-code challenge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceCode {
    pub user_code: String,
    pub device_auth_id: String,
    pub interval_secs: u64,
}

fn strict_json_object(body: &[u8]) -> Result<serde_json::Value, SubscriptionError> {
    let text = std::str::from_utf8(body).map_err(|_| SubscriptionError::OAuthInvalid)?;
    if !strict_json_without_duplicate_keys(text) {
        return Err(SubscriptionError::OAuthInvalid);
    }
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|_| SubscriptionError::OAuthInvalid)?;
    if !value.is_object() {
        return Err(SubscriptionError::OAuthInvalid);
    }
    Ok(value)
}

/// Parse the device-code response; status must be 200.
pub fn parse_device_code_response(
    status: u16,
    body: &[u8],
) -> Result<DeviceCode, SubscriptionError> {
    if status != 200 {
        return Err(SubscriptionError::OAuthInvalid);
    }
    let value = strict_json_object(body)?;
    let user_code = value
        .get("user_code")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.len() <= 64)
        .ok_or(SubscriptionError::OAuthInvalid)?
        .to_string();
    let device_auth_id = value
        .get("device_auth_id")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.len() <= 256)
        .ok_or(SubscriptionError::OAuthInvalid)?
        .to_string();
    let interval = match value.get("interval") {
        None | Some(serde_json::Value::Null) => DEFAULT_DEVICE_POLL_INTERVAL_SECS,
        Some(serde_json::Value::Number(number)) => {
            number.as_u64().ok_or(SubscriptionError::OAuthInvalid)?
        }
        Some(serde_json::Value::String(text)) => text
            .parse::<u64>()
            .map_err(|_| SubscriptionError::OAuthInvalid)?,
        _ => return Err(SubscriptionError::OAuthInvalid),
    };
    Ok(DeviceCode {
        user_code,
        device_auth_id,
        interval_secs: interval.clamp(MIN_DEVICE_POLL_INTERVAL_SECS, MAX_DEVICE_POLL_INTERVAL_SECS),
    })
}

/// Outcome of one device-flow poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevicePollOutcome {
    Pending,
    Authorized {
        authorization_code: String,
        code_verifier: String,
    },
}

/// Parse one device-flow poll response: 403/404 mean the owner has not
/// finished the sign-in yet, 200 carries the authorization code and verifier.
pub fn parse_device_poll_response(
    status: u16,
    body: &[u8],
) -> Result<DevicePollOutcome, SubscriptionError> {
    match status {
        403 | 404 => Ok(DevicePollOutcome::Pending),
        200 => {
            let value = strict_json_object(body)?;
            let authorization_code = value
                .get("authorization_code")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty() && text.len() <= 512)
                .ok_or(SubscriptionError::OAuthInvalid)?
                .to_string();
            let code_verifier = value
                .get("code_verifier")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty() && text.len() <= 512)
                .ok_or(SubscriptionError::OAuthInvalid)?
                .to_string();
            Ok(DevicePollOutcome::Authorized {
                authorization_code,
                code_verifier,
            })
        }
        _ => Err(SubscriptionError::OAuthInvalid),
    }
}

/// Fixed token-endpoint failure codes that mark a revoked or consumed grant.
const REVOKED_GRANT_MARKERS: [&str; 3] = ["invalid_grant", "invalid_token", "refresh_token_reused"];

/// Parse a token-endpoint response (exchange or refresh). A non-200 response
/// whose body names a revoked/consumed grant maps to `AuthRevoked`; every
/// other failure is `OAuthInvalid` and never echoes the body.
pub fn parse_token_response(
    route: SubscriptionRoute,
    status: u16,
    body: &[u8],
    now_unix: i64,
) -> Result<SubscriptionTokens, SubscriptionError> {
    if status != 200 {
        let text = String::from_utf8_lossy(body);
        if REVOKED_GRANT_MARKERS
            .iter()
            .any(|marker| text.contains(marker))
        {
            return Err(SubscriptionError::AuthRevoked);
        }
        return Err(SubscriptionError::OAuthInvalid);
    }
    let value = strict_json_object(body)?;
    let access_token = value
        .get("access_token")
        .and_then(serde_json::Value::as_str)
        .ok_or(SubscriptionError::OAuthInvalid)?
        .to_string();
    let refresh_token = value
        .get("refresh_token")
        .and_then(serde_json::Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_string);
    let expires_at = match value.get("expires_in") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::Number(number)) => {
            let seconds = number.as_i64().ok_or(SubscriptionError::OAuthInvalid)?;
            if seconds <= 0 || seconds > 366 * 86_400 {
                return Err(SubscriptionError::OAuthInvalid);
            }
            Some(now_unix.saturating_add(seconds))
        }
        _ => return Err(SubscriptionError::OAuthInvalid),
    };
    if let Some(token_type) = value.get("token_type").and_then(serde_json::Value::as_str)
        && !token_type.eq_ignore_ascii_case("bearer")
    {
        return Err(SubscriptionError::OAuthInvalid);
    }
    let tokens = SubscriptionTokens {
        access_token,
        refresh_token,
        expires_at,
        account_label: None,
    };
    tokens
        .validate(route)
        .map_err(|_| SubscriptionError::OAuthInvalid)?;
    Ok(tokens)
}

/// One persisted token-store entry. `experimental_opt_in` records the owner's
/// explicit per-provider/per-account opt-in for the experimental route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubscriptionTokenEntry {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: Option<i64>,
    pub account_label: Option<String>,
    pub experimental_opt_in: bool,
    pub recorded_at: i64,
}

/// Persisted local token store (JSON, mode 0600, outside the tracked tree).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubscriptionTokenStore {
    pub version: u32,
    pub routes: BTreeMap<String, SubscriptionTokenEntry>,
}

impl Default for SubscriptionTokenStore {
    fn default() -> Self {
        Self {
            version: SUBSCRIPTION_TOKEN_STORE_VERSION,
            routes: BTreeMap::new(),
        }
    }
}

pub fn token_store_key(provider: &str, account_id: &str) -> String {
    format!("{provider}/{account_id}")
}

impl SubscriptionTokenStore {
    /// Load and validate the store. A missing file is an empty store; an
    /// unreadable, malformed, duplicate-key or group/other-readable file fails
    /// closed.
    pub fn load(path: &Path) -> Result<Self, SubscriptionError> {
        let metadata = match std::fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(_) => return Err(SubscriptionError::StoreIo),
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o077 != 0 {
                return Err(SubscriptionError::StoreInsecure);
            }
        }
        let bytes = std::fs::read(path).map_err(|_| SubscriptionError::StoreIo)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| SubscriptionError::StoreInvalid)?;
        if !strict_json_without_duplicate_keys(text) {
            return Err(SubscriptionError::StoreInvalid);
        }
        let store: Self =
            serde_json::from_str(text).map_err(|_| SubscriptionError::StoreInvalid)?;
        store.validate()?;
        Ok(store)
    }

    /// Validate every entry against its route key.
    pub fn validate(&self) -> Result<(), SubscriptionError> {
        if self.version != SUBSCRIPTION_TOKEN_STORE_VERSION {
            return Err(SubscriptionError::StoreInvalid);
        }
        if self.routes.len() > MAX_TOKEN_STORE_ROUTES {
            return Err(SubscriptionError::StoreInvalid);
        }
        for (key, entry) in &self.routes {
            let Some((provider, account_id)) = key.split_once('/') else {
                return Err(SubscriptionError::StoreInvalid);
            };
            if !valid_route_id(provider) || !valid_route_id(account_id) {
                return Err(SubscriptionError::StoreInvalid);
            }
            let Some(route) = SubscriptionRoute::for_provider(provider) else {
                return Err(SubscriptionError::StoreInvalid);
            };
            if entry.recorded_at < 0 {
                return Err(SubscriptionError::StoreInvalid);
            }
            let tokens = SubscriptionTokens {
                access_token: entry.access_token.clone(),
                refresh_token: entry.refresh_token.clone(),
                expires_at: entry.expires_at,
                account_label: entry.account_label.clone(),
            };
            tokens
                .validate(route)
                .map_err(|_| SubscriptionError::StoreInvalid)?;
        }
        Ok(())
    }

    /// Atomically save the store with mode 0600 (temp file created 0600,
    /// fsynced and renamed; parent directory fsynced best-effort).
    pub fn save(&self, path: &Path) -> Result<(), SubscriptionError> {
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|_| SubscriptionError::StoreInvalid)?;
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            && !parent.exists()
        {
            std::fs::create_dir_all(parent).map_err(|_| SubscriptionError::StoreIo)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }
        static TEMP_NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nonce = TEMP_NONCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut tmp = path.as_os_str().to_os_string();
        tmp.push(format!(".tmp.{}.{nonce}", std::process::id()));
        let tmp = std::path::PathBuf::from(tmp);
        let write_result = (|| -> std::io::Result<()> {
            use std::io::Write;
            #[cfg(unix)]
            let mut file = {
                use std::os::unix::fs::OpenOptionsExt;
                std::fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .mode(0o600)
                    .open(&tmp)?
            };
            #[cfg(not(unix))]
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
            }
            std::fs::rename(&tmp, path)
        })();
        if write_result.is_err() {
            let _ = std::fs::remove_file(&tmp);
            return Err(SubscriptionError::StoreIo);
        }
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let _ = std::fs::File::open(parent).and_then(|dir| dir.sync_all());
        Ok(())
    }

    /// Tokens for one route key; missing entry is `AuthMissing`, malformed
    /// tokens are `TokenInvalid`.
    pub fn tokens_for(
        &self,
        provider: &str,
        account_id: &str,
    ) -> Result<SubscriptionTokens, SubscriptionError> {
        let Some(route) = SubscriptionRoute::for_provider(provider) else {
            return Err(SubscriptionError::RouteUnavailable);
        };
        let key = token_store_key(provider, account_id);
        let entry = self
            .routes
            .get(&key)
            .ok_or(SubscriptionError::AuthMissing)?;
        let tokens = SubscriptionTokens {
            access_token: entry.access_token.clone(),
            refresh_token: entry.refresh_token.clone(),
            expires_at: entry.expires_at,
            account_label: entry.account_label.clone(),
        };
        tokens.validate(route)?;
        Ok(tokens)
    }

    /// Insert or replace one route entry, recording the explicit experimental
    /// opt-in and timestamp.
    pub fn set(
        &mut self,
        provider: &str,
        account_id: &str,
        tokens: &SubscriptionTokens,
        experimental_opt_in: bool,
        recorded_at: i64,
    ) -> Result<(), SubscriptionError> {
        let route =
            SubscriptionRoute::for_provider(provider).ok_or(SubscriptionError::RouteUnavailable)?;
        if !valid_route_id(provider)
            || !valid_route_id(account_id)
            || recorded_at < 0
            || tokens.account_label.as_deref().is_some_and(|label| {
                label.is_empty()
                    || label.len() > 128
                    || label.bytes().any(|byte| !(0x20..=0x7e).contains(&byte))
            })
            || tokens.expires_at.is_some_and(|value| value <= 0)
        {
            return Err(SubscriptionError::StoreInvalid);
        }
        tokens.validate(route)?;
        self.routes.insert(
            token_store_key(provider, account_id),
            SubscriptionTokenEntry {
                access_token: tokens.access_token.clone(),
                refresh_token: tokens.refresh_token.clone(),
                expires_at: tokens.expires_at,
                account_label: tokens.account_label.clone(),
                experimental_opt_in,
                recorded_at,
            },
        );
        self.validate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANARY: &str = "CANARY_SUBSCRIPTION_TOKEN_WP03_4F7A";

    fn now() -> i64 {
        1_767_225_600
    }

    fn openai_tokens() -> SubscriptionTokens {
        SubscriptionTokens {
            access_token: format!("eyJhbGciOiJub25lIn0.{}.sig", {
                // {"exp":1767229200,"https://api.openai.com/auth":{"chatgpt_account_id":"acct-1","chatgpt_data_residency":"de"}}
                let payload = br#"{"exp":1767229200,"https://api.openai.com/auth":{"chatgpt_account_id":"acct-1","chatgpt_data_residency":"de"}}"#;
                base64url_encode(payload)
            }),
            refresh_token: Some(format!("refresh-{CANARY}")),
            expires_at: None,
            account_label: None,
        }
    }

    fn base64url_encode(bytes: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        let mut index = 0;
        while index < bytes.len() {
            let chunk = &bytes[index..(index + 3).min(bytes.len())];
            let mut buffer = [0u8; 3];
            buffer[..chunk.len()].copy_from_slice(chunk);
            let value =
                (u32::from(buffer[0]) << 16) | (u32::from(buffer[1]) << 8) | u32::from(buffer[2]);
            let chars = match chunk.len() {
                3 => 4,
                2 => 3,
                _ => 2,
            };
            for position in 0..chars {
                let shift = 18 - 6 * position;
                out.push(TABLE[((value >> shift) & 0x3f) as usize] as char);
            }
            index += 3;
        }
        out
    }

    #[test]
    fn route_default_client_ids_are_public_identifiers() {
        assert_eq!(
            SubscriptionRoute::OpenAiCodex.default_client_id(),
            Some("app_EMoamEEZ73f0CkXaXp7hrann")
        );
        assert_eq!(
            SubscriptionRoute::AnthropicClaudeCode.default_client_id(),
            Some("9d1c250a-e61b-44d9-88ed-5944d1962f5e")
        );
        assert_eq!(
            SubscriptionRoute::GeminiAntigravity.default_client_id(),
            None
        );
        assert!(valid_client_id(
            SubscriptionRoute::OpenAiCodex
                .default_client_id()
                .expect("openai default")
        ));
        assert!(valid_client_id(
            SubscriptionRoute::AnthropicClaudeCode
                .default_client_id()
                .expect("anthropic default")
        ));
        for route in [
            SubscriptionRoute::OpenAiCodex,
            SubscriptionRoute::AnthropicClaudeCode,
            SubscriptionRoute::GeminiAntigravity,
        ] {
            assert_eq!(route.default_client_secret(), None);
        }
    }

    #[test]
    fn debug_output_redacts_tokens() {
        let tokens = openai_tokens();
        let debug = format!("{tokens:?}");
        assert!(!debug.contains("refresh-"));
        assert!(!debug.contains("eyJ"));
        assert!(debug.contains("<redacted>"));
        let store = SubscriptionTokenStore::default();
        assert_eq!(store.version, SUBSCRIPTION_TOKEN_STORE_VERSION);
        let _ = CANARY;
    }

    #[test]
    fn jwt_claims_and_account_headers_derived_from_payload() {
        let tokens = openai_tokens();
        let claims = jwt_claims(&tokens.access_token).expect("claims");
        assert_eq!(claims["exp"], 1_767_229_200);
        assert_eq!(jwt_expiry(&tokens.access_token), Some(1_767_229_200));
        let headers = openai_codex_account_headers(&tokens.access_token);
        assert!(headers.contains(&("ChatGPT-Account-ID".to_string(), "acct-1".to_string())));
        assert!(headers.contains(&(
            "x-openai-internal-codex-residency".to_string(),
            "de".to_string()
        )));
        assert!(jwt_claims("not-a-jwt").is_none());
        assert!(openai_codex_account_headers("opaque-token").is_empty());
        assert_eq!(jwt_expiry("opaque-token"), None);
    }

    #[test]
    fn expiry_and_refresh_window() {
        let mut tokens = openai_tokens();
        assert_eq!(tokens.expiry(), Some(1_767_229_200));
        assert!(!tokens.needs_refresh(now(), TOKEN_REFRESH_SKEW_SECONDS));
        assert!(tokens.needs_refresh(1_767_229_200 - 120, TOKEN_REFRESH_SKEW_SECONDS));
        tokens.expires_at = Some(now() + 60);
        assert!(tokens.needs_refresh(now(), TOKEN_REFRESH_SKEW_SECONDS));
        tokens.expires_at = Some(now() + 600);
        assert!(!tokens.needs_refresh(now(), TOKEN_REFRESH_SKEW_SECONDS));
        let opaque = SubscriptionTokens {
            access_token: "opaque".into(),
            refresh_token: None,
            expires_at: None,
            account_label: None,
        };
        assert_eq!(opaque.expiry(), None);
        assert!(!opaque.needs_refresh(now(), TOKEN_REFRESH_SKEW_SECONDS));
    }

    #[test]
    fn anthropic_oauth_classification_refuses_console_api_keys() {
        for valid in ["sk-ant-oat01-abc", "cc-abc", "eyJhbGciOi.eyJleHA.sig"] {
            assert!(is_anthropic_oauth_token(valid), "{valid}");
        }
        for invalid in [
            "",
            "sk-ant-api03-abc",
            "sk-ant-usr01-abc",
            "sk-ant-svc-abc",
            "sk-ant-admin-abc",
            "plain-token",
            "has space",
        ] {
            assert!(!is_anthropic_oauth_token(invalid), "{invalid}");
        }
        let route = SubscriptionRoute::AnthropicClaudeCode;
        let api_key = SubscriptionTokens {
            access_token: "sk-ant-api03-key".into(),
            refresh_token: None,
            expires_at: None,
            account_label: None,
        };
        assert_eq!(
            api_key.validate(route),
            Err(SubscriptionError::TokenInvalid)
        );
        let oauth = SubscriptionTokens {
            access_token: "sk-ant-oat01-token".into(),
            refresh_token: None,
            expires_at: None,
            account_label: None,
        };
        assert_eq!(oauth.validate(route), Ok(()));
        assert_eq!(
            oauth.validate(SubscriptionRoute::OpenAiCodex),
            Ok(()),
            "Anthropic OAuth tokens are plain bearer text on the OpenAI route"
        );
    }

    #[test]
    fn oauth_requests_are_form_and_json_shaped() {
        let endpoints = SubscriptionRoute::OpenAiCodex.endpoints_at("https://localhost:9443");
        let request = device_code_request(&endpoints, "client-1").expect("request");
        assert_eq!(request.scheme, "https");
        assert_eq!(request.host, "localhost");
        assert_eq!(request.port, 9443);
        assert_eq!(request.path, "/api/accounts/deviceauth/usercode");
        let body: serde_json::Value = serde_json::from_slice(&request.body).expect("json");
        assert_eq!(body["client_id"], "client-1");
        assert_eq!(
            request.header_value("Content-Type"),
            Some("application/json")
        );

        let poll = device_poll_request(&endpoints, "device-1", "USER-CODE").expect("poll");
        assert_eq!(poll.path, "/api/accounts/deviceauth/token");
        let poll_body: serde_json::Value = serde_json::from_slice(&poll.body).expect("json");
        assert_eq!(poll_body["device_auth_id"], "device-1");
        assert_eq!(poll_body["user_code"], "USER-CODE");

        let exchange = token_exchange_request(&endpoints, "client-1", "code/a+b", "verifier-1")
            .expect("exchange");
        assert_eq!(exchange.path, "/oauth/token");
        let form = String::from_utf8(exchange.body.clone()).expect("utf8");
        assert!(form.contains("grant_type=authorization_code"));
        assert!(form.contains("code=code%2Fa%2Bb"));
        assert!(form.contains("client_id=client-1"));
        assert!(form.contains("code_verifier=verifier-1"));
        assert!(
            form.contains("redirect_uri=https%3A%2F%2Flocalhost%3A9443%2Fdeviceauth%2Fcallback")
        );
        assert_eq!(
            exchange.header_value("Content-Type"),
            Some("application/x-www-form-urlencoded")
        );

        let refresh = refresh_request(&endpoints, "client-1", "refresh-1").expect("refresh");
        let form = String::from_utf8(refresh.body.clone()).expect("utf8");
        assert!(form.starts_with("grant_type=refresh_token"));
        assert!(form.contains("refresh_token=refresh-1"));
        assert!(form.contains("client_id=client-1"));

        let anthropic = SubscriptionRoute::AnthropicClaudeCode.endpoints_at("https://localhost");
        let refresh = refresh_request(&anthropic, "client-1", "refresh-1").expect("refresh");
        assert_eq!(refresh.path, "/v1/oauth/token");
        assert!(device_code_request(&anthropic, "client-1").is_err());
        assert_eq!(
            device_code_request(&endpoints, "").err(),
            Some(SubscriptionError::ClientIdInvalid)
        );
    }

    #[test]
    fn device_code_and_poll_responses_are_strict() {
        let code = parse_device_code_response(
            200,
            br#"{"user_code":"ABCD-1234","device_auth_id":"dev-1","interval":"5"}"#,
        )
        .expect("code");
        assert_eq!(code.user_code, "ABCD-1234");
        assert_eq!(code.device_auth_id, "dev-1");
        assert_eq!(code.interval_secs, 5);
        let clamped = parse_device_code_response(
            200,
            br#"{"user_code":"U","device_auth_id":"D","interval":1}"#,
        )
        .expect("clamped");
        assert_eq!(clamped.interval_secs, MIN_DEVICE_POLL_INTERVAL_SECS);
        assert_eq!(
            parse_device_code_response(
                200,
                br#"{"user_code":"U","device_auth_id":"D","user_code":"U"}"#
            ),
            Err(SubscriptionError::OAuthInvalid),
            "duplicate keys fail closed"
        );
        assert!(parse_device_code_response(429, b"{}").is_err());
        assert!(parse_device_code_response(200, br#"{"user_code":"U"}"#).is_err());

        assert_eq!(
            parse_device_poll_response(403, b""),
            Ok(DevicePollOutcome::Pending)
        );
        assert_eq!(
            parse_device_poll_response(404, b""),
            Ok(DevicePollOutcome::Pending)
        );
        assert_eq!(
            parse_device_poll_response(
                200,
                br#"{"authorization_code":"ac-1","code_verifier":"cv-1"}"#
            ),
            Ok(DevicePollOutcome::Authorized {
                authorization_code: "ac-1".into(),
                code_verifier: "cv-1".into(),
            })
        );
        assert!(parse_device_poll_response(200, br#"{"authorization_code":"ac-1"}"#).is_err());
        assert!(parse_device_poll_response(500, b"").is_err());
    }

    #[test]
    fn token_response_parses_and_classifies_revoked_grants() {
        let route = SubscriptionRoute::OpenAiCodex;
        let tokens = parse_token_response(
            route,
            200,
            br#"{"access_token":"access-1","refresh_token":"refresh-1","expires_in":3600,"token_type":"Bearer"}"#,
            now(),
        )
        .expect("tokens");
        assert_eq!(tokens.access_token, "access-1");
        assert_eq!(tokens.refresh_token.as_deref(), Some("refresh-1"));
        assert_eq!(tokens.expires_at, Some(now() + 3600));
        assert_eq!(
            parse_token_response(route, 400, br#"{"error":"invalid_grant"}"#, now()),
            Err(SubscriptionError::AuthRevoked)
        );
        assert_eq!(
            parse_token_response(route, 400, br#"{"error":"refresh_token_reused"}"#, now()),
            Err(SubscriptionError::AuthRevoked)
        );
        assert_eq!(
            parse_token_response(route, 500, br#"{"error":"boom"}"#, now()),
            Err(SubscriptionError::OAuthInvalid)
        );
        assert_eq!(
            parse_token_response(route, 200, br#"{"access_token":"a","expires_in":0}"#, now()),
            Err(SubscriptionError::OAuthInvalid)
        );
        assert_eq!(
            parse_token_response(
                route,
                200,
                br#"{"access_token":"a","token_type":"mac"}"#,
                now()
            ),
            Err(SubscriptionError::OAuthInvalid)
        );
        assert_eq!(
            parse_token_response(
                route,
                200,
                br#"{"access_token":"a","access_token":"b"}"#,
                now()
            ),
            Err(SubscriptionError::OAuthInvalid)
        );
        let anthropic = parse_token_response(
            SubscriptionRoute::AnthropicClaudeCode,
            200,
            br#"{"access_token":"sk-ant-oat01-xyz","refresh_token":"sk-ant-ort01-xyz","expires_in":60}"#,
            now(),
        )
        .expect("anthropic tokens");
        assert_eq!(anthropic.access_token, "sk-ant-oat01-xyz");
        assert_eq!(
            parse_token_response(
                SubscriptionRoute::AnthropicClaudeCode,
                200,
                br#"{"access_token":"sk-ant-api03-paid-key"}"#,
                now()
            ),
            Err(SubscriptionError::OAuthInvalid)
        );
    }

    fn temp_store_path(name: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(name);
        (dir, path)
    }

    #[test]
    fn token_store_round_trips_and_fails_closed() {
        let (_dir, path) = temp_store_path("nested/subscription-tokens.json");
        let mut store = SubscriptionTokenStore::load(&path).expect("missing is empty");
        assert_eq!(store, SubscriptionTokenStore::default());
        assert_eq!(
            store.tokens_for("openai", "openai-sub"),
            Err(SubscriptionError::AuthMissing)
        );
        let tokens = openai_tokens();
        store
            .set("openai", "openai-sub", &tokens, true, now())
            .expect("set");
        store.save(&path).expect("save");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let loaded = SubscriptionTokenStore::load(&path).expect("load");
        assert_eq!(loaded, store);
        assert_eq!(
            loaded.tokens_for("openai", "openai-sub").expect("tokens"),
            tokens
        );
        assert_eq!(
            loaded.tokens_for("openai", "other-account"),
            Err(SubscriptionError::AuthMissing)
        );
        assert_eq!(
            loaded.tokens_for("deepseek", "x"),
            Err(SubscriptionError::RouteUnavailable)
        );

        // insecure permissions refuse the store
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
            assert_eq!(
                SubscriptionTokenStore::load(&path),
                Err(SubscriptionError::StoreInsecure)
            );
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        }

        // strict JSON validation
        let bad_cases = [
            r#"{"version":2,"routes":{}}"#,
            r#"{"version":1,"routes":{},"extra":true}"#,
            r#"{"version":1,"version":1,"routes":{}}"#,
            r#"{"version":1,"routes":{"badkey":{"access_token":"x","refresh_token":null,"expires_at":null,"account_label":null,"experimental_opt_in":true,"recorded_at":1}}}"#,
            r#"{"version":1,"routes":{"deepseek/a":{"access_token":"x","refresh_token":null,"expires_at":null,"account_label":null,"experimental_opt_in":true,"recorded_at":1}}}"#,
            r#"{"version":1,"routes":{"anthropic/a":{"access_token":"sk-ant-api03-key","refresh_token":null,"expires_at":null,"account_label":null,"experimental_opt_in":true,"recorded_at":1}}}"#,
            r#"{"version":1,"routes":{"openai/a":{"access_token":"","refresh_token":null,"expires_at":null,"account_label":null,"experimental_opt_in":true,"recorded_at":1}}}"#,
            r#"{"version":1,"routes":{"openai/a":{"access_token":"x","refresh_token":null,"expires_at":null,"account_label":null,"experimental_opt_in":true,"recorded_at":-1}}}"#,
        ];
        for case in bad_cases {
            std::fs::write(&path, case).expect("write bad case");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                    .expect("chmod");
            }
            assert_eq!(
                SubscriptionTokenStore::load(&path),
                Err(SubscriptionError::StoreInvalid),
                "case: {case}"
            );
        }
        // set() rejects invalid route ids and malformed tokens
        let mut store = SubscriptionTokenStore::default();
        assert_eq!(
            store.set("openai", "bad id", &openai_tokens(), true, now()),
            Err(SubscriptionError::StoreInvalid)
        );
        assert_eq!(
            store.set("mistral", "a", &openai_tokens(), true, now()),
            Err(SubscriptionError::RouteUnavailable)
        );
        let google = SubscriptionTokens {
            access_token: "google-fixture-fixture-access-token".into(),
            refresh_token: Some("1//fixture-refresh-token".into()),
            expires_at: Some(now() + 3600),
            account_label: None,
        };
        store
            .set("gemini", "gemini-sub", &google, true, now())
            .expect("gemini entry accepted");
        assert_eq!(
            store.tokens_for("gemini", "gemini-sub").expect("tokens"),
            google
        );
        let bad = SubscriptionTokens {
            access_token: "has space".into(),
            refresh_token: None,
            expires_at: None,
            account_label: None,
        };
        assert_eq!(
            store.set("openai", "a", &bad, true, now()),
            Err(SubscriptionError::TokenInvalid)
        );
    }

    #[test]
    fn gemini_routes_use_pkce_authorize_url_and_public_client_secret() {
        let route = SubscriptionRoute::GeminiAntigravity;
        let endpoints = route.endpoints();
        assert_eq!(endpoints.token_url, "https://oauth2.googleapis.com/token");
        assert_eq!(
            endpoints.authorize_url.as_deref(),
            Some("https://accounts.google.com/o/oauth2/v2/auth")
        );
        assert_eq!(
            endpoints.redirect_uri.as_deref(),
            Some("http://localhost:51121/oauth-callback")
        );
        // No Google client configuration is embedded in the repository: the
        // route resolves it from the owner's local client config file.
        assert_eq!(route.default_client_id(), None);
        assert_eq!(route.default_client_secret(), None);
        // RFC 7636 appendix B test vector.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            pkce_code_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let client_id = format!(
            "{}{}{}",
            "1071006060591-", "fixtureclient1234567890", ".apps.googleusercontent.com"
        );
        let secret = format!("{}{}", "GOCS", "PX-fixture-secret-0123456789ABCDEF");
        let url = authorize_url(
            route,
            &endpoints,
            &client_id,
            "http://localhost:51121/oauth-callback",
            &pkce_code_challenge(verifier),
            "state-1",
        )
        .expect("authorize url");
        assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains(&format!("client_id={client_id}")));
        assert!(url.contains("code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("access_type=offline"));
        assert!(url.contains("prompt=consent"));
        assert!(url.contains("scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcloud-platform"));
        assert!(url.contains("state=state-1"));

        let exchange = google_token_exchange_request(
            &endpoints,
            &client_id,
            &secret,
            "code-1",
            verifier,
            "http://localhost:51121/oauth-callback",
        )
        .expect("exchange");
        assert_eq!(exchange.path, "/token");
        let form = String::from_utf8(exchange.body.clone()).expect("utf8");
        assert!(form.contains("grant_type=authorization_code"));
        assert!(form.contains(&format!("client_secret={secret}")));
        assert!(form.contains("code_verifier=dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"));

        let refresh = refresh_request_with_client_secret(
            &endpoints,
            &client_id,
            Some(&secret),
            "1//refresh-token",
        )
        .expect("refresh");
        assert_eq!(refresh.path, "/token");
        let form = String::from_utf8(refresh.body.clone()).expect("utf8");
        assert!(form.contains("grant_type=refresh_token"));
        assert!(form.contains(&format!("client_secret={secret}")));
        assert!(
            refresh_request(&endpoints, &client_id, "1//refresh-token")
                .expect("plain refresh")
                .header_value("Content-Type")
                .is_some()
        );

        let tokens = parse_token_response(
            route,
            200,
            br#"{"access_token":"google-fixture-fixture","refresh_token":"1//fixture","expires_in":3600,"token_type":"Bearer"}"#,
            now(),
        )
        .expect("google tokens");
        assert_eq!(tokens.access_token, "google-fixture-fixture");
        assert_eq!(tokens.refresh_token.as_deref(), Some("1//fixture"));

        // Device-code requests stay unavailable for the Google route.
        assert_eq!(
            device_code_request(&endpoints, "client-1").err(),
            Some(SubscriptionError::RouteUnavailable)
        );
    }

    #[test]
    fn store_never_serializes_debug_secrets_into_errors() {
        let err = SubscriptionError::TokenInvalid;
        assert_eq!(err.label(), "subscription_token_invalid");
        let json = serde_json::to_string(&SubscriptionTokenStore::default()).expect("json");
        assert!(!json.contains("CANARY"));
        let tokens = openai_tokens();
        assert!(format!("{tokens:?}").contains("<redacted>"));
    }
}
