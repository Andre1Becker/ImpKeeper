use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use crate::LIVE_SMOKE_CONTRACT_VERSION;

/// Maximum number of configured live routes; more routes fail the whole
/// configuration closed.
pub const MAX_LIVE_ROUTES: usize = 32;
/// Percentage of the applicable API-key ceiling at which a smoke run aborts.
pub const API_KEY_ABORT_PERCENT: u8 = 80;
/// Fixed daily cap for subscription/OAuth live smoke runs (owner decision
/// Q263, raised from 1 to 10 per UTC day per route by the 2026-12-21 owner
/// amendment for development).
pub const SUBSCRIPTION_MAX_RUNS_PER_DAY: u32 = 10;
/// Maximum characters of a provider or account route identifier.
pub const MAX_ROUTE_ID_CHARS: usize = 64;
/// Maximum characters of a live smoke model identifier.
pub const MAX_MODEL_ID_CHARS: usize = 128;

/// Environment flag that must be explicitly set to `1` before any live call.
pub const LIVE_CALLS_OPT_IN_ENV: &str = "IMPKEEPER_ALLOW_LIVE_CALLS";
/// Environment variable holding the JSON array of route rules.
pub const LIVE_ROUTES_ENV: &str = "IMPKEEPER_LIVE_ROUTES";

/// Fixed fail-closed denial labels for the live-call policy and harness.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum LiveCallDenied {
    #[error("live provider calls are disabled by default")]
    NotAllowed,
    #[error("no live route policy is configured for this route")]
    MissingRoutePolicy,
    #[error("live route policy is invalid")]
    InvalidRoutePolicy,
    #[error("billing currency must be a three-letter uppercase code")]
    InvalidCurrency,
    #[error("cost ceiling must be a positive finite amount")]
    InvalidCostCeiling,
    #[error("per-run ceiling must not exceed the total ceiling")]
    PerRunExceedsTotal,
    #[error("recorded spend currency does not match the route billing currency")]
    CurrencyMismatch,
    #[error("route ceiling reached")]
    CeilingReached,
    #[error("total abort threshold reached")]
    TotalAbortThresholdReached,
    #[error("subscription route already ran today")]
    SubscriptionDailyCapReached,
    #[error("live spend is unknown for this route")]
    CostUnknown,
    #[error("model pricing is missing for an API-key route")]
    MissingPricing,
    #[error("model id is invalid")]
    InvalidModel,
}

impl LiveCallDenied {
    pub fn label(&self) -> &'static str {
        match self {
            Self::NotAllowed => "live_not_allowed",
            Self::MissingRoutePolicy => "live_route_missing",
            Self::InvalidRoutePolicy => "live_route_invalid",
            Self::InvalidCurrency => "live_currency_invalid",
            Self::InvalidCostCeiling => "live_ceiling_invalid",
            Self::PerRunExceedsTotal => "live_per_run_exceeds_total",
            Self::CurrencyMismatch => "live_currency_mismatch",
            Self::CeilingReached => "live_ceiling_reached",
            Self::TotalAbortThresholdReached => "live_total_abort_threshold",
            Self::SubscriptionDailyCapReached => "live_subscription_daily_cap",
            Self::CostUnknown => "live_cost_unknown",
            Self::MissingPricing => "live_pricing_missing",
            Self::InvalidModel => "live_model_invalid",
        }
    }
}

/// True for a three-letter uppercase billing currency code. No currency list,
/// conversion or default (such as EUR) is hard-coded (Round 20 Q269).
pub fn valid_billing_currency(currency: &str) -> bool {
    currency.len() == 3 && currency.bytes().all(|b| b.is_ascii_uppercase())
}

/// A positive finite amount in one billing currency.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BillingAmount {
    pub currency: String,
    pub amount: f64,
}

impl BillingAmount {
    /// Validate a ceiling: valid billing currency and a positive finite amount.
    pub fn validate(&self) -> Result<(), LiveCallDenied> {
        self.validate_currency()?;
        self.validate_positive_amount()
    }

    pub fn validate_currency(&self) -> Result<(), LiveCallDenied> {
        if !valid_billing_currency(&self.currency) {
            return Err(LiveCallDenied::InvalidCurrency);
        }
        Ok(())
    }

    pub fn validate_positive_amount(&self) -> Result<(), LiveCallDenied> {
        if !self.amount.is_finite() || self.amount <= 0.0 {
            return Err(LiveCallDenied::InvalidCostCeiling);
        }
        Ok(())
    }

    /// Validate a recorded cost: valid billing currency and a non-negative
    /// finite amount (a measured run can cost zero).
    pub fn validate_record_cost(&self) -> Result<(), LiveCallDenied> {
        self.validate_currency()?;
        if !self.amount.is_finite() || self.amount < 0.0 {
            return Err(LiveCallDenied::InvalidCostCeiling);
        }
        Ok(())
    }

