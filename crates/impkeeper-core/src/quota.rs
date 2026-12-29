//! Shared vocabulary of the WP06 quota, budget and controlled-failover
//! contract. The deterministic evaluator lives in `impkeeper-providers`;
//! durable records live in `impkeeper-storage`. These value types carry no
//! behaviour, no network access and no authority.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Thresholds from Round 3 Q30: evaluate alternatives at 65 %, prepare a
/// checkpoint at 80 %, consider moving new work at 90 % and switch or wait at
/// exhaustion (100 %). A threshold never interrupts healthy work.
pub const QUOTA_THRESHOLD_ALTERNATIVES_PERCENT: u8 = 65;
pub const QUOTA_THRESHOLD_CHECKPOINT_PERCENT: u8 = 80;
pub const QUOTA_THRESHOLD_MOVE_NEW_WORK_PERCENT: u8 = 90;
pub const QUOTA_THRESHOLD_EXHAUSTED_PERCENT: u8 = 100;

/// Bounded wait limit for unknown quota resets (24 hours).
pub const MAX_QUOTA_WAIT_SECONDS: i64 = 86_400;
/// Upper bound for reservation lines reserved atomically as one bundle.
pub const MAX_QUOTA_RESERVATION_LINES: usize = 8;
/// Upper bound for an exclusion entry list in a failover explanation.
pub const MAX_FAILOVER_EXCLUSIONS: usize = 16;
/// Maximum characters of a bounded quota/failover token.
pub const MAX_QUOTA_TOKEN_CHARS: usize = 128;
/// Maximum characters of a decision note.
pub const MAX_QUOTA_NOTE_CHARS: usize = 256;
/// Maximum characters of a provider-declared plan quota window label (for
/// example `5h` or `Weekly`, Round 29 Q335).
pub const MAX_QUOTA_WINDOW_LABEL_CHARS: usize = 16;
/// Canonical hundredths-of-percent scale of a recorded `reported` plan quota
/// snapshot: limit 10_000 represents 100.00 % utilization (Round 29 Q333/Q336).
pub const PLAN_QUOTA_PERCENT_LIMIT: u64 = 10_000;

/// True when `label` is a bounded provider-declared plan quota window label:
/// 1..=`MAX_QUOTA_WINDOW_LABEL_CHARS` ASCII letters, digits, `_` or `-`.
pub fn valid_quota_window_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= MAX_QUOTA_WINDOW_LABEL_CHARS
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Bounded active health-check configuration limits (Q37).
pub const MAX_HEALTH_INTERVAL_SECONDS: i64 = 86_400;
pub const MIN_HEALTH_WINDOW_SECONDS: i64 = 60;
pub const MAX_HEALTH_WINDOW_SECONDS: i64 = 86_400;
pub const MAX_HEALTH_PROBES_PER_WINDOW: u32 = 32;
/// Maximum length of a persistent-fault corrective-action note.
pub const MAX_HEALTH_NOTE_CHARS: usize = 256;

#[derive(Debug, Error, PartialEq, Eq)]
#[error("unknown quota value: {0}")]
pub struct UnknownQuotaValue(pub String);

macro_rules! quota_enum {
    ($name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $name {
            type Err = UnknownQuotaValue;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                match value {
                    $($text => Ok(Self::$variant)),+,
                    other => Err(UnknownQuotaValue(other.to_string())),
                }
            }
        }
    };
}

quota_enum!(QuotaLabel {
    Reported => "reported",
    Calculated => "calculated",
    Estimated => "estimated",
    Unknown => "unknown",
});

quota_enum!(LimitScope {
    Global => "global",
    Provider => "provider",
    Account => "account",
    Project => "project",
    Task => "task",
    Subagent => "subagent",
    Optimization => "optimization",
    Daily => "daily",
    Monthly => "monthly",
});

quota_enum!(QuotaWindow {
    Request => "request",
    Token => "token",
    Concurrency => "concurrency",
    Model => "model",
    Account => "account",
    Daily => "daily",
    Session => "session",
    Weekly => "weekly",
    Subscription => "subscription",
});

quota_enum!(FailureClass {
    Auth => "auth",
    Permission => "permission",
    InvalidInput => "invalid_input",
    Throttling => "throttling",
    Quota => "quota",
    Network => "network",
    Outage => "outage",
    UnavailableModel => "unavailable_model",
    MalformedResponse => "malformed_response",
    ContextOrTool => "context_or_tool",
});

