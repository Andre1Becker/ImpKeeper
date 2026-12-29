//! WP03 opt-in plan-quota usage probe (Round 29 Q334, beta C4, ADR 0199).
//!
//! The probe is denied by default: a call needs the explicit probe opt-in and
//! a valid live-call route rule in subscription mode, then a per-route interval
//! check on the injected clock. It builds the recorded usage request of one
//! experimental subscription route over the existing `Transport` boundary and
//! classifies the outcome as `reported`, `unsupported`, `unknown` or `stale`.
//! Unknown, unsupported and stale readings never carry a zero value and never
//! invent a reset; the strict parser in [`crate::quota_usage`] is reused
//! unchanged. No credential is resolved inside this module and no socket is
//! opened on any refusal path.

use std::collections::BTreeMap;

use impkeeper_core::clock::Clock;
use impkeeper_core::live::{LiveRouteKey, RouteBillingMode};
use impkeeper_core::quota::{
    MIN_PLAN_QUOTA_PROBE_INTERVAL_SECONDS, PlanQuotaProbeDenied, PlanQuotaProbePolicy,
    PlanQuotaReadingClass, plan_quota_reading_is_stale,
};

use crate::gemini_cloudcode::{GEMINI_CLOUDCODE_USER_AGENT, valid_cloudcode_project};
use crate::quota_usage::{
    MAX_PLAN_QUOTA_USAGE_PAYLOAD_BYTES, PlanQuotaUsageError, PlanQuotaUsageObservation,
    parse_subscription_quota_usage,
};
use crate::subscription::{
    ANTHROPIC_USAGE_BETA, ANTHROPIC_VERSION, CLAUDE_CODE_USER_AGENT, MAX_TOKEN_BYTES,
    SubscriptionError, SubscriptionRoute, openai_codex_account_headers,
};
use crate::transport::{HttpRequest, Transport, split_base_url};

/// Fixed failure label of a probe that reached the transport and failed.
pub const PROBE_TRANSPORT_FAILURE_LABEL: &str = "quota_probe_transport";
/// Fixed failure label of a non-2xx probe response.
pub const PROBE_HTTP_STATUS_FAILURE_LABEL: &str = "quota_probe_http_status";

/// Validation of the OAuth access token shape reused from the Cloud Code
/// request builder: bounded printable token text, never logged.
fn valid_access_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_TOKEN_BYTES
        && token.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

/// Build the recorded plan-quota usage request of a subscription route over the
/// existing transport boundary. `base_url` is the production usage base URL or
/// a loopback fixture base; `cloudcode_project` is required for
/// Gemini/Antigravity only (the `cloudaicompanionProject` id from
/// `loadCodeAssist`). No socket is opened here.
pub fn plan_quota_usage_request(
    route: SubscriptionRoute,
    base_url: &str,
    access_token: &str,
    cloudcode_project: Option<&str>,
) -> Result<HttpRequest, SubscriptionError> {
    if !valid_access_token(access_token) {
        return Err(SubscriptionError::TokenInvalid);
    }
    let base = base_url.trim_end_matches('/');
    let (scheme, host, port, prefix) =
        split_base_url(base).map_err(|_| SubscriptionError::RouteUnavailable)?;
    let path = format!("{prefix}{}", route.usage_path());
    match route {
        SubscriptionRoute::OpenAiCodex => {
            let mut request = HttpRequest::get(host, port, path);
            request.scheme = scheme;
            request.headers.push((
                "Authorization".to_string(),
                format!("Bearer {access_token}"),
            ));
            request
                .headers
                .extend(openai_codex_account_headers(access_token));
            request.max_response_bytes = MAX_PLAN_QUOTA_USAGE_PAYLOAD_BYTES;
            Ok(request)
        }
        SubscriptionRoute::AnthropicClaudeCode => {
            let mut request = HttpRequest::get(host, port, path);
            request.scheme = scheme;
            request.headers.push((
                "Authorization".to_string(),
                format!("Bearer {access_token}"),
            ));
            request.headers.push((
                "anthropic-beta".to_string(),
                ANTHROPIC_USAGE_BETA.to_string(),
            ));
            request.headers.push((
                "anthropic-version".to_string(),
                ANTHROPIC_VERSION.to_string(),
            ));
            request
                .headers
                .push(("User-Agent".to_string(), CLAUDE_CODE_USER_AGENT.to_string()));
            request.max_response_bytes = MAX_PLAN_QUOTA_USAGE_PAYLOAD_BYTES;
            Ok(request)
        }
        SubscriptionRoute::GeminiAntigravity => {
            let project = cloudcode_project.ok_or(SubscriptionError::ProjectUnavailable)?;
            if !valid_cloudcode_project(project) {
                return Err(SubscriptionError::ProjectUnavailable);
            }
            let body = serde_json::to_vec(&serde_json::json!({ "project": project }))
                .map_err(|_| SubscriptionError::OAuthInvalid)?;
            if body.len() > MAX_PLAN_QUOTA_USAGE_PAYLOAD_BYTES {
                return Err(SubscriptionError::OAuthInvalid);
            }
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
            request.max_response_bytes = MAX_PLAN_QUOTA_USAGE_PAYLOAD_BYTES;
            Ok(request)
        }
    }
}