    /// The 80 % abort threshold derived from this ceiling, in the same currency.
    pub fn abort_threshold(&self) -> BillingAmount {
        BillingAmount {
            currency: self.currency.clone(),
            amount: self.amount * f64::from(API_KEY_ABORT_PERCENT) / 100.0,
        }
    }
}

/// Route identity: provider plus account id.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveRouteKey {
    pub provider: String,
    pub account_id: String,
}

impl LiveRouteKey {
    pub fn new(provider: impl Into<String>, account_id: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            account_id: account_id.into(),
        }
    }

    /// Stable ledger key. Route identifiers cannot contain `/`.
    pub fn ledger_key(&self) -> String {
        format!("{}/{}", self.provider, self.account_id)
    }

    fn validate(&self) -> Result<(), LiveCallDenied> {
        if valid_route_id(&self.provider) && valid_route_id(&self.account_id) {
            Ok(())
        } else {
            Err(LiveCallDenied::InvalidRoutePolicy)
        }
    }
}

pub fn valid_route_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_ROUTE_ID_CHARS
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub fn valid_live_model_id(model_id: &str) -> bool {
    !model_id.is_empty()
        && model_id.len() <= MAX_MODEL_ID_CHARS
        && model_id.bytes().all(|b| b.is_ascii_graphic())
}

/// Route billing mode. API-key routes carry currency-neutral monetary ceilings;
/// subscription/OAuth routes use plan quota only with a fixed daily cap and no
/// paid fallback.
#[derive(Debug, Clone, PartialEq)]
pub enum RouteBillingMode {
    ApiKey {
        total: BillingAmount,
        per_run: BillingAmount,
    },
    Subscription,
}

impl RouteBillingMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ApiKey { .. } => "api_key",
            Self::Subscription => "subscription",
        }
    }

    fn validate(&self) -> Result<(), LiveCallDenied> {
        match self {
            Self::ApiKey { total, per_run } => validate_api_key_ceilings(total, per_run),
            Self::Subscription => Ok(()),
        }
    }
}

/// Fixed API-key ceiling validation order: total currency, per-run currency,
/// total amount positive finite, per-run amount positive finite, same currency,
/// per-run not above total.
fn validate_api_key_ceilings(
    total: &BillingAmount,
    per_run: &BillingAmount,
) -> Result<(), LiveCallDenied> {
    total.validate_currency()?;
    per_run.validate_currency()?;
    total.validate_positive_amount()?;
    per_run.validate_positive_amount()?;
    if total.currency != per_run.currency {
        return Err(LiveCallDenied::CurrencyMismatch);
    }
    if per_run.amount > total.amount {
        return Err(LiveCallDenied::PerRunExceedsTotal);
    }
    Ok(())
}

/// One validated route rule.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveRouteRule {
    pub key: LiveRouteKey,
    pub mode: RouteBillingMode,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRouteRule {
    provider: String,
    account_id: String,
    mode: String,
    #[serde(default)]
    total: Option<BillingAmount>,
    #[serde(default)]
    per_run: Option<BillingAmount>,
}

fn convert_rule(raw: RawRouteRule) -> Result<LiveRouteRule, LiveCallDenied> {
    let key = LiveRouteKey::new(raw.provider, raw.account_id);
    key.validate()?;
    let mode = match raw.mode.as_str() {
        "api_key" => {
            let (Some(total), Some(per_run)) = (raw.total, raw.per_run) else {
                return Err(LiveCallDenied::InvalidRoutePolicy);
            };
            let mode = RouteBillingMode::ApiKey { total, per_run };
            mode.validate()?;
            mode
        }
        "subscription" => {
            if raw.total.is_some() || raw.per_run.is_some() {
                return Err(LiveCallDenied::InvalidRoutePolicy);
            }
            RouteBillingMode::Subscription
        }
        _ => return Err(LiveCallDenied::InvalidRoutePolicy),
    };
    Ok(LiveRouteRule { key, mode })
}

/// Parse the `IMPKEEPER_LIVE_ROUTES` JSON array with strict keys, bounded
/// route count and fail-closed validation in the recorded order.
pub fn parse_live_routes(json: &str) -> Result<Vec<LiveRouteRule>, LiveCallDenied> {
    if !strict_json_without_duplicate_keys(json) {
        return Err(LiveCallDenied::InvalidRoutePolicy);
    }
    let values: Vec<serde_json::Value> =
        serde_json::from_str(json).map_err(|_| LiveCallDenied::InvalidRoutePolicy)?;
    let mut rules: Vec<LiveRouteRule> = Vec::with_capacity(values.len());
    for value in values {
        let Some(object) = value.as_object() else {
            return Err(LiveCallDenied::InvalidRoutePolicy);
        };
        if object.get("mode").and_then(serde_json::Value::as_str) == Some("subscription")
            && (object.contains_key("total") || object.contains_key("per_run"))
        {
            return Err(LiveCallDenied::InvalidRoutePolicy);
        }
        let raw: RawRouteRule =
            serde_json::from_value(value).map_err(|_| LiveCallDenied::InvalidRoutePolicy)?;
        let rule = convert_rule(raw)?;
        if rules.iter().any(|existing| existing.key == rule.key) {
            return Err(LiveCallDenied::InvalidRoutePolicy);
        }
        rules.push(rule);
    }
    if rules.len() > MAX_LIVE_ROUTES {
        return Err(LiveCallDenied::InvalidRoutePolicy);
    }
    Ok(rules)
}

