//! Experimental Gemini / Antigravity Cloud Code inference support (ADR 0009,
//! Round 20 Q265): `v1internal:loadCodeAssist` project discovery and the
//! strict response parser used by the explicit `live-smoke` command.
//!
//! The inference wire family itself lives in `adapters.rs`
//! (`WireFamily::GeminiCloudCode` / `ProviderAdapter::gemini_antigravity_subscription`).
//! All traffic remains fixture/loopback-only until a separately owner-executed
//! live smoke run; this module never logs or returns a credential.

use serde_json::{Value, json};
use synapbench_core::live::strict_json_without_duplicate_keys;

use crate::subscription::{MAX_TOKEN_BYTES, SubscriptionError};
use crate::transport::{HttpRequest, split_base_url};

/// Production Cloud Code Assist control-plane base URL.
pub const GEMINI_CLOUDCODE_BASE_URL: &str = "https://cloudcode-pa.googleapis.com";
/// Project-discovery path of the Cloud Code Assist control plane.
pub const GEMINI_CLOUDCODE_LOAD_CODE_ASSIST_PATH: &str = "/v1internal:loadCodeAssist";
/// Streaming inference path of the Cloud Code Assist data plane.
pub const GEMINI_CLOUDCODE_STREAM_PATH: &str = "/v1internal:streamGenerateContent?alt=sse";

/// Non-streaming Cloud Code generate endpoint on the same base URL.
pub const GEMINI_CLOUDCODE_GENERATE_PATH: &str = "/v1internal:generateContent";
/// Harness-emulation User-Agent of the Antigravity / Cloud Code client (never a
/// credential; the same UA is used by the owner's local TokenApp client).
pub const GEMINI_CLOUDCODE_USER_AGENT: &str = "antigravity/cli/1.5.18";
/// Request-envelope `requestType` value of the documented Cloud Code call.
pub const GEMINI_CLOUDCODE_REQUEST_TYPE: &str = "agent";
/// Request-envelope `userAgent` value of the documented Cloud Code call.
pub const GEMINI_CLOUDCODE_USER_AGENT_FIELD: &str = "antigravity";
/// Maximum accepted Cloud Code project id length.
pub const GEMINI_CLOUDCODE_MAX_PROJECT_BYTES: usize = 64;
/// Maximum accepted request id length in the Cloud Code envelope.
pub const GEMINI_CLOUDCODE_MAX_REQUEST_ID_BYTES: usize = 96;

