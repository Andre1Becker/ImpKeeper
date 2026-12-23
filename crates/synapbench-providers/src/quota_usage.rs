//! WP03 strict fixture parser for the experimental subscription plan-quota
//! usage payloads (Round 29 Q334/Q335).
//!
//! The parser is pure: it reads a bounded JSON payload string and returns
//! labelled `reported` observations with the provider-declared window label
//! and provider reset. It never performs a network call, resolves a
//! credential or invents a reset. Malformed, duplicate-key, unknown-key,
//! unknown-window and over-bound shapes fail closed with fixed labels.

use std::collections::BTreeMap;
use std::str::FromStr;

use jiff::Timestamp;
use serde_json::{Map, Value};
use thiserror::Error;

use synapbench_core::live::StrictJsonError;
use synapbench_core::quota::{PLAN_QUOTA_PERCENT_LIMIT, QuotaLabel, QuotaWindow};

use crate::subscription::SubscriptionRoute;

/// Maximum accepted usage payload size (bytes).
pub const MAX_PLAN_QUOTA_USAGE_PAYLOAD_BYTES: usize = 16_384;
/// Maximum primary/detail windows or bucket entries accepted in one payload.
pub const MAX_PLAN_QUOTA_USAGE_WINDOWS: usize = 8;
/// Maximum length of an ignored provider string field (plan label, display
/// name, description or credit balance).
pub const MAX_PLAN_QUOTA_USAGE_TEXT_CHARS: usize = 128;
/// Latest accepted provider reset epoch (2100-01-01T00:00:00Z).
pub const MAX_PLAN_QUOTA_RESET_EPOCH: i64 = 4_102_444_800;
/// Provider-declared label of the mapped 5-hour/session window.
pub const WINDOW_LABEL_FIVE_HOUR: &str = "5h";
/// Provider-declared label of the mapped weekly window.
pub const WINDOW_LABEL_WEEKLY: &str = "Weekly";

/// Fixed fail-closed labels of the subscription usage parser.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PlanQuotaUsageError {
    #[error("plan quota usage payload is malformed")]
    Malformed,
    #[error("plan quota usage payload contains a duplicate key")]
    DuplicateKey,
    #[error("plan quota usage payload exceeds a bound")]
    OverBound,
    #[error("plan quota usage payload has an unknown window shape")]
    UnknownWindow,
    #[error("plan quota usage value is out of range")]
    Value,
    #[error("plan quota usage reset is invalid")]
    Reset,
}

impl PlanQuotaUsageError {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Malformed => "quota_usage_malformed",
            Self::DuplicateKey => "quota_usage_duplicate_key",
            Self::OverBound => "quota_usage_over_bound",
            Self::UnknownWindow => "quota_usage_unknown_window",
            Self::Value => "quota_usage_value",
            Self::Reset => "quota_usage_reset",
        }
    }
}

/// One provider-reported plan-quota window observation. `window` maps the
/// provider 5-hour window to the existing `session` window and the weekly
/// window to `weekly`; `window_label` keeps the provider-declared period
/// (`5h`, `Weekly`). Values use the canonical hundredths-of-percent scale:
/// `limit_value = PLAN_QUOTA_PERCENT_LIMIT` (100.00 %) and `used_value` is
/// the floor of the reported used percent multiplied by 100.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanQuotaUsageObservation {
    pub route: SubscriptionRoute,
    pub window: QuotaWindow,
    pub window_label: &'static str,
    pub label: QuotaLabel,
    pub limit_value: u64,
    pub used_value: u64,
    pub reset_at: Option<i64>,
}