/// Reason the bounded strict JSON scanner rejected a payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrictJsonError {
    /// Syntax error, invalid escape/string or trailing content.
    Malformed,
    /// Two object keys decode to the same bytes at one object level.
    DuplicateKey,
    /// Nesting exceeds the bounded scanner depth.
    DepthExceeded,
}

/// True when `json` is syntactically valid JSON without duplicate keys in any
/// object and within the bounded nesting depth. Duplicate keys fail closed
/// instead of silently keeping the last value.
pub fn strict_json_without_duplicate_keys(json: &str) -> bool {
    strict_json_scan(json).is_ok()
}

/// Strict JSON scan returning the first rejection reason so callers can label
/// malformed input, duplicate keys and over-deep nesting distinctly.
pub fn strict_json_scan(json: &str) -> Result<(), StrictJsonError> {
    let bytes = json.as_bytes();
    let mut index = 0usize;
    scan_json_value(bytes, &mut index, 0)?;
    skip_json_ws(bytes, &mut index);
    if index == bytes.len() {
        Ok(())
    } else {
        Err(StrictJsonError::Malformed)
    }
}

const MAX_JSON_DEPTH: usize = 32;

fn skip_json_ws(bytes: &[u8], index: &mut usize) {
    while *index < bytes.len() && bytes[*index].is_ascii_whitespace() {
        *index += 1;
    }
}

fn scan_json_value(bytes: &[u8], index: &mut usize, depth: usize) -> Result<(), StrictJsonError> {
    if depth > MAX_JSON_DEPTH {
        return Err(StrictJsonError::DepthExceeded);
    }
    skip_json_ws(bytes, index);
    let Some(&byte) = bytes.get(*index) else {
        return Err(StrictJsonError::Malformed);
    };
    match byte {
        b'{' => {
            *index += 1;
            let mut keys: Vec<Vec<u8>> = Vec::new();
            skip_json_ws(bytes, index);
            if bytes.get(*index) == Some(&b'}') {
                *index += 1;
                return Ok(());
            }
            loop {
                skip_json_ws(bytes, index);
                if bytes.get(*index) != Some(&b'"') {
                    return Err(StrictJsonError::Malformed);
                }
                let Some(decoded_key) = scan_json_key(bytes, index) else {
                    return Err(StrictJsonError::Malformed);
                };
                if keys.iter().any(|existing| existing == &decoded_key) {
                    return Err(StrictJsonError::DuplicateKey);
                }
                keys.push(decoded_key);
                skip_json_ws(bytes, index);
                if bytes.get(*index) != Some(&b':') {
                    return Err(StrictJsonError::Malformed);
                }
                *index += 1;
                scan_json_value(bytes, index, depth + 1)?;
                skip_json_ws(bytes, index);
                match bytes.get(*index) {
                    Some(b',') => *index += 1,
                    Some(b'}') => {
                        *index += 1;
                        return Ok(());
                    }
                    _ => return Err(StrictJsonError::Malformed),
                }
            }
        }
        b'[' => {
            *index += 1;
            skip_json_ws(bytes, index);
            if bytes.get(*index) == Some(&b']') {
                *index += 1;
                return Ok(());
            }
            loop {
                scan_json_value(bytes, index, depth + 1)?;
                skip_json_ws(bytes, index);
                match bytes.get(*index) {
                    Some(b',') => *index += 1,
                    Some(b']') => {
                        *index += 1;
                        return Ok(());
                    }
                    _ => return Err(StrictJsonError::Malformed),
                }
            }
        }
        b'"' => scan_json_string(bytes, index)
            .then_some(())
            .ok_or(StrictJsonError::Malformed),
        b't' => scan_json_literal(bytes, index, b"true")
            .then_some(())
            .ok_or(StrictJsonError::Malformed),
        b'f' => scan_json_literal(bytes, index, b"false")
            .then_some(())
            .ok_or(StrictJsonError::Malformed),
        b'n' => scan_json_literal(bytes, index, b"null")
            .then_some(())
            .ok_or(StrictJsonError::Malformed),
        b'-' | b'0'..=b'9' => scan_json_number(bytes, index)
            .then_some(())
            .ok_or(StrictJsonError::Malformed),
        _ => Err(StrictJsonError::Malformed),
    }
}

fn scan_json_literal(bytes: &[u8], index: &mut usize, literal: &[u8]) -> bool {
    if bytes.len() - *index < literal.len() || &bytes[*index..*index + literal.len()] != literal {
        return false;
    }
    *index += literal.len();
    true
}