impl FailureClass {
    /// Transient classes count toward temporary circuit breakers (Q37).
    pub fn is_transient(self) -> bool {
        matches!(self, Self::Throttling | Self::Network | Self::Outage)
    }

    /// Persistent faults require explicit corrective action and never count
    /// toward temporary circuit breakers.
    pub fn is_persistent(self) -> bool {
        !self.is_transient()
    }
}

quota_enum!(RouteMode {
    Automatic => "automatic",
    Quality => "quality",
    Balanced => "balanced",
    Economy => "economy",
    SubscriptionFirst => "subscription_first",
    LocalFirst => "local_first",
    Manual => "manual",
    Pinned => "pinned",
});

quota_enum!(ProjectPolicy {
    LocalOnly => "local_only",
    ApprovedProviders => "approved_providers",
    Standard => "standard",
    Restricted => "restricted",
    Custom => "custom",
});

quota_enum!(RouteScopeKind {
    Global => "global",
    Project => "project",
    Agent => "agent",
    Task => "task",
    Request => "request",
});

quota_enum!(ResetWindow {
    Daily => "daily",
    Weekly => "weekly",
    Monthly => "monthly",
});

/// Fixed order in which route evaluation reports exclusion reasons.
pub const FIXED_EXCLUSION_REASONS: [&str; 17] = [
    "policy_local_only",
    "provider_not_allowed",
    "pin_required",
    "pinned_mismatch",
    "consent_required",
    "experimental_not_opted_in",
    "manual_selection_required",
    "capability_tools",
    "capability_structured",
    "context_too_small",
    "unavailable",
    "breaker_open",
    "persistent_fault",
    "paid_fallback_not_authorized",
    "budget_insufficient",
    "disclosure_not_allowed",
    "quota_exhausted",
];

/// Maximum candidate evaluation rows kept in one route explanation.
pub const MAX_ROUTE_EXPLANATION_EVALUATIONS: usize = 64;
/// Maximum scope entries in a resolved broad-to-narrow stack.
pub const MAX_ROUTE_SCOPE_STACK: usize = 5;

quota_enum!(ReservationState {
    Reserved => "reserved",
    Settled => "settled",
    Released => "released",
});

quota_enum!(ThresholdStage {
    Normal => "normal",
    PrepareAlternatives => "prepare_alternatives",
    PrepareCheckpoint => "prepare_checkpoint",
    MoveNewWork => "move_new_work",
    Exhausted => "exhausted",
});

/// WP06 slice 5: bounded quota and cost telemetry evidence (Round 10 Q190).
pub const MAX_TELEMETRY_TOKEN_COUNT: u64 = 1_000_000_000_000;
/// Upper bound for a per-million-token rate in micros.
pub const MAX_TELEMETRY_RATE_MICROS: u64 = 1_000_000_000_000;
/// Upper bound for a recorded cost in micros.
pub const MAX_TELEMETRY_COST_MICROS: u64 = 1_000_000_000_000_000;
/// Maximum characters of a bounded telemetry note.
pub const MAX_TELEMETRY_NOTE_CHARS: usize = 256;
/// Maximum characters of a pricing snapshot version token.
pub const MAX_TELEMETRY_PRICING_VERSION_CHARS: usize = 64;
/// Maximum rows returned by one bounded cost-evidence listing page.
pub const MAX_TELEMETRY_PAGE: u32 = 256;

quota_enum!(TelemetryLabel {
    Measured => "measured",
    ProviderReported => "provider_reported",
    Calculated => "calculated",
    Estimated => "estimated",
    Unknown => "unknown",
});

/// Token counts recorded as quota/cost evidence. Absent values stay absent and
/// are never rendered as zero; `unknown` evidence carries no count at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TelemetryTokens {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub uncached_tokens: Option<u64>,
}

impl TelemetryTokens {
    pub fn is_empty(&self) -> bool {
        self.input_tokens.is_none()
            && self.output_tokens.is_none()
            && self.reasoning_tokens.is_none()
            && self.cache_read_tokens.is_none()
            && self.cache_write_tokens.is_none()
            && self.uncached_tokens.is_none()
    }
}

/// Embedded pricing snapshot rates in micros per one million tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryPricingRates {
    pub input_micros_per_million: u64,
    pub output_micros_per_million: u64,
    pub cache_read_micros_per_million: u64,
    pub cache_write_micros_per_million: u64,
}