/// Parse one subscription-route usage payload strictly. The returned
/// observations are ordered deterministically `session` before `weekly`.
pub fn parse_subscription_quota_usage(
    route: SubscriptionRoute,
    payload: &str,
) -> Result<Vec<PlanQuotaUsageObservation>, PlanQuotaUsageError> {
    if payload.len() > MAX_PLAN_QUOTA_USAGE_PAYLOAD_BYTES {
        return Err(PlanQuotaUsageError::OverBound);
    }
    let value = Value::from_str(payload).map_err(|_| PlanQuotaUsageError::Malformed)?;
    match synapbench_core::live::strict_json_scan(payload) {
        Ok(()) => {}
        Err(StrictJsonError::DuplicateKey) => return Err(PlanQuotaUsageError::DuplicateKey),
        Err(StrictJsonError::DepthExceeded) => return Err(PlanQuotaUsageError::OverBound),
        Err(StrictJsonError::Malformed) => return Err(PlanQuotaUsageError::Malformed),
    }
    match route {
        SubscriptionRoute::OpenAiCodex => parse_openai_usage(route, &value),
        SubscriptionRoute::AnthropicClaudeCode => parse_anthropic_usage(route, &value),
        SubscriptionRoute::GeminiAntigravity => parse_gemini_usage(route, &value),
    }
}

fn object(value: &Value) -> Result<&Map<String, Value>, PlanQuotaUsageError> {
    value.as_object().ok_or(PlanQuotaUsageError::Malformed)
}

fn check_keys(object: &Map<String, Value>, allowed: &[&str]) -> Result<(), PlanQuotaUsageError> {
    if object.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(PlanQuotaUsageError::Malformed);
    }
    Ok(())
}

fn bounded_text<'a>(
    object: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>, PlanQuotaUsageError> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::String(text)) => {
            if text.chars().count() > MAX_PLAN_QUOTA_USAGE_TEXT_CHARS
                || text.chars().any(char::is_control)
            {
                return Err(PlanQuotaUsageError::OverBound);
            }
            Ok(Some(text))
        }
        Some(_) => Err(PlanQuotaUsageError::Malformed),
    }
}

fn percent_hundredths(value: &Value) -> Result<u64, PlanQuotaUsageError> {
    let number = value.as_f64().ok_or(PlanQuotaUsageError::Malformed)?;
    if !number.is_finite() || !(0.0..=100.0).contains(&number) {
        return Err(PlanQuotaUsageError::Value);
    }
    Ok(((number * 100.0) + 1e-9).floor() as u64)
}

fn used_from_percent_left(value: &Value) -> Result<u64, PlanQuotaUsageError> {
    let number = value.as_f64().ok_or(PlanQuotaUsageError::Malformed)?;
    if !number.is_finite() || !(0.0..=100.0).contains(&number) {
        return Err(PlanQuotaUsageError::Value);
    }
    let used = 100.0 - number;
    Ok(((used * 100.0) + 1e-9).floor() as u64)
}

fn hundredths_from_remaining_fraction(value: &Value) -> Result<u64, PlanQuotaUsageError> {
    let number = value.as_f64().ok_or(PlanQuotaUsageError::Malformed)?;
    if !number.is_finite() || !(0.0..=1.0).contains(&number) {
        return Err(PlanQuotaUsageError::Value);
    }
    let used = (1.0 - number) * 100.0;
    Ok(((used * 100.0) + 1e-9).floor() as u64)
}

fn one_of<'a>(
    object: &'a Map<String, Value>,
    keys: &[&'static str],
) -> Result<Option<(&'static str, &'a Value)>, PlanQuotaUsageError> {
    let mut found = None;
    for key in keys {
        if let Some(value) = object.get(*key) {
            if found.is_some() {
                return Err(PlanQuotaUsageError::Malformed);
            }
            found = Some((*key, value));
        }
    }
    Ok(found)
}

fn parse_reset_value(value: &Value) -> Result<Option<i64>, PlanQuotaUsageError> {
    let seconds = match value {
        Value::Null => return Ok(None),
        Value::Number(number) => {
            let raw = number.as_i64().ok_or(PlanQuotaUsageError::Reset)?;
            if raw <= 0 {
                return Err(PlanQuotaUsageError::Reset);
            }
            if raw < 1_000_000_000_000 {
                raw
            } else {
                raw / 1_000
            }
        }
        Value::String(text) => {
            if text.len() > 64 || text.chars().any(char::is_control) {
                return Err(PlanQuotaUsageError::Reset);
            }
            let timestamp: Timestamp = text.parse().map_err(|_| PlanQuotaUsageError::Reset)?;
            timestamp.as_second()
        }
        _ => return Err(PlanQuotaUsageError::Reset),
    };
    if seconds <= 0 || seconds > MAX_PLAN_QUOTA_RESET_EPOCH {
        return Err(PlanQuotaUsageError::Reset);
    }
    Ok(Some(seconds))
}