fn scan_json_key(bytes: &[u8], index: &mut usize) -> Option<Vec<u8>> {
    scan_json_string_decoded(bytes, index)
}

fn scan_json_string(bytes: &[u8], index: &mut usize) -> bool {
    scan_json_string_decoded(bytes, index).is_some()
}

/// Scan a JSON string and return its decoded bytes (`None` on malformed
/// strings or escapes). Used for validation and for decoded duplicate-key
/// comparison so `"\u0070rovider"` and `"provider"` compare equal.
fn scan_json_string_decoded(bytes: &[u8], index: &mut usize) -> Option<Vec<u8>> {
    if bytes.get(*index) != Some(&b'"') {
        return None;
    }
    *index += 1;
    let mut decoded = Vec::new();
    while *index < bytes.len() {
        let byte = bytes[*index];
        match byte {
            b'"' => {
                *index += 1;
                return Some(decoded);
            }
            b'\\' => {
                *index += 1;
                let escape = *bytes.get(*index)?;
                *index += 1;
                match escape {
                    b'"' => decoded.push(b'"'),
                    b'\\' => decoded.push(b'\\'),
                    b'/' => decoded.push(b'/'),
                    b'b' => decoded.push(0x08),
                    b'f' => decoded.push(0x0c),
                    b'n' => decoded.push(b'\n'),
                    b'r' => decoded.push(b'\r'),
                    b't' => decoded.push(b'\t'),
                    b'u' => {
                        let code = decode_hex4(bytes, index)?;
                        let scalar = if (0xD800..=0xDBFF).contains(&code) {
                            // High surrogate: a low surrogate escape must follow.
                            if bytes.get(*index) != Some(&b'\\')
                                || bytes.get(*index + 1) != Some(&b'u')
                            {
                                return None;
                            }
                            *index += 2;
                            let low = decode_hex4(bytes, index)?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return None;
                            }
                            0x10000 + ((u32::from(code) - 0xD800) << 10) + (u32::from(low) - 0xDC00)
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return None;
                        } else {
                            u32::from(code)
                        };
                        let ch = char::from_u32(scalar)?;
                        let mut buffer = [0u8; 4];
                        decoded.extend_from_slice(ch.encode_utf8(&mut buffer).as_bytes());
                    }
                    _ => return None,
                }
            }
            0x00..=0x1f => return None,
            _ => {
                decoded.push(byte);
                *index += 1;
            }
        }
    }
    None
}

fn decode_hex4(bytes: &[u8], index: &mut usize) -> Option<u16> {
    let slice = bytes.get(*index..*index + 4)?;
    let mut value = 0u16;
    for &byte in slice {
        let digit = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => return None,
        };
        value = value.checked_mul(16)?.checked_add(u16::from(digit))?;
    }
    *index += 4;
    Some(value)
}

fn scan_json_number(bytes: &[u8], index: &mut usize) -> bool {
    let start = *index;
    if bytes.get(*index) == Some(&b'-') {
        *index += 1;
    }
    match bytes.get(*index) {
        Some(b'0') => *index += 1,
        Some(b'1'..=b'9') => {
            while bytes.get(*index).is_some_and(u8::is_ascii_digit) {
                *index += 1;
            }
        }
        _ => return false,
    }
    if bytes.get(*index) == Some(&b'.') {
        *index += 1;
        if !bytes.get(*index).is_some_and(u8::is_ascii_digit) {
            return false;
        }
        while bytes.get(*index).is_some_and(u8::is_ascii_digit) {
            *index += 1;
        }
    }
    if matches!(bytes.get(*index), Some(b'e' | b'E')) {
        *index += 1;
        if matches!(bytes.get(*index), Some(b'+' | b'-')) {
            *index += 1;
        }
        if !bytes.get(*index).is_some_and(u8::is_ascii_digit) {
            return false;
        }
        while bytes.get(*index).is_some_and(u8::is_ascii_digit) {
            *index += 1;
        }
    }
    *index > start
}