/// One classified plan-quota probe reading. Every variant carries the injected
/// clock time it was produced at; no variant holds a zero value or an invented
/// reset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanQuotaReading {
    Reported {
        route: SubscriptionRoute,
        recorded_at: i64,
        observations: Vec<PlanQuotaUsageObservation>,
    },
    /// No plan-quota usage endpoint exists for this route (API-key, local or
    /// otherwise unsupported); no call was made.
    Unsupported { provider: String, recorded_at: i64 },
    /// The probe failed, returned a non-2xx, truncated, malformed or empty
    /// payload; `failure_label` is a fixed label and never a raw body.
    Unknown {
        route: SubscriptionRoute,
        recorded_at: i64,
        failure_label: &'static str,
    },
    /// A reported reading whose provider reset already passed (or a recorded
    /// reading past the freshness bound); never recorded or returned as
    /// current/reported.
    Stale {
        route: SubscriptionRoute,
        recorded_at: i64,
        observations: Vec<PlanQuotaUsageObservation>,
    },
}

/// True when a `reported` reading recorded at `recorded_at` with
/// `observations` is stale at `now_unix_seconds`: its age exceeds the shared
/// freshness bound or one of its provider resets has passed. Used by both the
/// probe and the recording path so the 900-second age bound is enforced.
fn reported_observations_are_stale(
    recorded_at: i64,
    observations: &[PlanQuotaUsageObservation],
    now_unix_seconds: i64,
) -> bool {
    plan_quota_reading_is_stale(recorded_at, None, now_unix_seconds)
        || observations.iter().any(|observation| {
            plan_quota_reading_is_stale(recorded_at, observation.reset_at, now_unix_seconds)
        })
}

impl PlanQuotaReading {
    pub fn class(&self) -> PlanQuotaReadingClass {
        match self {
            Self::Reported { .. } => PlanQuotaReadingClass::Reported,
            Self::Unsupported { .. } => PlanQuotaReadingClass::Unsupported,
            Self::Unknown { .. } => PlanQuotaReadingClass::Unknown,
            Self::Stale { .. } => PlanQuotaReadingClass::Stale,
        }
    }

    /// Fixed classification label (`reported`, `unsupported`, `unknown`,
    /// `stale`).
    pub fn label(&self) -> &'static str {
        self.class().as_str()
    }

    /// Re-classify this reading at `now_unix_seconds`: a `reported` reading
    /// whose recorded age exceeds `PLAN_QUOTA_READING_STALE_AFTER_SECONDS` or
    /// whose provider reset has passed is `stale`; every other class is
    /// unchanged. A stale reading is never recorded or returned as reported.
    pub fn classify_at(&self, now_unix_seconds: i64) -> PlanQuotaReadingClass {
        match self {
            Self::Reported {
                recorded_at,
                observations,
                ..
            } => {
                if reported_observations_are_stale(*recorded_at, observations, now_unix_seconds) {
                    PlanQuotaReadingClass::Stale
                } else {
                    PlanQuotaReadingClass::Reported
                }
            }
            other => other.class(),
        }
    }

    /// True when this reading belongs to `route` (provider and account): a
    /// subscription reading names a route whose provider matches, an
    /// `unsupported` reading names the provider without a usage endpoint.
    pub fn matches_route(&self, route: &LiveRouteKey) -> bool {
        match self {
            Self::Reported {
                route: reading_route,
                ..
            }
            | Self::Unknown {
                route: reading_route,
                ..
            }
            | Self::Stale {
                route: reading_route,
                ..
            } => SubscriptionRoute::for_provider(&route.provider) == Some(*reading_route),
            Self::Unsupported { provider, .. } => provider == &route.provider,
        }
    }
}

/// Inputs of one plan-quota probe invocation. The caller resolves the access
/// token (from the local subscription token store) and, for Gemini, the Cloud
/// Code project id; the probe never resolves a credential itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanQuotaProbeInvocation<'a> {
    pub route: LiveRouteKey,
    pub base_url: &'a str,
    pub access_token: &'a str,
    pub cloudcode_project: Option<&'a str>,
}