/// A Cloud Code project id is a bounded ASCII token (`[A-Za-z0-9._-]`).
pub fn valid_cloudcode_project(project: &str) -> bool {
    !project.is_empty()
        && project.len() <= GEMINI_CLOUDCODE_MAX_PROJECT_BYTES
        && project
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Fixed request body of `POST /v1internal:loadCodeAssist`.
pub fn load_code_assist_body() -> Value {
    json!({
        "metadata": {
            "ideType": "ANTIGRAVITY",
            "ideName": "antigravity",
            "extensionName": "antigravity",
            "locale": "en"
        }
    })
}

fn valid_access_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_TOKEN_BYTES
        && token.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

/// Build the Cloud Code project-discovery request over the existing transport
/// abstraction. `base_url` is the production Cloud Code base or a loopback
/// fixture base URL.
pub fn load_code_assist_request(
    base_url: &str,
    access_token: &str,
) -> Result<HttpRequest, SubscriptionError> {
    if !valid_access_token(access_token) {
        return Err(SubscriptionError::TokenInvalid);
    }
    let base = base_url.trim_end_matches('/');
    let (scheme, host, port, prefix) =
        split_base_url(base).map_err(|_| SubscriptionError::RouteUnavailable)?;
    let path = format!("{prefix}{GEMINI_CLOUDCODE_LOAD_CODE_ASSIST_PATH}");
    let body = serde_json::to_vec(&load_code_assist_body())
        .map_err(|_| SubscriptionError::OAuthInvalid)?;
    let mut request = HttpRequest::post(host, port, path, body);
    request.scheme = scheme;
    request
        .headers
        .retain(|(name, _)| !name.eq_ignore_ascii_case("content-type"));
    request
        .headers
        .push(("Content-Type".to_string(), "application/json".to_string()));
    request
        .headers
        .push(("Accept".to_string(), "application/json".to_string()));
    request.headers.push((
        "User-Agent".to_string(),
        GEMINI_CLOUDCODE_USER_AGENT.to_string(),
    ));
    request.headers.push((
        "Authorization".to_string(),
        format!("Bearer {access_token}"),
    ));
    Ok(request)
}

/// Parse a `v1internal:loadCodeAssist` response and return the non-empty
/// `cloudaicompanionProject` id. Every failure maps to a fixed label and no
/// response body is ever echoed.
///
/// * non-2xx: HTTP 401 -> `subscription_auth_revoked`, anything else (403, 404,
///   429, 5xx, ...) -> `subscription_route_unavailable`.
/// * 2xx with malformed JSON, duplicate keys or non-UTF-8 -> `subscription_oauth_invalid`.
/// * 2xx JSON without a valid non-empty `cloudaicompanionProject` string ->
///   `subscription_project_unavailable` (no invented default project).
pub fn parse_load_code_assist_response(
    status: u16,
    body: &[u8],
) -> Result<String, SubscriptionError> {
    if !(200..300).contains(&status) {
        return Err(match status {
            401 => SubscriptionError::AuthRevoked,
            _ => SubscriptionError::RouteUnavailable,
        });
    }
    let text = std::str::from_utf8(body).map_err(|_| SubscriptionError::OAuthInvalid)?;
    if !strict_json_without_duplicate_keys(text) {
        return Err(SubscriptionError::OAuthInvalid);
    }
    let value: Value = serde_json::from_str(text).map_err(|_| SubscriptionError::OAuthInvalid)?;
    let project = value
        .get("cloudaicompanionProject")
        .and_then(Value::as_str)
        .ok_or(SubscriptionError::ProjectUnavailable)?;
    if !valid_cloudcode_project(project) {
        return Err(SubscriptionError::ProjectUnavailable);
    }
    Ok(project.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_code_assist_request_is_documented_and_bounded() {
        let request =
            load_code_assist_request("https://cloudcode-pa.googleapis.com", "fixture-access")
                .expect("request");
        assert_eq!(request.scheme, "https");
        assert_eq!(request.host, "cloudcode-pa.googleapis.com");
        assert_eq!(request.port, 443);
        assert_eq!(request.path, "/v1internal:loadCodeAssist");
        assert_eq!(
            request.header_value("authorization"),
            Some("Bearer fixture-access")
        );
        assert_eq!(
            request.header_value("user-agent"),
            Some(GEMINI_CLOUDCODE_USER_AGENT)
        );
        assert_eq!(request.header_value("accept"), Some("application/json"));
        assert_eq!(
            request.header_value("content-type"),
            Some("application/json")
        );
        let body: Value = serde_json::from_slice(&request.body).expect("json");
        assert_eq!(
            body["metadata"]["ideType"],
            Value::String("ANTIGRAVITY".into())
        );
        assert_eq!(
            body["metadata"]["ideName"],
            Value::String("antigravity".into())
        );
        assert_eq!(
            body["metadata"]["extensionName"],
            Value::String("antigravity".into())
        );
        assert_eq!(body["metadata"]["locale"], Value::String("en".into()));
        assert_eq!(body.as_object().map(|m| m.len()), Some(1));
    }

    #[test]
    fn load_code_assist_request_refuses_bad_token_and_base() {
        assert_eq!(
            load_code_assist_request("https://cloudcode-pa.googleapis.com", ""),
            Err(SubscriptionError::TokenInvalid)
        );
        assert_eq!(
            load_code_assist_request("https://cloudcode-pa.googleapis.com", "bad\r\ntoken"),
            Err(SubscriptionError::TokenInvalid)
        );
        assert_eq!(
            load_code_assist_request("not-a-url", "fixture-access"),
            Err(SubscriptionError::RouteUnavailable)
        );
        // Loopback fixture base keeps the documented path suffix.
        let loopback = load_code_assist_request("http://127.0.0.1:9999/", "fixture-access")
            .expect("loopback request");
        assert_eq!(loopback.scheme, "http");
        assert_eq!(loopback.port, 9999);
        assert_eq!(loopback.path, "/v1internal:loadCodeAssist");
    }

    #[test]
    fn load_code_assist_response_is_strict_and_fail_closed() {
        assert_eq!(
            parse_load_code_assist_response(
                200,
                br#"{"cloudaicompanionProject":"fixture-project-1"}"#
            ),
            Ok("fixture-project-1".to_string())
        );
        assert_eq!(
            parse_load_code_assist_response(401, br#"{"error":"unauthorized"}"#),
            Err(SubscriptionError::AuthRevoked)
        );
        assert_eq!(
            parse_load_code_assist_response(403, br#"{"error":"blocked"}"#),
            Err(SubscriptionError::RouteUnavailable)
        );
        assert_eq!(
            parse_load_code_assist_response(404, b""),
            Err(SubscriptionError::RouteUnavailable)
        );
        assert_eq!(
            parse_load_code_assist_response(500, br#"{"error":"internal"}"#),
            Err(SubscriptionError::RouteUnavailable)
        );
        assert_eq!(
            parse_load_code_assist_response(200, b"not json"),
            Err(SubscriptionError::OAuthInvalid)
        );
        assert_eq!(
            parse_load_code_assist_response(
                200,
                br#"{"cloudaicompanionProject":"a","cloudaicompanionProject":"b"}"#
            ),
            Err(SubscriptionError::OAuthInvalid)
        );
        assert_eq!(
            parse_load_code_assist_response(200, br#"{"tier":"free"}"#),
            Err(SubscriptionError::ProjectUnavailable)
        );
        assert_eq!(
            parse_load_code_assist_response(200, br#"{"cloudaicompanionProject":""}"#),
            Err(SubscriptionError::ProjectUnavailable)
        );
        assert_eq!(
            parse_load_code_assist_response(200, br#"{"cloudaicompanionProject":42}"#),
            Err(SubscriptionError::ProjectUnavailable)
        );
        assert_eq!(
            parse_load_code_assist_response(
                200,
                br#"{"cloudaicompanionProject":"bad project id"}"#
            ),
            Err(SubscriptionError::ProjectUnavailable)
        );
        assert_eq!(
            parse_load_code_assist_response(200, b"\xff\xfe"),
            Err(SubscriptionError::OAuthInvalid)
        );
    }
}