/// Validates token-count bounds and consistency and returns the derived or
/// supplied uncached-input count. Returns a fixed `telemetry_tokens` label.
pub fn validate_telemetry_tokens(counts: &TelemetryTokens) -> Result<Option<u64>, &'static str> {
    for value in [
        counts.input_tokens,
        counts.output_tokens,
        counts.reasoning_tokens,
        counts.cache_read_tokens,
        counts.cache_write_tokens,
        counts.uncached_tokens,
    ]
    .into_iter()
    .flatten()
    {
        if value > MAX_TELEMETRY_TOKEN_COUNT {
            return Err("telemetry_tokens");
        }
    }
    if let (Some(input), Some(cache_read)) = (counts.input_tokens, counts.cache_read_tokens)
        && cache_read > input
    {
        return Err("telemetry_tokens");
    }
    if let (Some(reasoning), Some(output)) = (counts.reasoning_tokens, counts.output_tokens)
        && reasoning > output
    {
        return Err("telemetry_tokens");
    }
    let derived = match (counts.input_tokens, counts.cache_read_tokens) {
        (Some(input), Some(cache_read)) => {
            let uncached = input - cache_read;
            if let Some(supplied) = counts.uncached_tokens
                && supplied != uncached
            {
                return Err("telemetry_tokens");
            }
            Some(uncached)
        }
        _ => counts.uncached_tokens,
    };
    if let Some(uncached) = derived
        && let Some(input) = counts.input_tokens
        && uncached > input
    {
        return Err("telemetry_tokens");
    }
    Ok(derived)
}

/// Derives cost in micros with integer ceiling arithmetic from the pricing
/// snapshot and the token categories. Reasoning tokens are a subset of output
/// tokens and are never charged a second time; every billing category must be
/// present (zero is allowed) and unknown is never treated as zero.
pub fn calculate_telemetry_cost_micros(
    counts: &TelemetryTokens,
    derived_uncached: Option<u64>,
    rates: &TelemetryPricingRates,
) -> Result<u64, &'static str> {
    for rate in [
        rates.input_micros_per_million,
        rates.output_micros_per_million,
        rates.cache_read_micros_per_million,
        rates.cache_write_micros_per_million,
    ] {
        if rate > MAX_TELEMETRY_RATE_MICROS {
            return Err("telemetry_pricing");
        }
    }
    let Some(uncached) = derived_uncached else {
        return Err("telemetry_tokens");
    };
    let Some(output) = counts.output_tokens else {
        return Err("telemetry_tokens");
    };
    let Some(cache_read) = counts.cache_read_tokens else {
        return Err("telemetry_tokens");
    };
    let Some(cache_write) = counts.cache_write_tokens else {
        return Err("telemetry_tokens");
    };
    let sum = (uncached as u128) * (rates.input_micros_per_million as u128)
        + (output as u128) * (rates.output_micros_per_million as u128)
        + (cache_read as u128) * (rates.cache_read_micros_per_million as u128)
        + (cache_write as u128) * (rates.cache_write_micros_per_million as u128);
    let cost = sum.div_ceil(1_000_000);
    if cost > u128::from(MAX_TELEMETRY_COST_MICROS) {
        return Err("telemetry_cost");
    }
    Ok(cost as u64)
}

#[cfg(test)]
mod telemetry_tests {
    use super::*;

    #[test]
    fn telemetry_labels_round_trip() {
        for label in [
            TelemetryLabel::Measured,
            TelemetryLabel::ProviderReported,
            TelemetryLabel::Calculated,
            TelemetryLabel::Estimated,
            TelemetryLabel::Unknown,
        ] {
            assert_eq!(label.as_str().parse::<TelemetryLabel>().ok(), Some(label));
        }
    }

    #[test]
    fn token_validation_derives_uncached_and_rejects_inconsistency() {
        let mut counts = TelemetryTokens {
            input_tokens: Some(1000),
            cache_read_tokens: Some(200),
            ..Default::default()
        };
        assert_eq!(validate_telemetry_tokens(&counts), Ok(Some(800)));
        counts.uncached_tokens = Some(800);
        assert_eq!(validate_telemetry_tokens(&counts), Ok(Some(800)));
        counts.uncached_tokens = Some(801);
        assert_eq!(validate_telemetry_tokens(&counts), Err("telemetry_tokens"));
        counts.uncached_tokens = None;
        counts.cache_read_tokens = Some(1001);
        assert_eq!(validate_telemetry_tokens(&counts), Err("telemetry_tokens"));
        let counts = TelemetryTokens {
            output_tokens: Some(10),
            reasoning_tokens: Some(11),
            ..Default::default()
        };
        assert_eq!(validate_telemetry_tokens(&counts), Err("telemetry_tokens"));
        let counts = TelemetryTokens {
            input_tokens: Some(MAX_TELEMETRY_TOKEN_COUNT + 1),
            ..Default::default()
        };
        assert_eq!(validate_telemetry_tokens(&counts), Err("telemetry_tokens"));
    }

