use std::collections::BTreeMap;
use std::path::Path;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use impkeeper_core::clock::Clock;
use impkeeper_core::live::{
    AbortThresholds, BillingAmount, LiveCallDenied, LiveCallPolicy, LiveRouteKey, RouteBillingMode,
    SUBSCRIPTION_MAX_RUNS_PER_DAY, valid_billing_currency, valid_live_model_id, valid_route_id,
};

use crate::client::{CallContext, ProviderClient, ProviderError};
use crate::contract::{NormalizedEvent, ProviderRequest};

/// Fixed failure-kind labels recorded for a `failed` live-smoke run: the
/// normalized provider error kinds plus the client-level provider error
/// classes. They never carry raw provider bodies or credentials.
pub const FAILURE_KINDS: [&str; 21] = [
    "rate_limited",
    "quota_exhausted",
    "auth_expired",
    "auth_revoked",
    "malformed",
    "disconnected",
    "timeout",
    "cancelled",
    "invalid_request",
    "server_error",
    "consent_required",
    "experimental_opt_in_required",
    "project_policy_denied",
    "pinned_model_mismatch",
    "unsupported_feature",
    "request_invalid",
    "credential_unavailable",
    "waiting_for_credential",
    "transport_denied",
    "adapter_error",
    "credential_error",
];

/// True when the label is one of the fixed failure kinds.
pub fn valid_failure_kind(kind: &str) -> bool {
    FAILURE_KINDS.contains(&kind)
}

/// Map a client-level provider error (the call returned `Err`, not an error
/// event) to its fixed failure-kind label.
pub fn provider_error_failure_kind(error: &ProviderError) -> &'static str {
    match error {
        ProviderError::ConsentRequired => "consent_required",
        ProviderError::ExperimentalOptInRequired => "experimental_opt_in_required",
        // Unreachable for the built-in `public` prompt.
        ProviderError::ProjectPolicyDenied(_) | ProviderError::DisclosureRefused(_) => {
            "project_policy_denied"
        }
        ProviderError::PinnedModelMismatch => "pinned_model_mismatch",
        ProviderError::UnsupportedFeature(_) => "unsupported_feature",
        ProviderError::RequestInvalid(_) => "request_invalid",
        ProviderError::CredentialUnavailable => "credential_unavailable",
        ProviderError::WaitingForCredential => "waiting_for_credential",
        ProviderError::TransportDenied(_) => "transport_denied",
        ProviderError::Adapter(_) => "adapter_error",
        ProviderError::Credential(_) => "credential_error",
    }
}

/// Failure kinds a provider returns when it refuses a request. A run with an
/// HTTP 4xx response status whose events are only such errors was refused
/// before any generation, so it does not latch `cost_unknown`. The same kinds
/// inside a 2xx response (for example a mid-stream error frame) still latch.
pub const PRE_BILLING_REJECTION_KINDS: [&str; 5] = [
    "rate_limited",
    "quota_exhausted",
    "auth_expired",
    "auth_revoked",
    "invalid_request",
];

fn is_pre_billing_rejection(
    events: &Result<Vec<NormalizedEvent>, ProviderError>,
    http_status: Option<u16>,
) -> bool {
    if !http_status.is_some_and(|status| (400..500).contains(&status)) {
        return false;
    }
    match events {
        Ok(events) => {
            !events.is_empty()
                && events.iter().all(|event| {
                    matches!(
                        event,
                        NormalizedEvent::Error { kind, .. }
                            if PRE_BILLING_REJECTION_KINDS.contains(&kind.as_str())
                    )
                })
        }
        Err(_) => false,
    }
}

/// Version of the persisted live-smoke ledger file.
pub const LIVE_SMOKE_LEDGER_VERSION: u32 = 1;
/// Maximum records kept in one ledger; a full ledger fails closed.
pub const MAX_LEDGER_RECORDS: usize = 256;
/// Maximum recorded subscription run dates per route (64 days at the daily
/// cap of 10 runs per UTC day).
pub const MAX_SUBSCRIPTION_DATES: usize = 640;

/// Fail-closed errors of the live-smoke harness. Denials carry a fixed label.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum LiveSmokeError {
    #[error("live smoke denied: {0}")]
    Denied(LiveCallDenied),
    #[error("live smoke ledger is invalid")]
    LedgerInvalid,
    #[error("live smoke ledger could not be written")]
    LedgerIo,
}

impl From<LiveCallDenied> for LiveSmokeError {
    fn from(value: LiveCallDenied) -> Self {
        Self::Denied(value)
    }
}

impl LiveSmokeError {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Denied(denied) => denied.label(),
            Self::LedgerInvalid => "live_ledger_invalid",
            Self::LedgerIo => "live_ledger_io",
        }
    }
}

/// Per-route persisted spend and daily-cap state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveRouteSpend {
    /// Billing currency of the route; present for API-key routes.
    pub currency: Option<String>,
    /// Total recorded spend in the route billing currency (no conversion).
    pub total_spent: f64,
    /// Latched when an API-key run produced no measurable cost.
    pub cost_unknown: bool,
    /// Latched when an API-key run exceeded the per-run or total ceiling.
    pub over_limit: bool,
    /// UTC run dates of subscription/OAuth smoke runs, sorted and unique.
    pub subscription_run_dates: Vec<String>,
}

