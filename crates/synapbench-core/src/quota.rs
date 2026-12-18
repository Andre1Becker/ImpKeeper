//! Shared vocabulary of the WP06 quota, budget and controlled-failover
//! contract. The deterministic evaluator lives in `synapbench-providers`;
//! durable records live in `synapbench-storage`. These value types carry no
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
pub const FIXED_EXCLUSION_REASONS: [&str; 16] = [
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