fn parse_optional_reset(
    object: &Map<String, Value>,
    keys: &[&'static str],
) -> Result<Option<i64>, PlanQuotaUsageError> {
    match one_of(object, keys)? {
        Some((_, value)) => parse_reset_value(value),
        None => Ok(None),
    }
}

fn push_observation(
    observations: &mut BTreeMap<&'static str, PlanQuotaUsageObservation>,
    route: SubscriptionRoute,
    window: QuotaWindow,
    window_label: &'static str,
    used_value: u64,
    reset_at: Option<i64>,
) -> Result<(), PlanQuotaUsageError> {
    if used_value > PLAN_QUOTA_PERCENT_LIMIT {
        return Err(PlanQuotaUsageError::Value);
    }
    if observations.contains_key(window.as_str()) {
        return Err(PlanQuotaUsageError::Malformed);
    }
    observations.insert(
        window.as_str(),
        PlanQuotaUsageObservation {
            route,
            window,
            window_label,
            label: QuotaLabel::Reported,
            limit_value: PLAN_QUOTA_PERCENT_LIMIT,
            used_value,
            reset_at,
        },
    );
    Ok(())
}

fn finish_observations(
    mut observations: BTreeMap<&'static str, PlanQuotaUsageObservation>,
) -> Result<Vec<PlanQuotaUsageObservation>, PlanQuotaUsageError> {
    if observations.is_empty() {
        return Err(PlanQuotaUsageError::Malformed);
    }
    let mut out = Vec::with_capacity(observations.len());
    for window in [QuotaWindow::Session.as_str(), QuotaWindow::Weekly.as_str()] {
        if let Some(observation) = observations.remove(window) {
            out.push(observation);
        }
    }
    if !observations.is_empty() {
        return Err(PlanQuotaUsageError::UnknownWindow);
    }
    Ok(out)
}

fn openai_window(
    value: &Value,
) -> Result<(QuotaWindow, &'static str, u64, Option<i64>), PlanQuotaUsageError> {
    let window = object(value)?;
    check_keys(
        window,
        &[
            "used_percent",
            "percent_left",
            "limit_window_seconds",
            "reset_at",
            "resetsAt",
            "reset_time_ms",
        ],
    )?;
    let used_value = match one_of(window, &["used_percent", "percent_left"])? {
        Some(("used_percent", value)) => percent_hundredths(value)?,
        Some(("percent_left", value)) => used_from_percent_left(value)?,
        _ => return Err(PlanQuotaUsageError::Malformed),
    };
    let seconds = window
        .get("limit_window_seconds")
        .and_then(Value::as_i64)
        .ok_or(PlanQuotaUsageError::Malformed)?;
    let (quota_window, label) = match seconds {
        18_000 => (QuotaWindow::Session, WINDOW_LABEL_FIVE_HOUR),
        604_800 => (QuotaWindow::Weekly, WINDOW_LABEL_WEEKLY),
        _ => return Err(PlanQuotaUsageError::UnknownWindow),
    };
    let reset_at = parse_optional_reset(window, &["reset_at", "resetsAt", "reset_time_ms"])?;
    Ok((quota_window, label, used_value, reset_at))
}

fn parse_openai_usage(
    route: SubscriptionRoute,
    value: &Value,
) -> Result<Vec<PlanQuotaUsageObservation>, PlanQuotaUsageError> {
    let root = object(value)?;
    check_keys(root, &["plan_type", "rate_limit", "rate_limits", "credits"])?;
    if let Some(plan) = bounded_text(root, "plan_type")?
        && plan.is_empty()
    {
        return Err(PlanQuotaUsageError::Malformed);
    }
    if root.contains_key("rate_limit") && root.contains_key("rate_limits") {
        return Err(PlanQuotaUsageError::Malformed);
    }
    let rate_limit = root
        .get("rate_limit")
        .or_else(|| root.get("rate_limits"))
        .ok_or(PlanQuotaUsageError::Malformed)?;
    let rate_limit = object(rate_limit)?;
    check_keys(
        rate_limit,
        &["limit_reached", "primary_window", "secondary_window"],
    )?;
    if let Some(limit_reached) = rate_limit.get("limit_reached")
        && !limit_reached.is_boolean()
    {
        return Err(PlanQuotaUsageError::Malformed);
    }
    if let Some(credits) = root.get("credits") {
        let credits = object(credits)?;
        check_keys(credits, &["has_credits", "balance"])?;
        if let Some(has_credits) = credits.get("has_credits")
            && !has_credits.is_boolean()
        {
            return Err(PlanQuotaUsageError::Malformed);
        }
        let _ = bounded_text(credits, "balance")?;
    }
    let mut observations = BTreeMap::new();
    for key in ["primary_window", "secondary_window"] {
        let Some(window) = rate_limit.get(key) else {
            continue;
        };
        if window.is_null() {
            continue;
        }
        let (quota_window, label, used_value, reset_at) = openai_window(window)?;
        push_observation(
            &mut observations,
            route,
            quota_window,
            label,
            used_value,
            reset_at,
        )?;
    }
    finish_observations(observations)
}

fn anthropic_window(value: &Value) -> Result<(u64, Option<i64>), PlanQuotaUsageError> {
    let window = object(value)?;
    check_keys(window, &["utilization", "percent", "resets_at"])?;
    let used_value = match one_of(window, &["utilization", "percent"])? {
        Some((_, value)) => percent_hundredths(value)?,
        None => return Err(PlanQuotaUsageError::Malformed),
    };
    let reset_at = parse_optional_reset(window, &["resets_at"])?;
    Ok((used_value, reset_at))
}

fn validate_anthropic_detail_window(value: &Value) -> Result<(), PlanQuotaUsageError> {
    if value.is_null() {
        return Ok(());
    }
    let _ = anthropic_window(value)?;
    Ok(())
}

fn validate_anthropic_limit_entry(value: &Value) -> Result<(), PlanQuotaUsageError> {
    let entry = object(value)?;
    check_keys(
        entry,
        &["kind", "percent", "utilization", "scope", "resets_at"],
    )?;
    let kind = entry
        .get("kind")
        .and_then(Value::as_str)
        .ok_or(PlanQuotaUsageError::Malformed)?;
    if kind.len() > 32 || kind.chars().any(char::is_control) {
        return Err(PlanQuotaUsageError::OverBound);
    }
    if !matches!(
        kind,
        "five_hour_scoped" | "weekly_scoped" | "seven_day" | "monthly_scoped"
    ) {
        return Err(PlanQuotaUsageError::UnknownWindow);
    }
    let used = match one_of(entry, &["percent", "utilization"])? {
        Some((_, value)) => percent_hundredths(value)?,
        None => return Err(PlanQuotaUsageError::Malformed),
    };
    if used > PLAN_QUOTA_PERCENT_LIMIT {
        return Err(PlanQuotaUsageError::Value);
    }
    let _ = parse_optional_reset(entry, &["resets_at"])?;
    if let Some(scope) = entry.get("scope") {
        let scope = object(scope)?;
        check_keys(scope, &["model", "display_name"])?;
        let _ = bounded_text(scope, "display_name")?;
        if let Some(model) = scope.get("model") {
            let model = object(model)?;
            check_keys(model, &["display_name", "id"])?;
            let _ = bounded_text(model, "display_name")?;
            let _ = bounded_text(model, "id")?;
        }
    }
    Ok(())
}

fn parse_anthropic_usage(
    route: SubscriptionRoute,
    value: &Value,
) -> Result<Vec<PlanQuotaUsageObservation>, PlanQuotaUsageError> {
    let root = object(value)?;
    check_keys(
        root,
        &[
            "five_hour",
            "seven_day",
            "seven_day_opus",
            "seven_day_sonnet",
            "seven_day_oauth_apps",
            "limits",
        ],
    )?;
    let mut observations = BTreeMap::new();
    if let Some(window) = root.get("five_hour")
        && !window.is_null()
    {
        let (used_value, reset_at) = anthropic_window(window)?;
        push_observation(
            &mut observations,
            route,
            QuotaWindow::Session,
            WINDOW_LABEL_FIVE_HOUR,
            used_value,
            reset_at,
        )?;
    }
    if let Some(window) = root.get("seven_day")
        && !window.is_null()
    {
        let (used_value, reset_at) = anthropic_window(window)?;
        push_observation(
            &mut observations,
            route,
            QuotaWindow::Weekly,
            WINDOW_LABEL_WEEKLY,
            used_value,
            reset_at,
        )?;
    }
    for key in ["seven_day_opus", "seven_day_sonnet", "seven_day_oauth_apps"] {
        if let Some(detail) = root.get(key) {
            validate_anthropic_detail_window(detail)?;
        }
    }
    if let Some(limits) = root.get("limits") {
        let limits = limits.as_array().ok_or(PlanQuotaUsageError::Malformed)?;
        if limits.len() > MAX_PLAN_QUOTA_USAGE_WINDOWS {
            return Err(PlanQuotaUsageError::OverBound);
        }
        for entry in limits {
            validate_anthropic_limit_entry(entry)?;
        }
    }
    finish_observations(observations)
}

fn gemini_bucket_fraction(
    object: &Map<String, Value>,
    allow_reset: bool,
) -> Result<(u64, Option<i64>), PlanQuotaUsageError> {
    let allowed: &[&str] = if allow_reset {
        &[
            "remainingFraction",
            "remaining_fraction",
            "resetTime",
            "reset_time",
        ]
    } else {
        &["remainingFraction", "remaining_fraction"]
    };
    check_keys(object, allowed)?;
    let used_value = match one_of(object, &["remainingFraction", "remaining_fraction"])? {
        Some((_, value)) => hundredths_from_remaining_fraction(value)?,
        None => return Err(PlanQuotaUsageError::Malformed),
    };
    let reset_at = if allow_reset {
        parse_optional_reset(object, &["resetTime", "reset_time"])?
    } else {
        None
    };
    Ok((used_value, reset_at))
}

fn parse_gemini_bucket(
    route: SubscriptionRoute,
    value: &Value,
) -> Result<PlanQuotaUsageObservation, PlanQuotaUsageError> {
    let bucket = object(value)?;
    check_keys(
        bucket,
        &[
            "bucketId",
            "bucket_id",
            "displayName",
            "display_name",
            "remaining",
            "remainingFraction",
            "remaining_fraction",
            "resetTime",
            "reset_time",
        ],
    )?;
    let bucket_id = match one_of(bucket, &["bucketId", "bucket_id"])? {
        Some((_, Value::String(text))) if !text.is_empty() && text.len() <= 64 => text.as_str(),
        Some(_) => return Err(PlanQuotaUsageError::Malformed),
        None => return Err(PlanQuotaUsageError::Malformed),
    };
    let (window, label) = match bucket_id {
        "gemini-5h" => (QuotaWindow::Session, WINDOW_LABEL_FIVE_HOUR),
        "gemini-weekly" | "gemini-7d" => (QuotaWindow::Weekly, WINDOW_LABEL_WEEKLY),
        _ => return Err(PlanQuotaUsageError::UnknownWindow),
    };
    if bucket.contains_key("displayName") && bucket.contains_key("display_name") {
        return Err(PlanQuotaUsageError::Malformed);
    }
    let _ = bounded_text(bucket, "displayName")?;
    let _ = bounded_text(bucket, "display_name")?;
    let has_top_fraction =
        bucket.contains_key("remainingFraction") || bucket.contains_key("remaining_fraction");
    if bucket.contains_key("remaining") && has_top_fraction {
        return Err(PlanQuotaUsageError::Malformed);
    }
    let (used_value, reset_at) = if let Some(remaining) = bucket.get("remaining") {
        if bucket.contains_key("resetTime") || bucket.contains_key("reset_time") {
            return Err(PlanQuotaUsageError::Malformed);
        }
        let remaining = object(remaining)?;
        gemini_bucket_fraction(remaining, true)?
    } else if has_top_fraction {
        let used_value = match one_of(bucket, &["remainingFraction", "remaining_fraction"])? {
            Some((_, value)) => hundredths_from_remaining_fraction(value)?,
            None => return Err(PlanQuotaUsageError::Malformed),
        };
        let reset_at = parse_optional_reset(bucket, &["resetTime", "reset_time"])?;
        (used_value, reset_at)
    } else {
        return Err(PlanQuotaUsageError::Malformed);
    };
    if used_value > PLAN_QUOTA_PERCENT_LIMIT {
        return Err(PlanQuotaUsageError::Value);
    }
    Ok(PlanQuotaUsageObservation {
        route,
        window,
        window_label: label,
        label: QuotaLabel::Reported,
        limit_value: PLAN_QUOTA_PERCENT_LIMIT,
        used_value,
        reset_at,
    })
}

fn parse_gemini_usage(
    route: SubscriptionRoute,
    value: &Value,
) -> Result<Vec<PlanQuotaUsageObservation>, PlanQuotaUsageError> {
    let root = object(value)?;
    let inner = if let Some(response) = root.get("response") {
        check_keys(root, &["response"])?;
        object(response)?
    } else {
        root
    };
    if inner.contains_key("groups") && inner.contains_key("buckets") {
        return Err(PlanQuotaUsageError::Malformed);
    }
    let buckets: Vec<&Value> = if let Some(groups) = inner.get("groups") {
        check_keys(inner, &["groups"])?;
        let groups = groups.as_array().ok_or(PlanQuotaUsageError::Malformed)?;
        if groups.is_empty() || groups.len() > MAX_PLAN_QUOTA_USAGE_WINDOWS {
            return Err(PlanQuotaUsageError::OverBound);
        }
        let mut out = Vec::new();
        for group in groups {
            let group = object(group)?;
            check_keys(
                group,
                &["displayName", "display_name", "description", "buckets"],
            )?;
            if group.contains_key("displayName") && group.contains_key("display_name") {
                return Err(PlanQuotaUsageError::Malformed);
            }
            let display =
                bounded_text(group, "displayName")?.or(bounded_text(group, "display_name")?);
            if display.is_none_or(str::is_empty) {
                return Err(PlanQuotaUsageError::Malformed);
            }
            let _ = bounded_text(group, "description")?;
            let entries = group
                .get("buckets")
                .and_then(Value::as_array)
                .ok_or(PlanQuotaUsageError::Malformed)?;
            if entries.is_empty() || entries.len() > MAX_PLAN_QUOTA_USAGE_WINDOWS {
                return Err(PlanQuotaUsageError::OverBound);
            }
            if out.len().saturating_add(entries.len()) > MAX_PLAN_QUOTA_USAGE_WINDOWS {
                return Err(PlanQuotaUsageError::OverBound);
            }
            out.extend(entries.iter());
        }
        out
    } else if let Some(flat) = inner.get("buckets") {
        check_keys(inner, &["buckets"])?;
        let entries = flat.as_array().ok_or(PlanQuotaUsageError::Malformed)?;
        if entries.is_empty() || entries.len() > MAX_PLAN_QUOTA_USAGE_WINDOWS {
            return Err(PlanQuotaUsageError::OverBound);
        }
        entries.iter().collect()
    } else {
        return Err(PlanQuotaUsageError::Malformed);
    };
    let mut observations = BTreeMap::new();
    for bucket in buckets {
        let observation = parse_gemini_bucket(route, bucket)?;
        let window_label = observation.window_label;
        push_observation(
            &mut observations,
            route,
            observation.window,
            window_label,
            observation.used_value,
            observation.reset_at,
        )?;
    }
    finish_observations(observations)
}