impl Default for LiveRouteSpend {
    fn default() -> Self {
        Self {
            currency: None,
            total_spent: 0.0,
            cost_unknown: false,
            over_limit: false,
            subscription_run_dates: Vec::new(),
        }
    }
}

/// One recorded live smoke run. Never contains credentials or raw responses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveSmokeRecord {
    pub provider: String,
    pub account_id: String,
    pub route_mode: String,
    pub model_id: String,
    pub run_date: String,
    pub outcome: String,
    /// Fixed failure-kind label of a failed run; `None` on completed runs and
    /// on legacy records written before the field existed.
    #[serde(default)]
    pub failure_kind: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub cost: Option<BillingAmount>,
    pub plan_quota_used: bool,
    pub aborted_at_threshold: bool,
}

/// Persisted live-smoke ledger. Stored as a local JSON file; invalid files
/// fail closed and are never rewritten.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveSmokeLedger {
    pub version: u32,
    pub routes: BTreeMap<String, LiveRouteSpend>,
    pub records: Vec<LiveSmokeRecord>,
}

impl Default for LiveSmokeLedger {
    fn default() -> Self {
        Self {
            version: LIVE_SMOKE_LEDGER_VERSION,
            routes: BTreeMap::new(),
            records: Vec::new(),
        }
    }
}

impl LiveSmokeLedger {
    pub fn load(path: &Path) -> Result<Self, LiveSmokeError> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(_) => return Err(LiveSmokeError::LedgerIo),
        };
        let text = std::str::from_utf8(&bytes).map_err(|_| LiveSmokeError::LedgerInvalid)?;
        if !impkeeper_core::live::strict_json_without_duplicate_keys(text) {
            return Err(LiveSmokeError::LedgerInvalid);
        }
        let ledger: Self =
            serde_json::from_slice(&bytes).map_err(|_| LiveSmokeError::LedgerInvalid)?;
        ledger.validate()?;
        Ok(ledger)
    }

    pub fn save(&self, path: &Path) -> Result<(), LiveSmokeError> {
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|_| LiveSmokeError::LedgerInvalid)?;
        static TEMP_NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nonce = TEMP_NONCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut tmp = path.as_os_str().to_os_string();
        tmp.push(format!(".tmp.{}.{nonce}", std::process::id()));
        let tmp = std::path::PathBuf::from(tmp);
        let write_result = (|| -> std::io::Result<()> {
            use std::io::Write;
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp, path)
        })();
        if write_result.is_err() {
            let _ = std::fs::remove_file(&tmp);
            return Err(LiveSmokeError::LedgerIo);
        }
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        // Best-effort directory fsync after a successful rename.
        let _ = std::fs::File::open(parent).and_then(|dir| dir.sync_all());
        Ok(())
    }

    pub fn validate(&self) -> Result<(), LiveSmokeError> {
        if self.version != LIVE_SMOKE_LEDGER_VERSION {
            return Err(LiveSmokeError::LedgerInvalid);
        }
        if self.records.len() > MAX_LEDGER_RECORDS {
            return Err(LiveSmokeError::LedgerInvalid);
        }
        for (key, state) in &self.routes {
            let Some((provider, account_id)) = key.split_once('/') else {
                return Err(LiveSmokeError::LedgerInvalid);
            };
            if !valid_route_id(provider) || !valid_route_id(account_id) {
                return Err(LiveSmokeError::LedgerInvalid);
            }
            if let Some(currency) = &state.currency
                && !valid_billing_currency(currency)
            {
                return Err(LiveSmokeError::LedgerInvalid);
            }
            if !state.total_spent.is_finite() || state.total_spent < 0.0 {
                return Err(LiveSmokeError::LedgerInvalid);
            }
            if state.total_spent > 0.0 && state.currency.is_none() {
                return Err(LiveSmokeError::LedgerInvalid);
            }
            if state.subscription_run_dates.len() > MAX_SUBSCRIPTION_DATES {
                return Err(LiveSmokeError::LedgerInvalid);
            }
            let mut previous: Option<jiff::civil::Date> = None;
            let mut runs_on_previous_day = 0u32;
            for date in &state.subscription_run_dates {
                if !valid_canonical_utc_date(date) {
                    return Err(LiveSmokeError::LedgerInvalid);
                }
                let parsed: jiff::civil::Date =
                    date.parse().map_err(|_| LiveSmokeError::LedgerInvalid)?;
                match previous {
                    Some(prev) if parsed < prev => return Err(LiveSmokeError::LedgerInvalid),
                    Some(prev) if parsed == prev => {
                        runs_on_previous_day += 1;
                        if runs_on_previous_day > SUBSCRIPTION_MAX_RUNS_PER_DAY {
                            return Err(LiveSmokeError::LedgerInvalid);
                        }
                    }
                    Some(_) | None => runs_on_previous_day = 1,
                }
                previous = Some(parsed);
            }
        }
        for record in &self.records {
            if !valid_route_id(&record.provider) || !valid_route_id(&record.account_id) {
                return Err(LiveSmokeError::LedgerInvalid);
            }
            if !matches!(record.route_mode.as_str(), "api_key" | "subscription") {
                return Err(LiveSmokeError::LedgerInvalid);
            }
            if !valid_live_model_id(&record.model_id) {
                return Err(LiveSmokeError::LedgerInvalid);
            }
            if !valid_canonical_utc_date(&record.run_date) {
                return Err(LiveSmokeError::LedgerInvalid);
            }
            if !matches!(record.outcome.as_str(), "completed" | "failed") {
                return Err(LiveSmokeError::LedgerInvalid);
            }
            if let Some(kind) = &record.failure_kind
                && !valid_failure_kind(kind)
            {
                return Err(LiveSmokeError::LedgerInvalid);
            }
            if record.outcome == "completed" && record.failure_kind.is_some() {
                return Err(LiveSmokeError::LedgerInvalid);
            }
            match record.route_mode.as_str() {
                "subscription" if record.cost.is_some() || !record.plan_quota_used => {
                    return Err(LiveSmokeError::LedgerInvalid);
                }
                "api_key" if record.plan_quota_used => {
                    return Err(LiveSmokeError::LedgerInvalid);
                }
                _ => {}
            }
            if let Some(cost) = &record.cost {
                cost.validate_record_cost()
                    .map_err(|_| LiveSmokeError::LedgerInvalid)?;
                let key = format!("{}/{}", record.provider, record.account_id);
                if let Some(state) = self.routes.get(&key) {
                    match state.currency.as_deref() {
                        Some(currency) if currency != cost.currency => {
                            return Err(LiveSmokeError::LedgerInvalid);
                        }
                        None => return Err(LiveSmokeError::LedgerInvalid),
                        Some(_) => {}
                    }
                } else {
                    return Err(LiveSmokeError::LedgerInvalid);
                }
            }
        }
        Ok(())
    }
}