/// Caller-held per-route probe ledger for the bounded frequency rule. Entries
/// exist only for authorized live routes, so the map is bounded by the
/// configured route-rule count (`MAX_LIVE_ROUTES`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanQuotaProbeLedger {
    last_probe_at: BTreeMap<LiveRouteKey, i64>,
}

impl PlanQuotaProbeLedger {
    pub fn new() -> Self {
        Self::default()
    }

    /// Last probe time of a route on the injected clock, if any.
    pub fn last_probe_at(&self, route: &LiveRouteKey) -> Option<i64> {
        self.last_probe_at.get(route).copied()
    }

    /// True when the route has no probe in the ledger or the configured
    /// interval has elapsed at `now_unix_seconds`. A backward clock jump
    /// refuses rather than allowing an extra call.
    pub fn allows_probe(&self, route: &LiveRouteKey, now_unix_seconds: i64) -> bool {
        match self.last_probe_at(route) {
            Some(last) => {
                now_unix_seconds.saturating_sub(last) >= MIN_PLAN_QUOTA_PROBE_INTERVAL_SECONDS
            }
            None => true,
        }
    }

    fn record_probe(&mut self, route: &LiveRouteKey, now_unix_seconds: i64) {
        self.last_probe_at.insert(route.clone(), now_unix_seconds);
    }
}

/// Probe one route's plan-quota usage over the given transport.
///
/// Order: a provider without a subscription usage endpoint, or a configured
/// API-key route rule, is `unsupported` with zero calls; otherwise the probe
/// opt-in and the live-call route rule are authorized (fixed denial labels),
/// the per-route interval is checked (`quota_probe_interval`) and at most one
/// bounded request is sent. A probe that reached the transport records its
/// time (even when the transport failed); every refusal and every unsupported
/// classification records nothing and opens no socket.
pub fn probe_plan_quota_usage(
    policy: &PlanQuotaProbePolicy,
    ledger: &mut PlanQuotaProbeLedger,
    invocation: &PlanQuotaProbeInvocation<'_>,
    transport: &dyn Transport,
    clock: &dyn Clock,
) -> Result<PlanQuotaReading, PlanQuotaProbeDenied> {
    let now = clock.now_unix_seconds();
    let Some(route) = SubscriptionRoute::for_provider(&invocation.route.provider) else {
        return Ok(PlanQuotaReading::Unsupported {
            provider: invocation.route.provider.clone(),
            recorded_at: now,
        });
    };
    if matches!(
        policy.configured_mode(&invocation.route),
        Some(RouteBillingMode::ApiKey { .. })
    ) {
        return Ok(PlanQuotaReading::Unsupported {
            provider: invocation.route.provider.clone(),
            recorded_at: now,
        });
    }
    policy.authorize(&invocation.route)?;
    if !ledger.allows_probe(&invocation.route, now) {
        return Err(PlanQuotaProbeDenied::Interval);
    }
    let request = match plan_quota_usage_request(
        route,
        invocation.base_url,
        invocation.access_token,
        invocation.cloudcode_project,
    ) {
        Ok(request) => request,
        Err(error) => {
            return Ok(PlanQuotaReading::Unknown {
                route,
                recorded_at: now,
                failure_label: error.label(),
            });
        }
    };
    ledger.record_probe(&invocation.route, now);
    let response = match transport.send(&request) {
        Ok(response) => response,
        Err(_) => {
            return Ok(PlanQuotaReading::Unknown {
                route,
                recorded_at: now,
                failure_label: PROBE_TRANSPORT_FAILURE_LABEL,
            });
        }
    };
    if !(200..300).contains(&response.status) {
        return Ok(PlanQuotaReading::Unknown {
            route,
            recorded_at: now,
            failure_label: PROBE_HTTP_STATUS_FAILURE_LABEL,
        });
    }
    if response.truncated {
        return Ok(PlanQuotaReading::Unknown {
            route,
            recorded_at: now,
            failure_label: PlanQuotaUsageError::OverBound.label(),
        });
    }
    let Ok(payload) = std::str::from_utf8(&response.body) else {
        return Ok(PlanQuotaReading::Unknown {
            route,
            recorded_at: now,
            failure_label: PlanQuotaUsageError::Malformed.label(),
        });
    };
    let observations = match parse_subscription_quota_usage(route, payload) {
        Ok(observations) => observations,
        Err(error) => {
            return Ok(PlanQuotaReading::Unknown {
                route,
                recorded_at: now,
                failure_label: error.label(),
            });
        }
    };
    if reported_observations_are_stale(now, &observations, now) {
        return Ok(PlanQuotaReading::Stale {
            route,
            recorded_at: now,
            observations,
        });
    }
    Ok(PlanQuotaReading::Reported {
        route,
        recorded_at: now,
        observations,
    })
}