    #[test]
    fn calculated_cost_ceils_and_never_charges_reasoning_twice() {
        let rates = TelemetryPricingRates {
            input_micros_per_million: 1_000_000,
            output_micros_per_million: 3_000_000,
            cache_read_micros_per_million: 500_000,
            cache_write_micros_per_million: 2_000_000,
        };
        let counts = TelemetryTokens {
            input_tokens: Some(1_000_000),
            cache_read_tokens: Some(400_000),
            cache_write_tokens: Some(100_000),
            output_tokens: Some(10),
            reasoning_tokens: Some(4),
            ..Default::default()
        };
        let uncached = validate_telemetry_tokens(&counts).expect("valid");
        // 600_000 * 1 + 10 * 3 + 400_000 * 0.5 + 100_000 * 2 = 1_000_030 micros
        let cost = calculate_telemetry_cost_micros(&counts, uncached, &rates).expect("cost");
        assert_eq!(cost, 1_000_030);
        let mut more_reasoning = counts;
        more_reasoning.reasoning_tokens = Some(9);
        let uncached = validate_telemetry_tokens(&more_reasoning).expect("valid");
        assert_eq!(
            calculate_telemetry_cost_micros(&more_reasoning, uncached, &rates),
            Ok(cost)
        );
        // Ceiling: one token at one micro per million rounds up to one micro.
        let tiny_rates = TelemetryPricingRates {
            input_micros_per_million: 1,
            output_micros_per_million: 0,
            cache_read_micros_per_million: 0,
            cache_write_micros_per_million: 0,
        };
        let tiny = TelemetryTokens {
            input_tokens: Some(1),
            cache_read_tokens: Some(0),
            cache_write_tokens: Some(0),
            output_tokens: Some(0),
            ..Default::default()
        };
        let uncached = validate_telemetry_tokens(&tiny).expect("valid");
        assert_eq!(
            calculate_telemetry_cost_micros(&tiny, uncached, &tiny_rates),
            Ok(1)
        );
    }

    #[test]
    fn calculated_cost_requires_present_categories_and_rejects_overflow() {
        let rates = TelemetryPricingRates {
            input_micros_per_million: 1_000,
            output_micros_per_million: 1_000,
            cache_read_micros_per_million: 1_000,
            cache_write_micros_per_million: 1_000,
        };
        let missing = TelemetryTokens {
            input_tokens: Some(10),
            output_tokens: Some(10),
            cache_read_tokens: Some(0),
            ..Default::default()
        };
        let uncached = validate_telemetry_tokens(&missing).expect("valid");
        assert_eq!(
            calculate_telemetry_cost_micros(&missing, uncached, &rates),
            Err("telemetry_tokens")
        );
        let huge = TelemetryTokens {
            input_tokens: Some(MAX_TELEMETRY_TOKEN_COUNT),
            cache_read_tokens: Some(0),
            cache_write_tokens: Some(0),
            output_tokens: Some(MAX_TELEMETRY_TOKEN_COUNT),
            ..Default::default()
        };
        let huge_rates = TelemetryPricingRates {
            input_micros_per_million: MAX_TELEMETRY_RATE_MICROS,
            output_micros_per_million: MAX_TELEMETRY_RATE_MICROS,
            cache_read_micros_per_million: MAX_TELEMETRY_RATE_MICROS,
            cache_write_micros_per_million: MAX_TELEMETRY_RATE_MICROS,
        };
        let uncached = validate_telemetry_tokens(&huge).expect("valid");
        assert_eq!(
            calculate_telemetry_cost_micros(&huge, uncached, &huge_rates),
            Err("telemetry_cost")
        );
        let over_rate = TelemetryPricingRates {
            input_micros_per_million: MAX_TELEMETRY_RATE_MICROS + 1,
            output_micros_per_million: 0,
            cache_read_micros_per_million: 0,
            cache_write_micros_per_million: 0,
        };
        assert_eq!(
            calculate_telemetry_cost_micros(&missing, uncached, &over_rate),
            Err("telemetry_pricing")
        );
    }
}