fn valid_canonical_utc_date(value: &str) -> bool {
    if value.len() != 10 || value.as_bytes()[4] != b'-' || value.as_bytes()[7] != b'-' {
        return false;
    }
    match value.parse::<jiff::civil::Date>() {
        Ok(date) => date.to_string() == value,
        Err(_) => false,
    }
}

fn utc_run_date(now_unix_seconds: i64) -> Result<String, LiveSmokeError> {
    let timestamp =
        Timestamp::from_second(now_unix_seconds).map_err(|_| LiveSmokeError::LedgerInvalid)?;
    let date = timestamp.to_zoned_datetime(TimeZone::UTC).date();
    Ok(date.to_string())
}

/// Preflight plan for one explicit live smoke run.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveSmokePlan {
    pub route: LiveRouteKey,
    pub mode: RouteBillingMode,
    pub model_id: String,
    pub run_date: String,
    pub abort_thresholds: Option<AbortThresholds>,
}

/// Cheapest safe preflight: authorize the route, validate the model id, check
/// the persisted spend/daily state and return the planned run bounds. Never
/// modifies the ledger and never performs a provider call.
pub fn plan_live_smoke_run(
    policy: &LiveCallPolicy,
    ledger: &LiveSmokeLedger,
    route: &LiveRouteKey,
    model_id: &str,
    clock: &dyn Clock,
) -> Result<LiveSmokePlan, LiveSmokeError> {
    ledger.validate()?;
    let authorization = policy.authorize(route)?;
    if !valid_live_model_id(model_id) {
        return Err(LiveSmokeError::Denied(LiveCallDenied::InvalidModel));
    }
    if ledger.records.len() >= MAX_LEDGER_RECORDS {
        return Err(LiveSmokeError::LedgerInvalid);
    }
    let run_date = utc_run_date(clock.now_unix_seconds())?;
    let key = route.ledger_key();
    let state = ledger.routes.get(&key);
    let abort_thresholds = match &authorization.mode {
        RouteBillingMode::ApiKey { total, per_run } => {
            let (spent, currency, cost_unknown, over_limit) = match state {
                Some(state) => (
                    state.total_spent,
                    state.currency.as_deref(),
                    state.cost_unknown,
                    state.over_limit,
                ),
                None => (0.0, None, false, false),
            };
            if let Some(currency) = currency
                && currency != total.currency
            {
                return Err(LiveSmokeError::Denied(LiveCallDenied::CurrencyMismatch));
            }
            if cost_unknown {
                return Err(LiveSmokeError::Denied(LiveCallDenied::CostUnknown));
            }
            if over_limit || spent >= total.amount {
                return Err(LiveSmokeError::Denied(LiveCallDenied::CeilingReached));
            }
            if spent >= total.abort_threshold().amount {
                return Err(LiveSmokeError::Denied(
                    LiveCallDenied::TotalAbortThresholdReached,
                ));
            }
            if round_amount(spent + per_run.amount) > total.amount {
                return Err(LiveSmokeError::Denied(LiveCallDenied::CeilingReached));
            }
            Some(AbortThresholds {
                total: total.abort_threshold(),
                per_run: per_run.abort_threshold(),
            })
        }
        RouteBillingMode::Subscription => {
            let runs = state
                .map(|state| state.subscription_run_dates.as_slice())
                .unwrap_or(&[]);
            if runs.len() >= MAX_SUBSCRIPTION_DATES {
                return Err(LiveSmokeError::LedgerInvalid);
            }
            let runs_today = runs
                .iter()
                .filter(|date| date.as_str() == run_date.as_str())
                .count();
            if runs_today >= SUBSCRIPTION_MAX_RUNS_PER_DAY as usize {
                return Err(LiveSmokeError::Denied(
                    LiveCallDenied::SubscriptionDailyCapReached,
                ));
            }
            None
        }
    };
    Ok(LiveSmokePlan {
        route: route.clone(),
        mode: authorization.mode,
        model_id: model_id.to_string(),
        run_date,
        abort_thresholds,
    })
}