/// Route-aware, currency-neutral live-call policy. Every failure path denies.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveCallPolicy {
    allow_live_calls: bool,
    routes: BTreeMap<LiveRouteKey, RouteBillingMode>,
    invalid: Option<LiveCallDenied>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AbortThresholds {
    pub total: BillingAmount,
    pub per_run: BillingAmount,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LiveCallAuthorization {
    pub route: LiveRouteKey,
    pub mode: RouteBillingMode,
}

impl LiveCallAuthorization {
    /// API-key abort thresholds (80 % of each ceiling); subscription routes
    /// carry no monetary ceiling.
    pub fn abort_thresholds(&self) -> Option<AbortThresholds> {
        match &self.mode {
            RouteBillingMode::ApiKey { total, per_run } => Some(AbortThresholds {
                total: total.abort_threshold(),
                per_run: per_run.abort_threshold(),
            }),
            RouteBillingMode::Subscription => None,
        }
    }

    /// This contract never authorizes separately billed fallback; subscription
    /// routes use plan quota only.
    pub fn paid_fallback_authorized(&self) -> bool {
        false
    }
}

impl LiveCallPolicy {
    /// Default policy: live provider calls are denied.
    pub fn deny_all() -> Self {
        Self {
            allow_live_calls: false,
            routes: BTreeMap::new(),
            invalid: None,
        }
    }

    /// Build a policy from already typed rules. Any invalid rule fails the
    /// whole configuration closed and authorizes nothing.
    pub fn from_values(allow_live_calls: bool, rules: Vec<LiveRouteRule>) -> Self {
        let mut routes = BTreeMap::new();
        let mut invalid = None;
        for rule in rules {
            if let Err(err) = rule.key.validate() {
                invalid = Some(err);
                break;
            }
            if let Err(err) = rule.mode.validate() {
                invalid = Some(err);
                break;
            }
            if routes.insert(rule.key, rule.mode).is_some() {
                invalid = Some(LiveCallDenied::InvalidRoutePolicy);
                break;
            }
        }
        if invalid.is_none() && routes.len() > MAX_LIVE_ROUTES {
            invalid = Some(LiveCallDenied::InvalidRoutePolicy);
        }
        if invalid.is_some() {
            routes.clear();
        }
        Self {
            allow_live_calls,
            routes,
            invalid,
        }
    }

    pub fn from_env() -> Self {
        let allow_live_calls = std::env::var(LIVE_CALLS_OPT_IN_ENV)
            .map(|value| value == "1")
            .unwrap_or(false);
        let parsed = match std::env::var(LIVE_ROUTES_ENV) {
            Ok(json) => parse_live_routes(&json),
            Err(_) => Ok(Vec::new()),
        };
        match parsed {
            Ok(rules) => Self::from_values(allow_live_calls, rules),
            Err(err) => Self {
                allow_live_calls,
                routes: BTreeMap::new(),
                invalid: Some(err),
            },
        }
    }

    pub fn authorize(&self, route: &LiveRouteKey) -> Result<LiveCallAuthorization, LiveCallDenied> {
        if !self.allow_live_calls {
            return Err(LiveCallDenied::NotAllowed);
        }
        if let Some(err) = &self.invalid {
            return Err(err.clone());
        }
        let mode = self
            .routes
            .get(route)
            .ok_or(LiveCallDenied::MissingRoutePolicy)?
            .clone();
        Ok(LiveCallAuthorization {
            route: route.clone(),
            mode,
        })
    }

    /// Read-only billing mode of a configured route rule; `None` when no rule
    /// is configured for the route or the rule set is invalid.
    pub fn route_mode(&self, route: &LiveRouteKey) -> Option<RouteBillingMode> {
        if self.invalid.is_some() {
            return None;
        }
        self.routes.get(route).cloned()
    }

    /// True only when the opt-in flag is set, the rule set is valid and at
    /// least one route is configured. Default CI fails when this is true.
    pub fn is_any_authorized(&self) -> bool {
        self.allow_live_calls && self.invalid.is_none() && !self.routes.is_empty()
    }

    /// Fixed label explaining why no route is authorized (default-CI guard);
    /// `None` when at least one route could be authorized.
    pub fn disabled_label(&self) -> Option<&'static str> {
        if self.is_any_authorized() {
            return None;
        }
        if !self.allow_live_calls {
            return Some(LiveCallDenied::NotAllowed.label());
        }
        if let Some(err) = &self.invalid {
            return Some(err.label());
        }
        Some(LiveCallDenied::MissingRoutePolicy.label())
    }

    pub fn route_count(&self) -> usize {
        self.routes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usd(amount: f64) -> BillingAmount {
        BillingAmount {
            currency: "USD".into(),
            amount,
        }
    }

    fn api_key_rule(provider: &str, account: &str, total: f64, per_run: f64) -> LiveRouteRule {
        LiveRouteRule {
            key: LiveRouteKey::new(provider, account),
            mode: RouteBillingMode::ApiKey {
                total: usd(total),
                per_run: usd(per_run),
            },
        }
    }

    #[test]
    fn default_policy_denies_live_calls() {
        let policy = LiveCallPolicy::deny_all();
        let route = LiveRouteKey::new("deepseek", "deepseek-api");
        assert_eq!(policy.authorize(&route), Err(LiveCallDenied::NotAllowed));
        assert_eq!(LiveCallDenied::NotAllowed.label(), "live_not_allowed");
        assert!(!policy.is_any_authorized());
    }

    #[test]
    fn allow_flag_without_rules_still_denies() {
        let policy = LiveCallPolicy::from_values(true, Vec::new());
        let route = LiveRouteKey::new("openai", "openai-sub");
        assert_eq!(
            policy.authorize(&route),
            Err(LiveCallDenied::MissingRoutePolicy)
        );
        assert!(!policy.is_any_authorized());
    }

    #[test]
    fn api_key_route_authorizes_with_currency_neutral_abort_thresholds() {
        let rule = api_key_rule("deepseek", "deepseek-api", 10.0, 2.0);
        let policy = LiveCallPolicy::from_values(true, vec![rule]);
        assert!(policy.is_any_authorized());
        let auth = policy
            .authorize(&LiveRouteKey::new("deepseek", "deepseek-api"))
            .expect("authorized");
        assert_eq!(auth.mode.as_str(), "api_key");
        let thresholds = auth.abort_thresholds().expect("thresholds");
        assert_eq!(thresholds.total, usd(8.0));
        assert_eq!(thresholds.per_run, usd(1.6));
        assert!(!auth.paid_fallback_authorized());
        assert_eq!(
            policy.authorize(&LiveRouteKey::new("openai", "openai-sub")),
            Err(LiveCallDenied::MissingRoutePolicy)
        );
    }

    #[test]
    fn other_currencies_are_accepted_and_never_converted() {
        let rule = LiveRouteRule {
            key: LiveRouteKey::new("deepseek", "deepseek-jp"),
            mode: RouteBillingMode::ApiKey {
                total: BillingAmount {
                    currency: "JPY".into(),
                    amount: 1500.0,
                },
                per_run: BillingAmount {
                    currency: "JPY".into(),
                    amount: 300.0,
                },
            },
        };
        let policy = LiveCallPolicy::from_values(true, vec![rule]);
        let auth = policy
            .authorize(&LiveRouteKey::new("deepseek", "deepseek-jp"))
            .expect("authorized");
        let thresholds = auth.abort_thresholds().expect("thresholds");
        assert_eq!(thresholds.total.currency, "JPY");
        assert_eq!(thresholds.total.amount, 1200.0);
        assert_eq!(thresholds.per_run.amount, 240.0);
    }

    #[test]
    fn subscription_route_has_no_monetary_ceiling_and_no_fallback() {
        let rule = LiveRouteRule {
            key: LiveRouteKey::new("openai", "openai-sub"),
            mode: RouteBillingMode::Subscription,
        };
        let policy = LiveCallPolicy::from_values(true, vec![rule]);
        let auth = policy
            .authorize(&LiveRouteKey::new("openai", "openai-sub"))
            .expect("authorized");
        assert_eq!(auth.mode.as_str(), "subscription");
        assert!(auth.abort_thresholds().is_none());
        assert!(!auth.paid_fallback_authorized());
    }

    #[test]
    fn invalid_rules_fail_the_whole_configuration_closed() {
        let mut bad_amount = api_key_rule("deepseek", "deepseek-api", 10.0, 2.0);
        if let RouteBillingMode::ApiKey { total, .. } = &mut bad_amount.mode {
            total.amount = f64::NAN;
        }
        let good = api_key_rule("openai", "openai-api", 10.0, 2.0);
        let policy = LiveCallPolicy::from_values(true, vec![good.clone(), bad_amount]);
        assert_eq!(
            policy.authorize(&good.key),
            Err(LiveCallDenied::InvalidCostCeiling)
        );
        assert!(!policy.is_any_authorized());
        assert_eq!(policy.route_count(), 0);
    }

    #[test]
    fn per_run_above_total_and_currency_mismatch_are_refused() {
        let mut rule = api_key_rule("deepseek", "deepseek-api", 10.0, 2.0);
        if let RouteBillingMode::ApiKey { per_run, .. } = &mut rule.mode {
            per_run.amount = 12.0;
        }
        assert_eq!(
            LiveCallPolicy::from_values(true, vec![rule])
                .authorize(&LiveRouteKey::new("deepseek", "deepseek-api")),
            Err(LiveCallDenied::PerRunExceedsTotal)
        );
        let mut mixed = api_key_rule("deepseek", "deepseek-api", 10.0, 2.0);
        if let RouteBillingMode::ApiKey { per_run, .. } = &mut mixed.mode {
            per_run.currency = "EUR".into();
        }
        assert_eq!(
            LiveCallPolicy::from_values(true, vec![mixed])
                .authorize(&LiveRouteKey::new("deepseek", "deepseek-api")),
            Err(LiveCallDenied::CurrencyMismatch)
        );
    }

    #[test]
    fn parse_live_routes_is_strict_and_fail_closed() {
        let valid = r#"[
            {"provider":"deepseek","account_id":"deepseek-api","mode":"api_key",
             "total":{"amount":10,"currency":"USD"},"per_run":{"amount":2,"currency":"USD"}},
            {"provider":"openai","account_id":"openai-sub","mode":"subscription"},
            {"provider":"anthropic","account_id":"anthropic-sub","mode":"subscription"}
        ]"#;
        let rules = parse_live_routes(valid).expect("valid rules");
        assert_eq!(rules.len(), 3);
        let policy = LiveCallPolicy::from_values(true, rules);
        assert_eq!(policy.route_count(), 3);

        let cases = [
            r#"[{"provider":"x","account_id":"y","mode":"subscription","cost_ceiling_eur":5}]"#,
            r#"[{"provider":"x","account_id":"y","mode":"free"}]"#,
            r#"[{"provider":"x","account_id":"y","mode":"api_key","total":{"amount":1,"currency":"EUR"}}]"#,
            r#"[{"provider":"x","account_id":"y","mode":"subscription","total":{"amount":1,"currency":"EUR"}}]"#,
            r#"[{"provider":"x","account_id":"y","mode":"subscription"},{"provider":"x","account_id":"y","mode":"subscription"}]"#,
            r#"[{"provider":"x/y","account_id":"y","mode":"subscription"}]"#,
            r#"[{"provider":"","account_id":"y","mode":"subscription"}]"#,
            r#"{"provider":"x","account_id":"y","mode":"subscription"}"#,
        ];
        for case in cases {
            let err = parse_live_routes(case).expect_err("must fail closed");
            assert_eq!(err, LiveCallDenied::InvalidRoutePolicy, "case: {case}");
        }

        let lowercase = r#"[{"provider":"x","account_id":"y","mode":"api_key",
            "total":{"amount":10,"currency":"usd"},"per_run":{"amount":2,"currency":"usd"}}]"#;
        assert_eq!(
            parse_live_routes(lowercase),
            Err(LiveCallDenied::InvalidCurrency)
        );
        let zero = r#"[{"provider":"x","account_id":"y","mode":"api_key",
            "total":{"amount":0,"currency":"USD"},"per_run":{"amount":2,"currency":"USD"}}]"#;
        assert_eq!(
            parse_live_routes(zero),
            Err(LiveCallDenied::InvalidCostCeiling)
        );
        let over = format!(
            "[{}]",
            (0..=MAX_LIVE_ROUTES)
                .map(|i| format!(r#"{{"provider":"p{i}","account_id":"a","mode":"subscription"}}"#))
                .collect::<Vec<_>>()
                .join(",")
        );
        assert_eq!(
            parse_live_routes(&over),
            Err(LiveCallDenied::InvalidRoutePolicy)
        );
    }

    #[test]
    fn model_id_shape_is_bounded() {
        assert!(valid_live_model_id("gpt-5:2026"));
        assert!(!valid_live_model_id(""));
        assert!(!valid_live_model_id("has space"));
        assert!(!valid_live_model_id(&"a".repeat(MAX_MODEL_ID_CHARS + 1)));
    }

    #[test]
    fn duplicate_json_keys_and_rule_order_fail_closed() {
        let duplicate =
            r#"[{"provider":"x","account_id":"y","mode":"subscription","mode":"subscription"}]"#;
        assert_eq!(
            parse_live_routes(duplicate),
            Err(LiveCallDenied::InvalidRoutePolicy)
        );
        // Rule order: rule 0 lowercase currency is reported before a rule 1
        // unknown key, and the whole configuration is refused.
        let ordered = r#"[
            {"provider":"a","account_id":"b","mode":"api_key",
             "total":{"amount":10,"currency":"usd"},"per_run":{"amount":2,"currency":"usd"}},
            {"provider":"c","account_id":"d","mode":"subscription","unknown":true}
        ]"#;
        assert_eq!(
            parse_live_routes(ordered),
            Err(LiveCallDenied::InvalidCurrency)
        );
        let nested_duplicate = r#"[{"provider":"a","account_id":"b","mode":"api_key",
            "total":{"amount":10,"amount":20,"currency":"USD"},
            "per_run":{"amount":2,"currency":"USD"}}]"#;
        assert_eq!(
            parse_live_routes(nested_duplicate),
            Err(LiveCallDenied::InvalidRoutePolicy)
        );
        assert!(strict_json_without_duplicate_keys(
            r#"{"a":1,"b":[1,2,{"c":true}]}"#
        ));
        assert!(!strict_json_without_duplicate_keys(r#"{"a":1,"a":2}"#));
        assert!(!strict_json_without_duplicate_keys(r#"{"a":1,}"#));
        assert_eq!(
            strict_json_scan(r#"{"a":1,"a":2}"#),
            Err(StrictJsonError::DuplicateKey)
        );
        assert_eq!(
            strict_json_scan(r#"{"a":1,}"#),
            Err(StrictJsonError::Malformed)
        );
        let deep = format!("{}0{}", "[".repeat(33), "]".repeat(33));
        assert_eq!(strict_json_scan(&deep), Err(StrictJsonError::DepthExceeded));
    }

    #[test]
    fn recorded_cost_may_be_zero_but_ceilings_may_not() {
        let zero = BillingAmount {
            currency: "USD".into(),
            amount: 0.0,
        };
        assert_eq!(zero.validate(), Err(LiveCallDenied::InvalidCostCeiling));
        assert_eq!(zero.validate_record_cost(), Ok(()));
        let negative = BillingAmount {
            currency: "USD".into(),
            amount: -1.0,
        };
        assert_eq!(
            negative.validate_record_cost(),
            Err(LiveCallDenied::InvalidCostCeiling)
        );
        assert_eq!(
            BillingAmount {
                currency: "usd".into(),
                amount: 0.0
            }
            .validate_record_cost(),
            Err(LiveCallDenied::InvalidCurrency)
        );
    }

    #[test]
    fn escaped_duplicate_keys_and_null_subscription_fields_fail_closed() {
        let escaped =
            r#"[{"provider":"a","\u0070rovider":"b","account_id":"c","mode":"subscription"}]"#;
        assert_eq!(
            parse_live_routes(escaped),
            Err(LiveCallDenied::InvalidRoutePolicy)
        );
        let null_subscription =
            r#"[{"provider":"a","account_id":"b","mode":"subscription","total":null}]"#;
        assert_eq!(
            parse_live_routes(null_subscription),
            Err(LiveCallDenied::InvalidRoutePolicy)
        );
        let valid = r#"[{"provider":"a","account_id":"b","mode":"subscription","total":null}]"#;
        assert!(strict_json_without_duplicate_keys(valid));
        assert!(!strict_json_without_duplicate_keys(r#"{"p":1,"\u0070":2}"#));
        assert!(!strict_json_without_duplicate_keys(r#"{"a":"\q"}"#));
        // Escaped surrogate pairs are valid JSON strings; lone surrogates fail.
        assert!(strict_json_without_duplicate_keys(
            r#"{"a":"\uD83D\uDE00"}"#
        ));
        assert!(!strict_json_without_duplicate_keys(r#"{"a":"\uD83D"}"#));
        assert!(!strict_json_without_duplicate_keys(r#"{"a":"\uDE00"}"#));
        assert!(!strict_json_without_duplicate_keys(r#"{"a":"\uD83Dx"}"#));
    }

    #[test]
    fn typed_rule_validation_precedes_the_route_count() {
        let mut rules: Vec<LiveRouteRule> = (0..=MAX_LIVE_ROUTES)
            .map(|i| LiveRouteRule {
                key: LiveRouteKey::new(format!("p{i}"), "a"),
                mode: RouteBillingMode::Subscription,
            })
            .collect();
        rules[0].mode = RouteBillingMode::ApiKey {
            total: BillingAmount {
                currency: "usd".into(),
                amount: 10.0,
            },
            per_run: BillingAmount {
                currency: "usd".into(),
                amount: 2.0,
            },
        };
        let policy = LiveCallPolicy::from_values(true, rules);
        assert_eq!(
            policy.authorize(&LiveRouteKey::new("p0", "a")),
            Err(LiveCallDenied::InvalidCurrency)
        );
        let too_many: Vec<LiveRouteRule> = (0..=MAX_LIVE_ROUTES)
            .map(|i| LiveRouteRule {
                key: LiveRouteKey::new(format!("p{i}"), "a"),
                mode: RouteBillingMode::Subscription,
            })
            .collect();
        assert_eq!(
            LiveCallPolicy::from_values(true, too_many).authorize(&LiveRouteKey::new("p0", "a")),
            Err(LiveCallDenied::InvalidRoutePolicy)
        );
        assert_eq!(
            LiveCallPolicy::deny_all().disabled_label(),
            Some("live_not_allowed")
        );
        assert_eq!(
            LiveCallPolicy::from_values(
                true,
                vec![LiveRouteRule {
                    key: LiveRouteKey::new("openai", "sub"),
                    mode: RouteBillingMode::Subscription,
                }]
            )
            .disabled_label(),
            None
        );
    }

    #[test]
    fn exactly_max_routes_are_accepted() {
        let rules: Vec<LiveRouteRule> = (0..MAX_LIVE_ROUTES)
            .map(|i| LiveRouteRule {
                key: LiveRouteKey::new(format!("p{i}"), "a"),
                mode: RouteBillingMode::Subscription,
            })
            .collect();
        let policy = LiveCallPolicy::from_values(true, rules);
        assert!(policy.is_any_authorized());
        assert_eq!(policy.route_count(), MAX_LIVE_ROUTES);
    }

    #[test]
    fn opt_in_flag_is_required_even_with_valid_routes() {
        let rule = LiveRouteRule {
            key: LiveRouteKey::new("openai", "sub"),
            mode: RouteBillingMode::Subscription,
        };
        let policy = LiveCallPolicy::from_values(false, vec![rule.clone()]);
        assert!(!policy.is_any_authorized());
        assert_eq!(policy.authorize(&rule.key), Err(LiveCallDenied::NotAllowed));
        assert_eq!(policy.disabled_label(), Some("live_not_allowed"));
        let allowed = LiveCallPolicy::from_values(true, vec![rule]);
        assert_eq!(allowed.disabled_label(), None);
    }
}