/// Executed live smoke run recorded in the ledger.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveSmokeOutcome {
    pub record: LiveSmokeRecord,
    pub total_spent: Option<f64>,
    pub paid_fallback_authorized: bool,
}

#[derive(Debug, Clone)]
struct ApiKeyPricing {
    input_price_per_million: f64,
    output_price_per_million: f64,
    currency: String,
}

fn round_amount(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

fn api_key_pricing(
    client: &ProviderClient,
    currency: &str,
) -> Result<ApiKeyPricing, LiveCallDenied> {
    let capabilities = client.capabilities();
    let (Some(input), Some(output)) = (
        capabilities.input_price_per_million,
        capabilities.output_price_per_million,
    ) else {
        return Err(LiveCallDenied::MissingPricing);
    };
    let Some(price_currency) = capabilities.price_currency.as_deref() else {
        return Err(LiveCallDenied::MissingPricing);
    };
    if !input.is_finite() || input <= 0.0 || !output.is_finite() || output < 0.0 {
        return Err(LiveCallDenied::MissingPricing);
    }
    if !valid_billing_currency(price_currency) {
        return Err(LiveCallDenied::MissingPricing);
    }
    if price_currency != currency {
        return Err(LiveCallDenied::CurrencyMismatch);
    }
    Ok(ApiKeyPricing {
        input_price_per_million: input,
        output_price_per_million: output,
        currency: price_currency.to_string(),
    })
}

/// Execute one explicit live smoke run through the existing provider client
/// boundary. The policy and ledger are enforced before any provider call; a
/// failed provider call is recorded as a failed run (consuming the
/// subscription daily slot) and adds no spend. No paid fallback exists.
pub fn run_live_smoke(
    client: &ProviderClient,
    context: &CallContext,
    request: &ProviderRequest,
    policy: &LiveCallPolicy,
    ledger: &mut LiveSmokeLedger,
    clock: &dyn Clock,
) -> Result<LiveSmokeOutcome, LiveSmokeError> {
    let route = LiveRouteKey::new(
        client.adapter().kind().as_str(),
        context.account_id.as_str(),
    );
    let plan = plan_live_smoke_run(policy, ledger, &route, &request.model_id, clock)?;
    let pricing = match &plan.mode {
        RouteBillingMode::ApiKey { total, .. } => Some(api_key_pricing(client, &total.currency)?),
        RouteBillingMode::Subscription => None,
    };
    let billing_currency = match &plan.mode {
        RouteBillingMode::ApiKey { total, .. } => Some(total.currency.clone()),
        RouteBillingMode::Subscription => None,
    };
    let key = route.ledger_key();
    if let Some(currency) = &billing_currency {
        let state = ledger.routes.entry(key.clone()).or_default();
        match &state.currency {
            Some(existing) if existing != currency => {
                return Err(LiveSmokeError::Denied(LiveCallDenied::CurrencyMismatch));
            }
            Some(_) => {}
            None => state.currency = Some(currency.clone()),
        }
    }
    if matches!(plan.mode, RouteBillingMode::Subscription) {
        let state = ledger.routes.entry(key.clone()).or_default();
        let insert_at = state
            .subscription_run_dates
            .partition_point(|date| date.as_str() < plan.run_date.as_str());
        state
            .subscription_run_dates
            .insert(insert_at, plan.run_date.clone());
    }

    let (events, http_status) = client.call_reporting_status(context, request);
    let (call_failed, failure_kind, usage) = match &events {
        Ok(events) => {
            let kind = events.iter().find_map(|event| match event {
                NormalizedEvent::Error { kind, .. } => Some(kind.as_str()),
                _ => None,
            });
            let usage = events.iter().rev().find_map(|event| match event {
                NormalizedEvent::Usage {
                    input_tokens,
                    output_tokens,
                    total_tokens,
                    ..
                } => Some((*input_tokens, *output_tokens, *total_tokens)),
                _ => None,
            });
            (kind.is_some(), kind.map(str::to_string), usage)
        }
        Err(error) => (
            true,
            Some(provider_error_failure_kind(error).to_string()),
            None,
        ),
    };

    let pre_billing_rejection =
        call_failed && usage.is_none() && is_pre_billing_rejection(&events, http_status);

    let mut record = LiveSmokeRecord {
        provider: plan.route.provider.clone(),
        account_id: plan.route.account_id.clone(),
        route_mode: plan.mode.as_str().to_string(),
        model_id: plan.model_id.clone(),
        run_date: plan.run_date.clone(),
        outcome: "failed".to_string(),
        failure_kind,
        input_tokens: None,
        output_tokens: None,
        total_tokens: None,
        cost: None,
        plan_quota_used: matches!(plan.mode, RouteBillingMode::Subscription),
        aborted_at_threshold: false,
    };
    let mut total_spent = None;

    match &plan.mode {
        RouteBillingMode::ApiKey { total, per_run } => {
            if !call_failed && matches!(usage, Some((Some(_), Some(_), _))) {
                let Some((Some(input), Some(output), total_tokens)) = usage else {
                    return Err(LiveSmokeError::LedgerInvalid);
                };
                let Some(pricing) = pricing.as_ref() else {
                    return Err(LiveSmokeError::LedgerInvalid);
                };
                let amount = round_amount(
                    input as f64 * pricing.input_price_per_million / 1_000_000.0
                        + output as f64 * pricing.output_price_per_million / 1_000_000.0,
                );
                let cost = BillingAmount {
                    currency: pricing.currency.clone(),
                    amount,
                };
                if cost.validate_record_cost().is_err() {
                    ledger.routes.entry(key.clone()).or_default().cost_unknown = true;
                    record.input_tokens = Some(input);
                    record.output_tokens = Some(output);
                    record.total_tokens = total_tokens;
                    record.outcome = "failed".to_string();
                    ledger.records.push(record.clone());
                    return Ok(LiveSmokeOutcome {
                        record,
                        total_spent: None,
                        paid_fallback_authorized: false,
                    });
                }
                let state = ledger.routes.entry(key.clone()).or_default();
                let new_total = round_amount(state.total_spent + cost.amount);
                let over_limit = cost.amount > per_run.amount || new_total > total.amount;
                state.total_spent = new_total;
                if over_limit {
                    state.over_limit = true;
                }
                let aborted = over_limit
                    || cost.amount >= per_run.abort_threshold().amount
                    || new_total >= total.abort_threshold().amount;
                record.input_tokens = Some(input);
                record.output_tokens = Some(output);
                record.total_tokens = total_tokens;
                record.cost = Some(cost);
                record.outcome = if over_limit {
                    "failed".to_string()
                } else {
                    "completed".to_string()
                };
                record.aborted_at_threshold = aborted;
                total_spent = Some(new_total);
            } else {
                if let Some((input, output, total)) = usage {
                    record.input_tokens = input;
                    record.output_tokens = output;
                    record.total_tokens = total;
                }
                record.outcome = "failed".to_string();
                if !pre_billing_rejection {
                    ledger.routes.entry(key.clone()).or_default().cost_unknown = true;
                }
            }
        }
        RouteBillingMode::Subscription => {
            if let Some((input, output, total)) = usage {
                record.input_tokens = input;
                record.output_tokens = output;
                record.total_tokens = total;
            }
            record.outcome = if call_failed {
                "failed".to_string()
            } else {
                "completed".to_string()
            };
        }
    }
    ledger.records.push(record.clone());
    Ok(LiveSmokeOutcome {
        record,
        total_spent,
        paid_fallback_authorized: false,
    })
}

/// Number of subscription runs recorded for a route on the given UTC date.
pub fn subscription_runs_on(ledger: &LiveSmokeLedger, route: &LiveRouteKey, date: &str) -> usize {
    ledger
        .routes
        .get(&route.ledger_key())
        .map(|state| {
            state
                .subscription_run_dates
                .iter()
                .filter(|recorded| recorded.as_str() == date)
                .count()
        })
        .unwrap_or(0)
}

/// Fixed daily subscription cap for this contract.
pub fn subscription_daily_cap() -> u32 {
    SUBSCRIPTION_MAX_RUNS_PER_DAY
}

#[cfg(test)]
mod tests {
    use super::*;
    use impkeeper_core::live::LiveRouteRule;

    fn temp_path(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("impkeeper-live-smoke-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir.join(name)
    }

    #[test]
    fn ledger_rejects_duplicate_keys_dates_versions_and_unknown_fields() {
        let base = temp_path("ledger-tests.json");
        let valid = LiveSmokeLedger::default();
        valid.save(&base).expect("save empty ledger");
        assert_eq!(LiveSmokeLedger::load(&base).expect("load"), valid);

        let cases = [
            r#"{"version":1,"routes":{},"records":[],"version":1}"#,
            r#"{"version":2,"routes":{},"records":[]}"#,
            r#"{"version":1,"routes":{},"records":[],"extra":true}"#,
            r#"{"version":1,"routes":{"badkey":{"currency":null,"total_spent":0.0,"cost_unknown":false,"over_limit":false,"subscription_run_dates":[]}},"records":[]}"#,
            r#"{"version":1,"routes":{"a/b":{"currency":"usd","total_spent":0.0,"cost_unknown":false,"over_limit":false,"subscription_run_dates":[]}},"records":[]}"#,
            r#"{"version":1,"routes":{"a/b":{"currency":null,"total_spent":-1.0,"cost_unknown":false,"over_limit":false,"subscription_run_dates":[]}},"records":[]}"#,
            r#"{"version":1,"routes":{"a/b":{"currency":null,"total_spent":0.0,"cost_unknown":false,"subscription_run_dates":["2026-01-02","2026-01-01"]}},"records":[]}"#,
            r#"{"version":1,"routes":{},"records":[{"provider":"a","account_id":"b","route_mode":"free","model_id":"m","run_date":"2026-01-01","outcome":"completed","input_tokens":null,"output_tokens":null,"total_tokens":null,"cost":null,"plan_quota_used":false,"aborted_at_threshold":false}]}"#,
        ];
        for case in cases {
            std::fs::write(&base, case).expect("write case");
            assert_eq!(
                LiveSmokeLedger::load(&base),
                Err(LiveSmokeError::LedgerInvalid),
                "case: {case}"
            );
        }
    }

    #[test]
    fn failure_kind_labels_are_validated_and_legacy_records_load() {
        let path = temp_path("failure-kind.json");
        // A legacy record without the failure_kind field still loads.
        let legacy = r#"{"version":1,"routes":{},"records":[{"provider":"a","account_id":"b","route_mode":"api_key","model_id":"m","run_date":"2026-01-01","outcome":"failed","input_tokens":null,"output_tokens":null,"total_tokens":null,"cost":null,"plan_quota_used":false,"aborted_at_threshold":false}]}"#;
        std::fs::write(&path, legacy).expect("write");
        let ledger = LiveSmokeLedger::load(&path).expect("legacy record loads");
        assert_eq!(ledger.records[0].failure_kind, None);

        // A failed record with a fixed label round-trips.
        let labelled = r#"{"version":1,"routes":{},"records":[{"provider":"a","account_id":"b","route_mode":"subscription","model_id":"m","run_date":"2026-01-01","outcome":"failed","failure_kind":"auth_revoked","input_tokens":null,"output_tokens":null,"total_tokens":null,"cost":null,"plan_quota_used":true,"aborted_at_threshold":false}]}"#;
        std::fs::write(&path, labelled).expect("write");
        let ledger = LiveSmokeLedger::load(&path).expect("labelled record loads");
        assert_eq!(
            ledger.records[0].failure_kind.as_deref(),
            Some("auth_revoked")
        );

        // Unknown labels and labels on completed runs are refused.
        let unknown = r#"{"version":1,"routes":{},"records":[{"provider":"a","account_id":"b","route_mode":"subscription","model_id":"m","run_date":"2026-01-01","outcome":"failed","failure_kind":"provider_said_no","input_tokens":null,"output_tokens":null,"total_tokens":null,"cost":null,"plan_quota_used":true,"aborted_at_threshold":false}]}"#;
        std::fs::write(&path, unknown).expect("write");
        assert_eq!(
            LiveSmokeLedger::load(&path),
            Err(LiveSmokeError::LedgerInvalid)
        );

        let completed = r#"{"version":1,"routes":{},"records":[{"provider":"a","account_id":"b","route_mode":"subscription","model_id":"m","run_date":"2026-01-01","outcome":"completed","failure_kind":"server_error","input_tokens":null,"output_tokens":null,"total_tokens":null,"cost":null,"plan_quota_used":true,"aborted_at_threshold":false}]}"#;
        std::fs::write(&path, completed).expect("write");
        assert_eq!(
            LiveSmokeLedger::load(&path),
            Err(LiveSmokeError::LedgerInvalid)
        );
    }

    #[test]
    fn only_error_only_event_lists_of_refusal_kinds_are_pre_billing_rejections() {
        use crate::contract::ErrorKind;
        let error = |kind| NormalizedEvent::error(kind, None, None);
        for kind in [
            ErrorKind::RateLimited,
            ErrorKind::QuotaExhausted,
            ErrorKind::AuthExpired,
            ErrorKind::AuthRevoked,
            ErrorKind::InvalidRequest,
        ] {
            assert!(is_pre_billing_rejection(&Ok(vec![error(kind)]), Some(429)));
        }
        let refusal = Ok(vec![error(ErrorKind::QuotaExhausted)]);
        for status in [None, Some(200), Some(500)] {
            assert!(!is_pre_billing_rejection(&refusal, status));
        }
        assert!(!is_pre_billing_rejection(&Ok(Vec::new()), Some(429)));
        assert!(!is_pre_billing_rejection(
            &Ok(vec![error(ErrorKind::ServerError)]),
            Some(429)
        ));
        assert!(!is_pre_billing_rejection(
            &Ok(vec![error(ErrorKind::Disconnected)]),
            Some(429)
        ));
        assert!(!is_pre_billing_rejection(
            &Ok(vec![
                NormalizedEvent::TextDelta { text: "x".into() },
                error(ErrorKind::QuotaExhausted),
            ]),
            Some(429)
        ));
        assert!(!is_pre_billing_rejection(
            &Ok(vec![
                error(ErrorKind::QuotaExhausted),
                error(ErrorKind::ServerError),
            ]),
            Some(429)
        ));
        assert!(!is_pre_billing_rejection(
            &Err(ProviderError::CredentialUnavailable),
            Some(429)
        ));
        for kind in PRE_BILLING_REJECTION_KINDS {
            assert!(FAILURE_KINDS.contains(&kind), "label: {kind}");
        }
    }

    #[test]
    fn provider_error_failure_kinds_are_fixed_labels() {
        for kind in FAILURE_KINDS {
            assert!(valid_failure_kind(kind), "label: {kind}");
        }
        assert!(!valid_failure_kind("raw provider body"));
        assert_eq!(
            provider_error_failure_kind(&ProviderError::CredentialUnavailable),
            "credential_unavailable"
        );
        assert_eq!(
            provider_error_failure_kind(&ProviderError::ExperimentalOptInRequired),
            "experimental_opt_in_required"
        );
    }

    #[test]
    fn ledger_round_trips_a_zero_cost_record() {
        let path = temp_path("zero-cost.json");
        let mut ledger = LiveSmokeLedger::default();
        ledger.routes.insert(
            "deepseek/deepseek-api".into(),
            LiveRouteSpend {
                currency: Some("USD".into()),
                total_spent: 0.0,
                cost_unknown: false,
                over_limit: false,
                subscription_run_dates: Vec::new(),
            },
        );
        ledger.records.push(LiveSmokeRecord {
            provider: "deepseek".into(),
            account_id: "deepseek-api".into(),
            route_mode: "api_key".into(),
            model_id: "deepseek-fixture".into(),
            run_date: "2026-01-01".into(),
            outcome: "completed".into(),
            input_tokens: Some(0),
            output_tokens: Some(0),
            total_tokens: Some(0),
            cost: Some(BillingAmount {
                currency: "USD".into(),
                amount: 0.0,
            }),
            plan_quota_used: false,
            aborted_at_threshold: false,
            failure_kind: None,
        });
        ledger.save(&path).expect("save zero-cost record");
        assert_eq!(LiveSmokeLedger::load(&path).expect("load"), ledger);
    }

    #[test]
    fn missing_ledger_is_an_empty_ledger() {
        let path = temp_path("does-not-exist.json");
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            LiveSmokeLedger::load(&path).expect("load"),
            LiveSmokeLedger::default()
        );
    }

    #[test]
    fn canonical_dates_and_mode_consistency_are_enforced() {
        let path = temp_path("canonical.json");
        for bad in ["20260101", "+002026-01-01", "2026-1-1"] {
            let json = format!(
                r#"{{"version":1,"routes":{{}},"records":[{{"provider":"a","account_id":"b","route_mode":"api_key","model_id":"m","run_date":"{bad}","outcome":"completed","input_tokens":null,"output_tokens":null,"total_tokens":null,"cost":null,"plan_quota_used":false,"aborted_at_threshold":false}}]}}"#
            );
            std::fs::write(&path, json).expect("write");
            assert_eq!(
                LiveSmokeLedger::load(&path),
                Err(LiveSmokeError::LedgerInvalid),
                "date: {bad}"
            );
        }
        // subscription record with monetary cost is refused
        let bad_record = r#"{"version":1,"routes":{},"records":[{"provider":"a","account_id":"b","route_mode":"subscription","model_id":"m","run_date":"2026-01-01","outcome":"completed","input_tokens":null,"output_tokens":null,"total_tokens":null,"cost":{"currency":"USD","amount":1.0},"plan_quota_used":true,"aborted_at_threshold":false}]}"#;
        std::fs::write(&path, bad_record).expect("write");
        assert_eq!(
            LiveSmokeLedger::load(&path),
            Err(LiveSmokeError::LedgerInvalid)
        );
        // api_key record claiming plan quota use is refused
        let bad_mode = r#"{"version":1,"routes":{},"records":[{"provider":"a","account_id":"b","route_mode":"api_key","model_id":"m","run_date":"2026-01-01","outcome":"completed","input_tokens":null,"output_tokens":null,"total_tokens":null,"cost":null,"plan_quota_used":true,"aborted_at_threshold":false}]}"#;
        std::fs::write(&path, bad_mode).expect("write");
        assert_eq!(
            LiveSmokeLedger::load(&path),
            Err(LiveSmokeError::LedgerInvalid)
        );
        // corrupted in-memory ledger is rejected by the preflight before any check
        let policy = LiveCallPolicy::from_values(true, Vec::new());
        let mut ledger = LiveSmokeLedger {
            version: 2,
            ..LiveSmokeLedger::default()
        };
        let clock = impkeeper_core::clock::FixedClock::new(1_767_225_600);
        assert_eq!(
            plan_live_smoke_run(&policy, &ledger, &LiveRouteKey::new("a", "b"), "m", &clock),
            Err(LiveSmokeError::LedgerInvalid)
        );
        ledger.version = 1;
        ledger.routes.insert(
            "a/b".into(),
            LiveRouteSpend {
                currency: None,
                total_spent: f64::NAN,
                cost_unknown: false,
                over_limit: false,
                subscription_run_dates: Vec::new(),
            },
        );
        assert_eq!(
            plan_live_smoke_run(&policy, &ledger, &LiveRouteKey::new("a", "b"), "m", &clock),
            Err(LiveSmokeError::LedgerInvalid)
        );
    }

    #[test]
    fn over_limit_state_and_subscription_date_bound_deny_preflight() {
        let clock = impkeeper_core::clock::FixedClock::new(1_767_225_600);
        let policy = LiveCallPolicy::from_values(
            true,
            vec![LiveRouteRule {
                key: LiveRouteKey::new("deepseek", "api"),
                mode: RouteBillingMode::ApiKey {
                    total: BillingAmount {
                        currency: "USD".into(),
                        amount: 10.0,
                    },
                    per_run: BillingAmount {
                        currency: "USD".into(),
                        amount: 2.0,
                    },
                },
            }],
        );
        let mut ledger = LiveSmokeLedger::default();
        ledger.routes.insert(
            "deepseek/api".into(),
            LiveRouteSpend {
                currency: Some("USD".into()),
                total_spent: 0.0,
                cost_unknown: false,
                over_limit: true,
                subscription_run_dates: Vec::new(),
            },
        );
        assert_eq!(
            plan_live_smoke_run(
                &policy,
                &ledger,
                &LiveRouteKey::new("deepseek", "api"),
                "deepseek-fixture",
                &clock
            ),
            Err(LiveSmokeError::Denied(LiveCallDenied::CeilingReached))
        );
        // Headroom check: spent 7.0 (below the 80 % abort threshold of 8.0 is
        // false here, so use total 10, per_run 2, spent 8.1 is abort; test
        // headroom with spent 6.5 + 2 > 8? that is allowed since 8.5 <= 10).
        // Use per_run 4.5 with total 5: spent 1.0 + 4.5 = 5.5 > 5 -> denied.
        let headroom_policy = LiveCallPolicy::from_values(
            true,
            vec![LiveRouteRule {
                key: LiveRouteKey::new("deepseek", "api"),
                mode: RouteBillingMode::ApiKey {
                    total: BillingAmount {
                        currency: "USD".into(),
                        amount: 10.0,
                    },
                    per_run: BillingAmount {
                        currency: "USD".into(),
                        amount: 9.0,
                    },
                },
            }],
        );
        let mut headroom = LiveSmokeLedger::default();
        headroom.routes.insert(
            "deepseek/api".into(),
            LiveRouteSpend {
                currency: Some("USD".into()),
                total_spent: 1.5,
                cost_unknown: false,
                over_limit: false,
                subscription_run_dates: Vec::new(),
            },
        );
        assert_eq!(
            plan_live_smoke_run(
                &headroom_policy,
                &headroom,
                &LiveRouteKey::new("deepseek", "api"),
                "deepseek-fixture",
                &clock
            ),
            Err(LiveSmokeError::Denied(LiveCallDenied::CeilingReached))
        );
        // Subscription: a full date list fails closed before any call.
        let sub_policy = LiveCallPolicy::from_values(
            true,
            vec![LiveRouteRule {
                key: LiveRouteKey::new("openai", "sub"),
                mode: RouteBillingMode::Subscription,
            }],
        );
        let mut sub_ledger = LiveSmokeLedger::default();
        let mut dates = Vec::new();
        let mut day: jiff::civil::Date = "2026-01-01".parse().expect("date");
        for _ in 0..64 {
            for _ in 0..SUBSCRIPTION_MAX_RUNS_PER_DAY {
                dates.push(day.to_string());
            }
            day = day.tomorrow().expect("next day");
        }
        assert_eq!(dates.len(), MAX_SUBSCRIPTION_DATES);
        sub_ledger.routes.insert(
            "openai/sub".into(),
            LiveRouteSpend {
                currency: None,
                total_spent: 0.0,
                cost_unknown: false,
                over_limit: false,
                subscription_run_dates: dates,
            },
        );
        assert_eq!(
            plan_live_smoke_run(
                &sub_policy,
                &sub_ledger,
                &LiveRouteKey::new("openai", "sub"),
                "claude-fixture",
                &clock
            ),
            Err(LiveSmokeError::LedgerInvalid)
        );
    }

    #[test]
    fn subscription_daily_cap_allows_ten_runs_per_utc_day() {
        use impkeeper_core::clock::Clock;
        use impkeeper_core::live::{LiveCallPolicy, LiveRouteRule};

        struct Fixed(i64);
        impl Clock for Fixed {
            fn now_unix_seconds(&self) -> i64 {
                self.0
            }
        }

        let policy = LiveCallPolicy::from_values(
            true,
            vec![LiveRouteRule {
                key: LiveRouteKey::new("openai", "sub"),
                mode: RouteBillingMode::Subscription,
            }],
        );
        let route = LiveRouteKey::new("openai", "sub");
        let key = route.ledger_key();
        let today: jiff::civil::Date = "2026-01-01".parse().expect("date");
        let clock = Fixed(1_767_225_600);

        // Nine recorded runs on the same UTC date still authorize one more.
        let mut ledger = LiveSmokeLedger::default();
        ledger.routes.insert(
            key.clone(),
            LiveRouteSpend {
                currency: None,
                total_spent: 0.0,
                cost_unknown: false,
                over_limit: false,
                subscription_run_dates: vec![today.to_string(); 9],
            },
        );
        let plan = plan_live_smoke_run(&policy, &ledger, &route, "m", &clock)
            .expect("below the daily cap");
        assert_eq!(plan.run_date, today.to_string());

        // The tenth entry reaches the cap and denies the next run.
        ledger
            .routes
            .get_mut(&key)
            .expect("state")
            .subscription_run_dates
            .push(today.to_string());
        assert_eq!(
            plan_live_smoke_run(&policy, &ledger, &route, "m", &clock),
            Err(LiveSmokeError::Denied(
                LiveCallDenied::SubscriptionDailyCapReached
            ))
        );

        // The next UTC day is authorized again.
        let next_day = Fixed(1_767_225_600 + 24 * 3600);
        let plan =
            plan_live_smoke_run(&policy, &ledger, &route, "m", &next_day).expect("next UTC day");
        assert_eq!(plan.run_date, "2026-01-02");

        // Ledger validation: ten entries on one date are valid, eleven fail,
        // and unsorted dates still fail.
        let valid = LiveSmokeLedger {
            version: LIVE_SMOKE_LEDGER_VERSION,
            routes: ledger.routes,
            records: Vec::new(),
        };
        valid.validate().expect("ten runs per day are valid");

        let mut too_many = valid.clone();
        let state = too_many.routes.get_mut(&key).expect("state");
        state.subscription_run_dates.insert(0, today.to_string());
        assert_eq!(too_many.validate(), Err(LiveSmokeError::LedgerInvalid));

        let mut unsorted = valid.clone();
        let state = unsorted.routes.get_mut(&key).expect("state");
        state.subscription_run_dates = vec!["2026-01-02".to_string(), "2026-01-01".to_string()];
        assert_eq!(unsorted.validate(), Err(LiveSmokeError::LedgerInvalid));
    }
}
