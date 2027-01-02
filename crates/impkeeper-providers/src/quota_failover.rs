//! Deterministic WP06 quota, failure, wait and routing-policy evaluator over
//! the existing normalized provider contracts. No provider call, network
//! access, wall-clock sleep or hidden state: every input is supplied by the
//! caller with an injected clock or randomness source.

use impkeeper_core::ids::RandomSource;
use impkeeper_core::quota::{
    FailureClass, MAX_QUOTA_WAIT_SECONDS, ProjectPolicy, QUOTA_THRESHOLD_ALTERNATIVES_PERCENT,
    QUOTA_THRESHOLD_CHECKPOINT_PERCENT, QUOTA_THRESHOLD_EXHAUSTED_PERCENT,
    QUOTA_THRESHOLD_MOVE_NEW_WORK_PERCENT, QuotaLabel, ResetWindow, RouteMode, RouteScopeKind,
    ThresholdStage,
};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::{AmbiguousOffset, TimeZone};
use serde::{Deserialize, Serialize};

use crate::capability::{CapabilityRegistry, ConsentDecision};

use crate::backoff::BackoffPolicy;
use crate::contract::{Effort, ErrorKind, ProviderKind, RouteClass};

/// Labelled quota observation (Q29). `Unknown` never carries an invented limit,
/// usage or reset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuotaState {
    pub label: QuotaLabel,
    pub limit: Option<u64>,
    pub used: Option<u64>,
    pub reset_at: Option<i64>,
}

impl QuotaState {
    pub fn unknown() -> Self {
        Self {
            label: QuotaLabel::Unknown,
            limit: None,
            used: None,
            reset_at: None,
        }
    }

    pub fn reported(limit: u64, used: u64, reset_at: Option<i64>) -> Self {
        Self {
            label: QuotaLabel::Reported,
            limit: Some(limit),
            used: Some(used),
            reset_at,
        }
    }
}

/// Deterministic threshold evaluation (Q30). Thresholds prepare work but never
/// interrupt healthy work; `interrupt` is always false.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuotaEvaluation {
    pub label: QuotaLabel,
    pub percent_used: Option<u32>,
    pub stage: ThresholdStage,
    pub prepare_alternatives: bool,
    pub prepare_checkpoint: bool,
    pub move_new_work: bool,
    pub exhausted: bool,
    pub interrupt: bool,
    pub reset_at: Option<i64>,
}

pub fn evaluate_quota(state: &QuotaState) -> QuotaEvaluation {
    let unknown = QuotaEvaluation {
        label: QuotaLabel::Unknown,
        percent_used: None,
        stage: ThresholdStage::Normal,
        prepare_alternatives: false,
        prepare_checkpoint: false,
        move_new_work: false,
        exhausted: false,
        interrupt: false,
        reset_at: None,
    };
    if state.label == QuotaLabel::Unknown {
        return unknown;
    }
    let (Some(limit), Some(used)) = (state.limit, state.used) else {
        return unknown;
    };
    if limit == 0 {
        return unknown;
    }
    let percent = ((u128::from(used) * 100) / u128::from(limit)).min(100) as u32;
    let stage = if percent >= u32::from(QUOTA_THRESHOLD_EXHAUSTED_PERCENT) {
        ThresholdStage::Exhausted
    } else if percent >= u32::from(QUOTA_THRESHOLD_MOVE_NEW_WORK_PERCENT) {
        ThresholdStage::MoveNewWork
    } else if percent >= u32::from(QUOTA_THRESHOLD_CHECKPOINT_PERCENT) {
        ThresholdStage::PrepareCheckpoint
    } else if percent >= u32::from(QUOTA_THRESHOLD_ALTERNATIVES_PERCENT) {
        ThresholdStage::PrepareAlternatives
    } else {
        ThresholdStage::Normal
    };
    QuotaEvaluation {
        label: state.label,
        percent_used: Some(percent),
        stage,
        prepare_alternatives: percent >= u32::from(QUOTA_THRESHOLD_ALTERNATIVES_PERCENT),
        prepare_checkpoint: percent >= u32::from(QUOTA_THRESHOLD_CHECKPOINT_PERCENT),
        move_new_work: percent >= u32::from(QUOTA_THRESHOLD_MOVE_NEW_WORK_PERCENT),
        exhausted: percent >= u32::from(QUOTA_THRESHOLD_EXHAUSTED_PERCENT),
        interrupt: false,
        reset_at: state.reset_at,
    }
}

/// Deterministic wait plan for a known or unknown reset (Q32). A known reset
/// is used as reported without jitter; an unknown reset uses the bounded
/// exponential backoff with deterministic jitter and a bounded wait limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WaitPlan {
    pub next_eligible_at: Option<i64>,
    pub delay_seconds: i64,
    pub attempts_exhausted: bool,
    pub source: &'static str,
}

pub fn plan_quota_wait(
    reset_at: Option<i64>,
    attempt: u32,
    policy: &BackoffPolicy,
    now: i64,
    random: &mut dyn RandomSource,
    wait_limit_seconds: i64,
) -> Result<WaitPlan, &'static str> {
    if wait_limit_seconds <= 0 || wait_limit_seconds > MAX_QUOTA_WAIT_SECONDS {
        return Err("quota_wait_limit");
    }
    if let Some(reset) = reset_at {
        let delay = reset.saturating_sub(now).clamp(0, wait_limit_seconds);
        return Ok(WaitPlan {
            next_eligible_at: Some(now.saturating_add(delay)),
            delay_seconds: delay,
            attempts_exhausted: false,
            source: "reported_reset",
        });
    }
    match policy.delay_ms(attempt, random) {
        None => Ok(WaitPlan {
            next_eligible_at: None,
            delay_seconds: 0,
            attempts_exhausted: true,
            source: "backoff_limit",
        }),
        Some(ms) => {
            let seconds = u128::from(ms).div_ceil(1000) as i64;
            if seconds > wait_limit_seconds {
                Ok(WaitPlan {
                    next_eligible_at: Some(now.saturating_add(wait_limit_seconds)),
                    delay_seconds: wait_limit_seconds,
                    attempts_exhausted: false,
                    source: "backoff_wait_limit",
                })
            } else {
                Ok(WaitPlan {
                    next_eligible_at: Some(now.saturating_add(seconds)),
                    delay_seconds: seconds,
                    attempts_exhausted: false,
                    source: "backoff_jitter",
                })
            }
        }
    }
}

/// Maps a normalized provider error kind to the fixed failure classes of
/// Q31. Cancellation is not a failure and yields `None`.
pub fn classify_error(kind: ErrorKind) -> Option<FailureClass> {
    match kind {
        ErrorKind::AuthExpired | ErrorKind::AuthRevoked => Some(FailureClass::Auth),
        ErrorKind::InvalidRequest => Some(FailureClass::InvalidInput),
        ErrorKind::RateLimited => Some(FailureClass::Throttling),
        ErrorKind::QuotaExhausted => Some(FailureClass::Quota),
        ErrorKind::ContextOverflow => Some(FailureClass::InvalidInput),
        ErrorKind::Disconnected | ErrorKind::Timeout => Some(FailureClass::Network),
        ErrorKind::ServerError => Some(FailureClass::Outage),
        ErrorKind::Malformed => Some(FailureClass::MalformedResponse),
        ErrorKind::Cancelled => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExclusionReason {
    ConsentRequired,
    PolicyLocalOnly,
    ProviderNotAllowed,
    PinnedMismatch,
    PinRequired,
    ExperimentalNotOptedIn,
    ManualSelectionRequired,
    CapabilityTools,
    CapabilityStructured,
    ContextTooSmall,
    Unavailable,
    BreakerOpen,
    PersistentFault,
    PaidFallbackNotAuthorized,
    BudgetInsufficient,
    QuotaExhausted,
    DisclosureNotAllowed,
}

impl ExclusionReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConsentRequired => "consent_required",
            Self::PolicyLocalOnly => "policy_local_only",
            Self::ProviderNotAllowed => "provider_not_allowed",
            Self::PinnedMismatch => "pinned_mismatch",
            Self::PinRequired => "pin_required",
            Self::ExperimentalNotOptedIn => "experimental_not_opted_in",
            Self::ManualSelectionRequired => "manual_selection_required",
            Self::CapabilityTools => "capability_tools",
            Self::CapabilityStructured => "capability_structured",
            Self::ContextTooSmall => "context_too_small",
            Self::Unavailable => "unavailable",
            Self::BreakerOpen => "breaker_open",
            Self::PersistentFault => "persistent_fault",
            Self::PaidFallbackNotAuthorized => "paid_fallback_not_authorized",
            Self::BudgetInsufficient => "budget_insufficient",
            Self::QuotaExhausted => "quota_exhausted",
            Self::DisclosureNotAllowed => "disclosure_not_allowed",
        }
    }
}

impl std::fmt::Display for ExclusionReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Fixture-only candidate description used by the deterministic route
/// evaluator. Values are supplied by the trusted host/catalog fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteCandidate {
    pub provider: ProviderKind,
    pub account_id: String,
    pub model: String,
    pub model_version: String,
    pub effort: Option<Effort>,
    pub route_class: RouteClass,
    pub experimental_opted_in: bool,
    pub external: bool,
    pub consented: bool,
    pub manual_selected: bool,
    pub supports_tools: bool,
    pub supports_structured: bool,
    pub context_tokens: u64,
    pub quality_tier: u8,
    pub subscription: bool,
    pub available: bool,
    pub breaker_open: bool,
    pub persistent_fault: bool,
    pub quota: QuotaState,
    pub cost_micros: u64,
    pub fallback_billed: bool,
    /// The route's disclosure profile does not carry the data to be sent.
    pub disclosure_refused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteRequirements {
    pub route_mode: RouteMode,
    pub policy: ProjectPolicy,
    pub local_only: bool,
    pub allowed_providers: Vec<ProviderKind>,
    pub pinned_provider: Option<ProviderKind>,
    pub pinned_model: Option<String>,
    pub requires_tools: bool,
    pub requires_structured: bool,
    pub min_context_tokens: u64,
    pub budget_remaining_micros: u64,
    pub paid_fallback_authorized: bool,
}

impl Default for RouteRequirements {
    fn default() -> Self {
        Self {
            route_mode: RouteMode::Automatic,
            policy: ProjectPolicy::Standard,
            local_only: false,
            allowed_providers: Vec::new(),
            pinned_provider: None,
            pinned_model: None,
            requires_tools: false,
            requires_structured: false,
            min_context_tokens: 0,
            budget_remaining_micros: u64::MAX,
            paid_fallback_authorized: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RouteSelection {
    pub provider: ProviderKind,
    pub account_id: String,
    pub model: String,
    pub effort: Option<Effort>,
    pub quality_tier: u8,
    pub cost_micros: u64,
    pub subscription: bool,
    pub fallback_billed: bool,
    pub quota_stage: ThresholdStage,
    pub quota_percent_used: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RouteEvaluation {
    pub provider: ProviderKind,
    pub account_id: String,
    pub model: String,
    pub eligible: bool,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RouteDecision {
    pub selected: Option<RouteSelection>,
    pub evaluations: Vec<RouteEvaluation>,
    pub paid_fallback_billed: bool,
}

fn candidate_reasons(
    candidate: &RouteCandidate,
    requirements: &RouteRequirements,
    quota: &QuotaEvaluation,
) -> Vec<ExclusionReason> {
    let mut reasons = Vec::new();
    if (requirements.local_only || requirements.policy == ProjectPolicy::LocalOnly)
        && candidate.external
    {
        reasons.push(ExclusionReason::PolicyLocalOnly);
    }
    if requirements.policy == ProjectPolicy::ApprovedProviders
        && !requirements.allowed_providers.contains(&candidate.provider)
    {
        reasons.push(ExclusionReason::ProviderNotAllowed);
    }
    let pin_configured =
        requirements.pinned_provider.is_some() || requirements.pinned_model.is_some();
    if requirements.route_mode == RouteMode::Pinned && !pin_configured {
        reasons.push(ExclusionReason::PinRequired);
    }
    if requirements
        .pinned_provider
        .is_some_and(|provider| candidate.provider != provider)
        || requirements
            .pinned_model
            .as_deref()
            .is_some_and(|model| candidate.model != model)
    {
        reasons.push(ExclusionReason::PinnedMismatch);
    }
    if !candidate.consented {
        reasons.push(ExclusionReason::ConsentRequired);
    }
    if candidate.route_class == RouteClass::Experimental && !candidate.experimental_opted_in {
        reasons.push(ExclusionReason::ExperimentalNotOptedIn);
    }
    if requirements.route_mode == RouteMode::Manual && !candidate.manual_selected {
        reasons.push(ExclusionReason::ManualSelectionRequired);
    }
    if requirements.requires_tools && !candidate.supports_tools {
        reasons.push(ExclusionReason::CapabilityTools);
    }
    if requirements.requires_structured && !candidate.supports_structured {
        reasons.push(ExclusionReason::CapabilityStructured);
    }
    if candidate.context_tokens < requirements.min_context_tokens {
        reasons.push(ExclusionReason::ContextTooSmall);
    }
    if !candidate.available {
        reasons.push(ExclusionReason::Unavailable);
    }
    if candidate.breaker_open {
        reasons.push(ExclusionReason::BreakerOpen);
    }
    if candidate.persistent_fault {
        reasons.push(ExclusionReason::PersistentFault);
    }
    if candidate.fallback_billed && !requirements.paid_fallback_authorized {
        reasons.push(ExclusionReason::PaidFallbackNotAuthorized);
    }
    if candidate.cost_micros > requirements.budget_remaining_micros {
        reasons.push(ExclusionReason::BudgetInsufficient);
    }
    if candidate.disclosure_refused {
        reasons.push(ExclusionReason::DisclosureNotAllowed);
    }
    if quota.exhausted {
        reasons.push(ExclusionReason::QuotaExhausted);
    }
    reasons
}

fn stage_rank(stage: ThresholdStage) -> u8 {
    match stage {
        ThresholdStage::Normal => 0,
        ThresholdStage::PrepareAlternatives => 1,
        ThresholdStage::PrepareCheckpoint => 2,
        ThresholdStage::MoveNewWork => 3,
        ThresholdStage::Exhausted => 4,
    }
}

fn better(
    mode: RouteMode,
    candidate: &RouteCandidate,
    quota: &QuotaEvaluation,
    current: &RouteCandidate,
    current_quota: &QuotaEvaluation,
) -> bool {
    use std::cmp::Reverse;
    match mode {
        RouteMode::Automatic => {
            let left = (
                stage_rank(quota.stage),
                Reverse(candidate.quality_tier),
                candidate.cost_micros,
            );
            let right = (
                stage_rank(current_quota.stage),
                Reverse(current.quality_tier),
                current.cost_micros,
            );
            left < right
        }
        RouteMode::Quality | RouteMode::Balanced => {
            let left = (Reverse(candidate.quality_tier), candidate.cost_micros);
            let right = (Reverse(current.quality_tier), current.cost_micros);
            left < right
        }
        RouteMode::Economy => {
            let left = (candidate.cost_micros, Reverse(candidate.quality_tier));
            let right = (current.cost_micros, Reverse(current.quality_tier));
            left < right
        }
        RouteMode::SubscriptionFirst => {
            let left = (
                u8::from(!candidate.subscription),
                Reverse(candidate.quality_tier),
                candidate.cost_micros,
            );
            let right = (
                u8::from(!current.subscription),
                Reverse(current.quality_tier),
                current.cost_micros,
            );
            left < right
        }
        RouteMode::LocalFirst => {
            let left = (
                u8::from(candidate.external),
                Reverse(candidate.quality_tier),
                candidate.cost_micros,
            );
            let right = (
                u8::from(current.external),
                Reverse(current.quality_tier),
                current.cost_micros,
            );
            left < right
        }
        RouteMode::Manual | RouteMode::Pinned => candidate.cost_micros < current.cost_micros,
    }
}

/// Evaluates every candidate in input order with observable criteria only and
/// selects at most one eligible route. Excluded routes retain their recorded
/// reasons; hard limits, policy, pin, consent and budget are never overridden
/// by a strong score. Separately billed fallback is selected only with
/// explicit authorization.
pub fn evaluate_routes(
    candidates: &[RouteCandidate],
    requirements: &RouteRequirements,
) -> RouteDecision {
    let mut evaluations = Vec::with_capacity(candidates.len());
    let mut best: Option<(&RouteCandidate, QuotaEvaluation)> = None;
    for candidate in candidates {
        let quota = evaluate_quota(&candidate.quota);
        let reasons = candidate_reasons(candidate, requirements, &quota);
        let eligible = reasons.is_empty();
        evaluations.push(RouteEvaluation {
            provider: candidate.provider,
            account_id: candidate.account_id.clone(),
            model: candidate.model.clone(),
            eligible,
            reasons: reasons
                .iter()
                .map(|reason| reason.as_str().to_string())
                .collect(),
        });
        if !eligible {
            continue;
        }
        let replace = match &best {
            None => true,
            Some((current, current_quota)) => better(
                requirements.route_mode,
                candidate,
                &quota,
                current,
                current_quota,
            ),
        };
        if replace {
            best = Some((candidate, quota));
        }
    }
    let selected = best.map(|(candidate, quota)| RouteSelection {
        provider: candidate.provider,
        account_id: candidate.account_id.clone(),
        model: candidate.model.clone(),
        effort: candidate.effort,
        quality_tier: candidate.quality_tier,
        cost_micros: candidate.cost_micros,
        subscription: candidate.subscription,
        fallback_billed: candidate.fallback_billed,
        quota_stage: quota.stage,
        quota_percent_used: quota.percent_used,
    });
    let paid_fallback_billed = selected.as_ref().is_some_and(|selection| {
        selection.fallback_billed && requirements.paid_fallback_authorized
    });
    RouteDecision {
        selected,
        evaluations,
        paid_fallback_billed,
    }
}

/// Resolves a broad-to-narrow route-mode stack (global, project, agent, task,
/// request): a pinned scope wins; otherwise the narrowest non-`automatic`
/// mode applies, and an all-automatic stack stays `automatic`.
pub fn resolve_route_mode(modes: &[RouteMode]) -> RouteMode {
    if modes.contains(&RouteMode::Pinned) {
        return RouteMode::Pinned;
    }
    for mode in modes.iter().rev() {
        if *mode != RouteMode::Automatic {
            return *mode;
        }
    }
    RouteMode::Automatic
}

/// One resolved broad-to-narrow route-scope setting entry supplied by the
/// trusted host. `Request` is supplied per call; stored entries are
/// `Global`, `Project`, `Agent` and `Task`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteScopeEntry {
    pub scope: RouteScopeKind,
    pub scope_ref: String,
    pub route_mode: RouteMode,
    pub policy: ProjectPolicy,
    pub local_only: bool,
    pub allowed_providers: Option<Vec<ProviderKind>>,
    pub pinned_provider: Option<ProviderKind>,
    pub pinned_model: Option<String>,
    pub paid_fallback_authorized: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RouteSettingSources {
    pub route_mode: RouteScopeKind,
    pub policy: RouteScopeKind,
    pub local_only: RouteScopeKind,
    pub allowed_providers: RouteScopeKind,
    pub pinned_provider: Option<RouteScopeKind>,
    pub pinned_model: Option<RouteScopeKind>,
    pub paid_fallback_authorized: RouteScopeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveRouteSettings {
    pub route_mode: RouteMode,
    pub policy: ProjectPolicy,
    pub local_only: bool,
    pub allowed_providers: Vec<ProviderKind>,
    pub pinned_provider: Option<ProviderKind>,
    pub pinned_model: Option<String>,
    pub paid_fallback_authorized: bool,
    pub sources: RouteSettingSources,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRoutePolicy {
    pub requirements: RouteRequirements,
    pub effective: EffectiveRouteSettings,
    pub stack: Vec<RouteScopeEntry>,
}

fn policy_rank(policy: ProjectPolicy) -> u8 {
    match policy {
        ProjectPolicy::Standard => 0,
        ProjectPolicy::Custom => 1,
        ProjectPolicy::Restricted => 2,
        ProjectPolicy::ApprovedProviders => 3,
        ProjectPolicy::LocalOnly => 4,
    }
}

fn scope_rank(scope: RouteScopeKind) -> u8 {
    match scope {
        RouteScopeKind::Global => 0,
        RouteScopeKind::Project => 1,
        RouteScopeKind::Agent => 2,
        RouteScopeKind::Task => 3,
        RouteScopeKind::Request => 4,
    }
}

/// Builds the request-scope entry from caller-supplied requirements. A
/// request allowed-provider list is a restriction only when non-empty or when
/// the request policy is `approved_providers`; paid fallback is explicit only
/// when the request authorizes it.
pub fn request_scope_entry(request: &RouteRequirements) -> RouteScopeEntry {
    let allowed = if request.policy == ProjectPolicy::ApprovedProviders
        || !request.allowed_providers.is_empty()
    {
        Some(request.allowed_providers.clone())
    } else {
        None
    };
    RouteScopeEntry {
        scope: RouteScopeKind::Request,
        scope_ref: String::new(),
        route_mode: request.route_mode,
        policy: request.policy,
        local_only: request.local_only,
        allowed_providers: allowed,
        pinned_provider: request.pinned_provider,
        pinned_model: request.pinned_model.clone(),
        paid_fallback_authorized: if request.paid_fallback_authorized {
            Some(true)
        } else {
            None
        },
    }
}

/// Resolves a broad-to-narrow stack (`Global`, `Project`, `Agent`, `Task` and
/// the explicit `Request` entry) with fixed narrowing precedence: any
/// `pinned` mode wins, otherwise the narrowest non-`automatic` mode applies;
/// the strictest policy wins (narrowest on ties); `local_only` is sticky;
/// allowed-provider lists intersect (an empty list excludes all); conflicting
/// pin values fail `pin_conflict`; paid fallback is enabled only when the
/// narrowest explicit decision authorizes it and stays off by default.
pub fn resolve_route_policy(
    stored: &[RouteScopeEntry],
    request_entry: &RouteScopeEntry,
    request: &RouteRequirements,
) -> Result<ResolvedRoutePolicy, &'static str> {
    if request_entry.scope != RouteScopeKind::Request
        || stored.len() + 1 > 5
        || stored
            .iter()
            .any(|entry| entry.scope == RouteScopeKind::Request)
    {
        return Err("route_scope_stack");
    }
    let mut last_rank = None;
    for entry in stored {
        let rank = scope_rank(entry.scope);
        if let Some(previous) = last_rank
            && rank <= previous
        {
            return Err("route_scope_stack");
        }
        last_rank = Some(rank);
    }
    let mut stack: Vec<RouteScopeEntry> = stored.to_vec();
    stack.push(request_entry.clone());
    let narrowest = stack
        .last()
        .map(|entry| entry.scope)
        .unwrap_or(RouteScopeKind::Request);

    let mut route_mode = RouteMode::Automatic;
    let mut route_mode_source = narrowest;
    let mut found = false;
    for entry in stack.iter().rev() {
        if entry.route_mode == RouteMode::Pinned {
            route_mode = RouteMode::Pinned;
            route_mode_source = entry.scope;
            found = true;
            break;
        }
    }
    if !found {
        for entry in stack.iter().rev() {
            if entry.route_mode != RouteMode::Automatic {
                route_mode = entry.route_mode;
                route_mode_source = entry.scope;
                break;
            }
        }
    }

    let mut policy = ProjectPolicy::Standard;
    let mut policy_source = narrowest;
    let mut best_rank = 0u8;
    for entry in &stack {
        let rank = policy_rank(entry.policy);
        if rank >= best_rank {
            best_rank = rank;
            policy = entry.policy;
            policy_source = entry.scope;
        }
    }

    let mut local_only = false;
    let mut local_only_source = narrowest;
    for entry in stack.iter().rev() {
        if entry.local_only {
            local_only = true;
            local_only_source = entry.scope;
            break;
        }
    }

    let lists: Vec<(&Vec<ProviderKind>, RouteScopeKind)> = stack
        .iter()
        .filter_map(|entry| {
            entry
                .allowed_providers
                .as_ref()
                .map(|list| (list, entry.scope))
        })
        .collect();
    let (allowed_providers, allowed_source) = match lists.first() {
        None => (Vec::new(), narrowest),
        Some((base, _)) => {
            let mut intersection: Vec<ProviderKind> = Vec::new();
            for provider in base.iter().copied() {
                if lists.iter().all(|(list, _)| list.contains(&provider))
                    && !intersection.contains(&provider)
                {
                    intersection.push(provider);
                }
            }
            let source = lists.last().map(|(_, scope)| *scope).unwrap_or(narrowest);
            (intersection, source)
        }
    };
    // An explicit allowed-provider list is always restrictive: enforce it via
    // the approved-providers policy unless a stricter policy already applies.
    if !lists.is_empty() && policy_rank(policy) < policy_rank(ProjectPolicy::ApprovedProviders) {
        policy = ProjectPolicy::ApprovedProviders;
        policy_source = allowed_source;
    }

    let mut pinned_provider: Option<ProviderKind> = None;
    let mut pinned_provider_source: Option<RouteScopeKind> = None;
    for entry in &stack {
        if let Some(provider) = entry.pinned_provider {
            match pinned_provider {
                None => {
                    pinned_provider = Some(provider);
                    pinned_provider_source = Some(entry.scope);
                }
                Some(existing) if existing == provider => {
                    pinned_provider_source = Some(entry.scope);
                }
                Some(_) => return Err("pin_conflict"),
            }
        }
    }
    let mut pinned_model: Option<String> = None;
    let mut pinned_model_source: Option<RouteScopeKind> = None;
    for entry in &stack {
        if let Some(model) = entry.pinned_model.as_deref() {
            match pinned_model.as_deref() {
                None => {
                    pinned_model = Some(model.to_string());
                    pinned_model_source = Some(entry.scope);
                }
                Some(existing) if existing == model => {
                    pinned_model_source = Some(entry.scope);
                }
                Some(_) => return Err("pin_conflict"),
            }
        }
    }

    let mut paid_fallback_authorized = false;
    let mut paid_source = narrowest;
    for entry in stack.iter().rev() {
        if let Some(authorized) = entry.paid_fallback_authorized {
            paid_fallback_authorized = authorized;
            paid_source = entry.scope;
            break;
        }
    }

    let sources = RouteSettingSources {
        route_mode: route_mode_source,
        policy: policy_source,
        local_only: local_only_source,
        allowed_providers: allowed_source,
        pinned_provider: pinned_provider_source,
        pinned_model: pinned_model_source,
        paid_fallback_authorized: paid_source,
    };
    let effective = EffectiveRouteSettings {
        route_mode,
        policy,
        local_only,
        allowed_providers: allowed_providers.clone(),
        pinned_provider,
        pinned_model: pinned_model.clone(),
        paid_fallback_authorized,
        sources,
    };
    let requirements = RouteRequirements {
        route_mode,
        policy,
        local_only,
        allowed_providers,
        pinned_provider,
        pinned_model,
        requires_tools: request.requires_tools,
        requires_structured: request.requires_structured,
        min_context_tokens: request.min_context_tokens,
        budget_remaining_micros: request.budget_remaining_micros,
        paid_fallback_authorized,
    };
    Ok(ResolvedRoutePolicy {
        requirements,
        effective,
        stack,
    })
}

/// Narrows the request-scope entry and candidate flags with the stored WP03
/// registry facts. Missing consent, a missing account route or missing project
/// constraints can never make a candidate eligible; a registry read failure
/// fails closed with `registry_unavailable`. Enabling a model changes only
/// consent and never sets a pin, a spending limit or a project restriction.
pub fn narrow_route_with_registry(
    project_id: &str,
    request_entry: &mut RouteScopeEntry,
    candidates: &mut [RouteCandidate],
    registry: &CapabilityRegistry,
) -> Result<(), &'static str> {
    if request_entry.scope != RouteScopeKind::Request {
        return Err("route_scope_stack");
    }
    let constraints = registry
        .project_constraints(project_id)
        .map_err(|_| "registry_unavailable")?;
    if let Some(constraints) = constraints {
        if constraints.local_only {
            request_entry.local_only = true;
        }
        if let Some(allowed) = constraints.allowed_providers {
            let combined = match request_entry.allowed_providers.take() {
                Some(existing) => existing
                    .into_iter()
                    .filter(|provider| allowed.contains(provider))
                    .collect(),
                None => allowed,
            };
            request_entry.allowed_providers = Some(combined);
            if policy_rank(request_entry.policy) < policy_rank(ProjectPolicy::ApprovedProviders) {
                request_entry.policy = ProjectPolicy::ApprovedProviders;
            }
        }
        if let Some(model) = constraints.pinned_model_id {
            match request_entry.pinned_model.as_deref() {
                Some(existing) if existing != model => return Err("pin_conflict"),
                _ => request_entry.pinned_model = Some(model),
            }
        }
    }
    for candidate in candidates.iter_mut() {
        let consent = registry
            .consent_decision(
                candidate.provider,
                &candidate.account_id,
                &candidate.model,
                &candidate.model_version,
            )
            .map_err(|_| "registry_unavailable")?;
        let stored_consent = matches!(consent, Some(ConsentDecision::Enabled));
        candidate.consented = candidate.consented && stored_consent;
        let route = registry
            .account_route(
                candidate.provider,
                &candidate.account_id,
                candidate.route_class,
            )
            .map_err(|_| "registry_unavailable")?;
        let stored_opt_in = route.is_some_and(|record| record.experimental_opt_in);
        candidate.experimental_opted_in = candidate.experimental_opted_in && stored_opt_in;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Persistent faults, active health checks and DST-aware quota windows (v4)
// ---------------------------------------------------------------------------

/// True for failure classes that require explicit corrective action and are
/// never counted as transient breaker failures (Q37).
pub fn is_persistent_failure(class: FailureClass) -> bool {
    class.is_persistent()
}

/// Deterministic, lookup-only active health-check decision for one configured
/// route key. Passive health stays the default: an absent or disabled
/// configuration never yields a due probe. Fixed order: disabled,
/// probe_in_flight, limit_exhausted, not_due, due.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_active_health(
    enabled: bool,
    interval_s: i64,
    window_s: i64,
    max_probes_per_window: u32,
    last_reserved_at: Option<i64>,
    probe_in_flight: bool,
    probes_in_window: u32,
    now: i64,
) -> ActiveHealthDue {
    if !enabled
        || interval_s <= 0
        || window_s <= 0
        || max_probes_per_window == 0
        || max_probes_per_window > 32
    {
        return ActiveHealthDue::Disabled;
    }
    if probe_in_flight {
        return ActiveHealthDue::ProbeInFlight;
    }
    let window_start = now.div_euclid(window_s) * window_s;
    if probes_in_window >= max_probes_per_window {
        return ActiveHealthDue::LimitExhausted {
            next_window_at: window_start.saturating_add(window_s),
        };
    }
    if let Some(last) = last_reserved_at
        && now < last.saturating_add(interval_s)
    {
        return ActiveHealthDue::NotDue {
            next_due_at: last.saturating_add(interval_s),
        };
    }
    ActiveHealthDue::Due
}

/// Result of the deterministic active health evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ActiveHealthDue {
    Disabled,
    ProbeInFlight,
    LimitExhausted { next_window_at: i64 },
    NotDue { next_due_at: i64 },
    Due,
}

fn resolve_local_boundary(
    tz: &TimeZone,
    date: Date,
    hour: i8,
    minute: i8,
) -> Result<i64, &'static str> {
    let dt = date.at(hour, minute, 0, 0);
    let ambiguous = tz.to_ambiguous_timestamp(dt);
    let offset = match ambiguous.offset() {
        AmbiguousOffset::Unambiguous { offset } => offset,
        // Fixed gap/fold choice: a nonexistent local boundary resolves to the
        // first valid instant after the gap; an ambiguous fold resolves to the
        // earlier offset.
        AmbiguousOffset::Gap { before, .. } => before,
        AmbiguousOffset::Fold { before, .. } => before,
    };
    let ts = offset.to_timestamp(dt).map_err(|_| "health_zone")?;
    Ok(ts.as_second())
}

/// Next local midnight reset boundary for a daily, weekly (Monday) or monthly
/// quota window in the configured IANA time zone, computed with the bundled
/// jiff tz database. A nonexistent boundary uses the pre-transition offset
/// (shifted forward by the gap duration, equal to the first valid instant for
/// a midnight gap); a fold uses the earlier offset. Unknown zones and invalid
/// inputs fail closed.
pub fn next_window_reset(
    window: ResetWindow,
    now_unix_seconds: i64,
    zone_name: &str,
) -> Result<i64, &'static str> {
    if zone_name.is_empty() || zone_name.chars().count() > 128 {
        return Err("health_zone");
    }
    let tz = TimeZone::get(zone_name).map_err(|_| "health_zone")?;
    let ts = Timestamp::from_second(now_unix_seconds).map_err(|_| "health_zone")?;
    let date = ts.to_zoned_datetime(tz.clone()).date();
    let next_date = match window {
        ResetWindow::Daily => date.tomorrow().map_err(|_| "health_zone")?,
        ResetWindow::Weekly => {
            let mut cursor = date;
            loop {
                cursor = cursor.tomorrow().map_err(|_| "health_zone")?;
                if cursor.weekday() == jiff::civil::Weekday::Monday {
                    break cursor;
                }
            }
        }
        ResetWindow::Monthly => {
            let (year, month) = (date.year(), date.month());
            let (next_year, next_month) = if month == 12 {
                (year.checked_add(1).ok_or("health_zone")?, 1)
            } else {
                (year, month + 1)
            };
            Date::new(next_year, next_month, 1).map_err(|_| "health_zone")?
        }
    };
    resolve_local_boundary(&tz, next_date, 0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use impkeeper_core::ids::DeterministicRandom;

    fn candidate(provider: ProviderKind, model: &str) -> RouteCandidate {
        RouteCandidate {
            provider,
            account_id: "acct-a".into(),
            model: model.into(),
            model_version: "v1".into(),
            effort: Some(Effort::Medium),
            route_class: RouteClass::Official,
            experimental_opted_in: false,
            external: true,
            consented: true,
            manual_selected: false,
            supports_tools: true,
            supports_structured: true,
            context_tokens: 200_000,
            quality_tier: 3,
            subscription: false,
            available: true,
            breaker_open: false,
            persistent_fault: false,
            quota: QuotaState::reported(100, 0, None),
            cost_micros: 100,
            fallback_billed: false,
            disclosure_refused: false,
        }
    }

    #[test]
    fn thresholds_prepare_work_without_interrupting() {
        assert_eq!(
            evaluate_quota(&QuotaState::reported(100, 64, None)).stage,
            ThresholdStage::Normal
        );
        let at65 = evaluate_quota(&QuotaState::reported(100, 65, None));
        assert_eq!(at65.stage, ThresholdStage::PrepareAlternatives);
        assert!(
            at65.prepare_alternatives
                && !at65.prepare_checkpoint
                && !at65.move_new_work
                && !at65.exhausted
                && !at65.interrupt
        );
        assert_eq!(
            evaluate_quota(&QuotaState::reported(100, 80, None)).stage,
            ThresholdStage::PrepareCheckpoint
        );
        assert_eq!(
            evaluate_quota(&QuotaState::reported(100, 90, None)).stage,
            ThresholdStage::MoveNewWork
        );
        let at100 = evaluate_quota(&QuotaState::reported(100, 100, Some(50)));
        assert_eq!(at100.stage, ThresholdStage::Exhausted);
        assert!(at100.exhausted && !at100.interrupt);
        assert_eq!(at100.reset_at, Some(50));
    }

    #[test]
    fn unknown_quota_never_invents_value_or_reset() {
        let evaluation = evaluate_quota(&QuotaState::unknown());
        assert_eq!(evaluation.percent_used, None);
        assert_eq!(evaluation.stage, ThresholdStage::Normal);
        assert_eq!(evaluation.reset_at, None);
        assert!(!evaluation.exhausted && !evaluation.interrupt);
    }

    #[test]
    fn known_reset_has_no_jitter_and_unknown_reset_is_bounded() {
        let policy = BackoffPolicy::default();
        let mut first = DeterministicRandom::new(5);
        let known = plan_quota_wait(Some(1_030), 0, &policy, 1_000, &mut first, 3_600).unwrap();
        assert_eq!(known.next_eligible_at, Some(1_030));
        assert_eq!(known.source, "reported_reset");
        assert_eq!(known.delay_seconds, 30);

        let clamped =
            plan_quota_wait(Some(1_000 + 10_000), 0, &policy, 1_000, &mut first, 3_600).unwrap();
        assert_eq!(clamped.next_eligible_at, Some(1_000 + 3_600));
        assert_eq!(clamped.delay_seconds, 3_600);

        let mut a = DeterministicRandom::new(9);
        let mut b = DeterministicRandom::new(9);
        let plan_a = plan_quota_wait(None, 1, &policy, 1_000, &mut a, 3_600).unwrap();
        let plan_b = plan_quota_wait(None, 1, &policy, 1_000, &mut b, 3_600).unwrap();
        assert_eq!(plan_a, plan_b);
        assert_eq!(plan_a.source, "backoff_jitter");
        assert!(plan_a.delay_seconds > 0 && plan_a.delay_seconds <= 3_600);
        assert_eq!(plan_a.next_eligible_at, Some(1_000 + plan_a.delay_seconds));

        let exhausted =
            plan_quota_wait(None, policy.max_attempts, &policy, 1_000, &mut a, 3_600).unwrap();
        assert!(exhausted.attempts_exhausted);
        assert_eq!(exhausted.next_eligible_at, None);
        assert_eq!(exhausted.source, "backoff_limit");

        assert!(plan_quota_wait(None, 0, &policy, 1_000, &mut a, 0).is_err());
        assert!(
            plan_quota_wait(None, 0, &policy, 1_000, &mut a, MAX_QUOTA_WAIT_SECONDS + 1).is_err()
        );
    }

    #[test]
    fn error_kinds_map_to_fixed_failure_classes() {
        assert_eq!(
            classify_error(ErrorKind::RateLimited),
            Some(FailureClass::Throttling)
        );
        assert_eq!(
            classify_error(ErrorKind::QuotaExhausted),
            Some(FailureClass::Quota)
        );
        assert_eq!(
            classify_error(ErrorKind::AuthRevoked),
            Some(FailureClass::Auth)
        );
        assert_eq!(
            classify_error(ErrorKind::Malformed),
            Some(FailureClass::MalformedResponse)
        );
        assert_eq!(
            classify_error(ErrorKind::Timeout),
            Some(FailureClass::Network)
        );
        assert_eq!(
            classify_error(ErrorKind::InvalidRequest),
            Some(FailureClass::InvalidInput)
        );
        assert_eq!(
            classify_error(ErrorKind::ServerError),
            Some(FailureClass::Outage)
        );
        assert_eq!(classify_error(ErrorKind::Cancelled), None);
    }

    #[test]
    fn hard_limits_policy_pin_and_consent_exclude_with_reasons() {
        let mut external = candidate(ProviderKind::OpenAi, "gpt");
        external.consented = false;
        let pinned = candidate(ProviderKind::Anthropic, "claude");
        let mut local = candidate(ProviderKind::OllamaLocal, "local");
        local.external = false;
        local.cost_micros = 100;
        let mut exhausted = candidate(ProviderKind::Gemini, "gem");
        exhausted.quota = QuotaState::reported(100, 100, Some(2_000));
        let mut open = candidate(ProviderKind::Mistral, "mistral");
        open.breaker_open = true;
        let mut billed = candidate(ProviderKind::DeepSeek, "ds");
        billed.fallback_billed = true;
        let mut costly = candidate(ProviderKind::Kimi, "kimi");
        costly.cost_micros = 5_000;
        let candidates = vec![
            external,
            pinned.clone(),
            local,
            exhausted,
            open,
            billed,
            costly,
        ];
        let requirements = RouteRequirements {
            pinned_provider: Some(ProviderKind::Anthropic),
            pinned_model: Some("claude".into()),
            requires_structured: true,
            budget_remaining_micros: 1_000,
            ..RouteRequirements::default()
        };
        let decision = evaluate_routes(&candidates, &requirements);
        let reasons: Vec<Vec<String>> = decision
            .evaluations
            .iter()
            .map(|evaluation| evaluation.reasons.clone())
            .collect();
        assert_eq!(reasons[0], vec!["pinned_mismatch", "consent_required"]);
        assert!(reasons[1].is_empty());
        assert_eq!(reasons[2], vec!["pinned_mismatch"]);
        assert_eq!(reasons[3], vec!["pinned_mismatch", "quota_exhausted"]);
        assert_eq!(reasons[4], vec!["pinned_mismatch", "breaker_open"]);
        assert_eq!(
            reasons[5],
            vec!["pinned_mismatch", "paid_fallback_not_authorized"]
        );
        assert_eq!(reasons[6], vec!["pinned_mismatch", "budget_insufficient"]);
        let selected = decision.selected.expect("pinned route selected");
        assert_eq!(selected.provider, ProviderKind::Anthropic);
        assert!(!decision.paid_fallback_billed);

        let local_only = RouteRequirements {
            policy: ProjectPolicy::LocalOnly,
            ..RouteRequirements::default()
        };
        let local_decision =
            evaluate_routes(&[candidate(ProviderKind::OpenAi, "gpt")], &local_only);
        assert_eq!(
            local_decision.evaluations[0].reasons,
            vec!["policy_local_only"]
        );
        assert!(local_decision.selected.is_none());
    }

    #[test]
    fn paid_fallback_stays_off_until_authorized_and_modes_rank_observably() {
        let normal = candidate(ProviderKind::OpenAi, "gpt");
        let mut fallback = candidate(ProviderKind::Kimi, "kimi");
        fallback.fallback_billed = true;
        fallback.cost_micros = 10;
        let requirements = RouteRequirements::default();
        let denied = evaluate_routes(&[fallback.clone(), normal.clone()], &requirements);
        assert_eq!(denied.selected.unwrap().provider, ProviderKind::OpenAi);
        assert!(!denied.paid_fallback_billed);

        let authorized = RouteRequirements {
            paid_fallback_authorized: true,
            route_mode: RouteMode::Economy,
            ..RouteRequirements::default()
        };
        let decision = evaluate_routes(&[normal, fallback], &authorized);
        assert_eq!(decision.selected.unwrap().provider, ProviderKind::Kimi);
        assert!(decision.paid_fallback_billed);
    }

    #[test]
    fn mode_stack_narrows_and_pin_wins() {
        assert_eq!(resolve_route_mode(&[]), RouteMode::Automatic);
        assert_eq!(
            resolve_route_mode(&[
                RouteMode::Automatic,
                RouteMode::Economy,
                RouteMode::Automatic
            ]),
            RouteMode::Economy
        );
        assert_eq!(
            resolve_route_mode(&[RouteMode::Pinned, RouteMode::Manual, RouteMode::Automatic]),
            RouteMode::Pinned
        );
        assert_eq!(
            resolve_route_mode(&[RouteMode::Quality, RouteMode::Manual]),
            RouteMode::Manual
        );
    }

    #[test]
    fn disclosure_reason_sits_between_budget_and_quota() {
        let mut blocked = candidate(ProviderKind::OpenAi, "gpt");
        blocked.consented = false;
        blocked.disclosure_refused = true;
        blocked.quota = QuotaState::reported(100, 100, None);
        let decision = evaluate_routes(
            &[blocked],
            &RouteRequirements {
                budget_remaining_micros: 0,
                ..RouteRequirements::default()
            },
        );
        assert_eq!(
            decision.evaluations[0].reasons,
            vec![
                "consent_required",
                "budget_insufficient",
                "disclosure_not_allowed",
                "quota_exhausted"
            ]
        );
    }

    #[test]
    fn exclusion_reason_order_and_remaining_conditions_are_fixed() {
        let mut blocked = candidate(ProviderKind::Anthropic, "claude");
        blocked.consented = false;
        blocked.breaker_open = true;
        let requirements = RouteRequirements {
            policy: ProjectPolicy::ApprovedProviders,
            local_only: true,
            allowed_providers: vec![ProviderKind::OpenAi],
            pinned_provider: Some(ProviderKind::Anthropic),
            pinned_model: Some("different".into()),
            ..RouteRequirements::default()
        };
        let decision = evaluate_routes(&[blocked], &requirements);
        assert_eq!(
            decision.evaluations[0].reasons,
            vec![
                "policy_local_only",
                "provider_not_allowed",
                "pinned_mismatch",
                "consent_required",
                "breaker_open"
            ]
        );
        assert!(decision.selected.is_none());

        let mut experimental = candidate(ProviderKind::Gemini, "gem");
        experimental.route_class = RouteClass::Experimental;
        let mut manual_candidate = candidate(ProviderKind::OpenAi, "gpt");
        manual_candidate.manual_selected = false;
        let mut no_tools = candidate(ProviderKind::Mistral, "m");
        no_tools.supports_tools = false;
        no_tools.supports_structured = false;
        no_tools.context_tokens = 10;
        let mut unavailable = candidate(ProviderKind::DeepSeek, "ds");
        unavailable.available = false;
        unavailable.manual_selected = true;
        let checks = evaluate_routes(
            &[experimental, manual_candidate, no_tools, unavailable],
            &RouteRequirements {
                route_mode: RouteMode::Manual,
                requires_tools: true,
                requires_structured: true,
                min_context_tokens: 100,
                ..RouteRequirements::default()
            },
        );
        assert!(
            checks.evaluations[0]
                .reasons
                .contains(&"experimental_not_opted_in".to_string())
        );
        assert!(
            checks.evaluations[1]
                .reasons
                .contains(&"manual_selection_required".to_string())
        );
        let no_tools_reasons = &checks.evaluations[2].reasons;
        assert!(no_tools_reasons.contains(&"capability_tools".to_string()));
        assert!(no_tools_reasons.contains(&"capability_structured".to_string()));
        assert!(no_tools_reasons.contains(&"context_too_small".to_string()));
        assert_eq!(checks.evaluations[3].reasons, vec!["unavailable"]);

        let pin_required = evaluate_routes(
            &[candidate(ProviderKind::OpenAi, "gpt")],
            &RouteRequirements {
                route_mode: RouteMode::Pinned,
                ..RouteRequirements::default()
            },
        );
        assert_eq!(pin_required.evaluations[0].reasons, vec!["pin_required"]);

        let empty_allowed = evaluate_routes(
            &[candidate(ProviderKind::OpenAi, "gpt")],
            &RouteRequirements {
                policy: ProjectPolicy::ApprovedProviders,
                ..RouteRequirements::default()
            },
        );
        assert_eq!(
            empty_allowed.evaluations[0].reasons,
            vec!["provider_not_allowed"]
        );
    }

    #[test]
    fn ranking_modes_and_tie_breaks_are_observable() {
        let mut expensive = candidate(ProviderKind::Anthropic, "expensive");
        expensive.quality_tier = 5;
        expensive.cost_micros = 500;
        let mut cheap = candidate(ProviderKind::OpenAi, "cheap");
        cheap.quality_tier = 2;
        cheap.cost_micros = 10;
        let mut subscription = candidate(ProviderKind::Mistral, "sub");
        subscription.subscription = true;
        subscription.quality_tier = 3;
        subscription.cost_micros = 100;
        let mut local = candidate(ProviderKind::OllamaLocal, "local");
        local.external = false;
        local.cost_micros = 300;
        let mut manual = candidate(ProviderKind::DeepSeek, "manual");
        manual.manual_selected = true;
        manual.cost_micros = 400;
        let candidates = vec![
            expensive.clone(),
            cheap.clone(),
            subscription.clone(),
            local.clone(),
            manual.clone(),
        ];

        let selected = |req: &RouteRequirements| {
            evaluate_routes(&candidates, req)
                .selected
                .map(|selection| selection.model)
        };
        let base = RouteRequirements {
            route_mode: RouteMode::Quality,
            ..RouteRequirements::default()
        };
        assert_eq!(
            selected(&RouteRequirements {
                route_mode: RouteMode::Quality,
                ..base.clone()
            }),
            Some("expensive".into())
        );
        assert_eq!(
            selected(&RouteRequirements {
                route_mode: RouteMode::Balanced,
                ..base.clone()
            }),
            Some("expensive".into())
        );
        assert_eq!(
            selected(&RouteRequirements {
                route_mode: RouteMode::Economy,
                ..base.clone()
            }),
            Some("cheap".into())
        );
        assert_eq!(
            selected(&RouteRequirements {
                route_mode: RouteMode::SubscriptionFirst,
                ..base.clone()
            }),
            Some("sub".into())
        );
        assert_eq!(
            selected(&RouteRequirements {
                route_mode: RouteMode::LocalFirst,
                ..base.clone()
            }),
            Some("local".into())
        );
        assert_eq!(
            selected(&RouteRequirements {
                route_mode: RouteMode::Manual,
                ..base.clone()
            }),
            Some("manual".into())
        );
        assert_eq!(
            selected(&RouteRequirements {
                route_mode: RouteMode::Pinned,
                ..base.clone()
            }),
            None
        );

        // Identical candidates keep input order on a tie.
        let tie_a = candidate(ProviderKind::OpenAi, "first");
        let tie_b = candidate(ProviderKind::OpenAi, "second");
        let tie = evaluate_routes(&[tie_a, tie_b], &base);
        assert_eq!(tie.selected.unwrap().model, "first");
    }

    #[test]
    fn wait_plan_clamps_wait_limit_and_past_known_reset() {
        let policy = BackoffPolicy::default();
        let mut random = DeterministicRandom::new(4);
        let clamped = plan_quota_wait(None, 0, &policy, 1_000, &mut random, 1).unwrap();
        assert_eq!(clamped.source, "backoff_wait_limit");
        assert_eq!(clamped.delay_seconds, 1);
        assert_eq!(clamped.next_eligible_at, Some(1_001));
        let past = plan_quota_wait(Some(900), 0, &policy, 1_000, &mut random, 3_600).unwrap();
        assert_eq!(past.source, "reported_reset");
        assert_eq!(past.delay_seconds, 0);
        assert_eq!(past.next_eligible_at, Some(1_000));
        assert_eq!(
            plan_quota_wait(None, 0, &policy, 1_000, &mut random, -5).unwrap_err(),
            "quota_wait_limit"
        );
        let malformed = evaluate_quota(&QuotaState {
            label: QuotaLabel::Reported,
            limit: None,
            used: Some(5),
            reset_at: Some(60),
        });
        assert_eq!(malformed.percent_used, None);
        assert_eq!(malformed.stage, ThresholdStage::Normal);
        assert_eq!(malformed.reset_at, None);
    }
    fn scope_entry(
        scope: RouteScopeKind,
        route_mode: RouteMode,
        policy: ProjectPolicy,
    ) -> RouteScopeEntry {
        RouteScopeEntry {
            scope,
            scope_ref: String::new(),
            route_mode,
            policy,
            local_only: false,
            allowed_providers: None,
            pinned_provider: None,
            pinned_model: None,
            paid_fallback_authorized: None,
        }
    }

    #[test]
    fn resolve_route_policy_covers_precedence_and_conflicts() {
        let request = RouteRequirements::default();
        let request_entry = request_scope_entry(&request);
        let resolved = resolve_route_policy(&[], &request_entry, &request).unwrap();
        assert_eq!(resolved.requirements.route_mode, RouteMode::Automatic);
        assert_eq!(
            resolved.effective.sources.route_mode,
            RouteScopeKind::Request
        );
        let stored = vec![scope_entry(
            RouteScopeKind::Global,
            RouteMode::Pinned,
            ProjectPolicy::Standard,
        )];
        let manual_request = RouteRequirements {
            route_mode: RouteMode::Manual,
            ..RouteRequirements::default()
        };
        let manual_entry = request_scope_entry(&manual_request);
        let resolved = resolve_route_policy(&stored, &manual_entry, &manual_request).unwrap();
        assert_eq!(resolved.requirements.route_mode, RouteMode::Pinned);
        assert_eq!(
            resolved.effective.sources.route_mode,
            RouteScopeKind::Global
        );
        let mut sticky = scope_entry(
            RouteScopeKind::Project,
            RouteMode::Automatic,
            ProjectPolicy::Standard,
        );
        sticky.local_only = true;
        let resolved = resolve_route_policy(&[sticky], &request_entry, &request).unwrap();
        assert!(resolved.requirements.local_only);
        assert_eq!(
            resolved.effective.sources.local_only,
            RouteScopeKind::Project
        );
        assert!(
            !resolve_route_policy(&[], &request_entry, &request)
                .unwrap()
                .requirements
                .local_only
        );
        let mut global = scope_entry(
            RouteScopeKind::Global,
            RouteMode::Automatic,
            ProjectPolicy::Standard,
        );
        global.paid_fallback_authorized = Some(true);
        let mut task = scope_entry(
            RouteScopeKind::Task,
            RouteMode::Automatic,
            ProjectPolicy::Standard,
        );
        task.paid_fallback_authorized = Some(false);
        let resolved =
            resolve_route_policy(&[global.clone(), task], &request_entry, &request).unwrap();
        assert!(!resolved.requirements.paid_fallback_authorized);
        assert_eq!(
            resolved.effective.sources.paid_fallback_authorized,
            RouteScopeKind::Task
        );
        let paid_request = RouteRequirements {
            paid_fallback_authorized: true,
            ..RouteRequirements::default()
        };
        let paid_entry = request_scope_entry(&paid_request);
        let resolved = resolve_route_policy(&[global], &paid_entry, &paid_request).unwrap();
        assert!(resolved.requirements.paid_fallback_authorized);
        assert_eq!(
            resolved.effective.sources.paid_fallback_authorized,
            RouteScopeKind::Request
        );
        let allow_request = RouteRequirements {
            allowed_providers: vec![ProviderKind::OpenAi, ProviderKind::OpenAi],
            ..RouteRequirements::default()
        };
        let allow_entry = request_scope_entry(&allow_request);
        let resolved = resolve_route_policy(&[], &allow_entry, &allow_request).unwrap();
        assert_eq!(
            resolved.requirements.policy,
            ProjectPolicy::ApprovedProviders
        );
        assert_eq!(
            resolved.requirements.allowed_providers,
            vec![ProviderKind::OpenAi]
        );
        assert_eq!(
            resolved.effective.sources.allowed_providers,
            RouteScopeKind::Request
        );
        let mut first = scope_entry(
            RouteScopeKind::Global,
            RouteMode::Automatic,
            ProjectPolicy::Standard,
        );
        first.pinned_model = Some("gpt".into());
        let mut second = scope_entry(
            RouteScopeKind::Task,
            RouteMode::Automatic,
            ProjectPolicy::Standard,
        );
        second.pinned_model = Some("claude".into());
        assert_eq!(
            resolve_route_policy(&[first, second], &request_entry, &request),
            Err("pin_conflict")
        );
    }
}

#[cfg(test)]
mod health_clock_tests {
    use super::*;

    #[test]
    fn persistent_classes_never_count_as_transient() {
        for class in [
            FailureClass::Auth,
            FailureClass::Permission,
            FailureClass::InvalidInput,
            FailureClass::Quota,
            FailureClass::UnavailableModel,
            FailureClass::MalformedResponse,
            FailureClass::ContextOrTool,
        ] {
            assert!(is_persistent_failure(class));
            assert!(!class.is_transient());
        }
        for class in [
            FailureClass::Throttling,
            FailureClass::Network,
            FailureClass::Outage,
        ] {
            assert!(!is_persistent_failure(class));
            assert!(class.is_transient());
        }
    }

    #[test]
    fn active_health_default_off_and_fixed_decision_order() {
        assert_eq!(
            evaluate_active_health(false, 60, 3600, 2, None, false, 0, 1_000),
            ActiveHealthDue::Disabled
        );
        assert_eq!(
            evaluate_active_health(true, 60, 0, 2, None, false, 0, 1_000),
            ActiveHealthDue::Disabled
        );
        assert_eq!(
            evaluate_active_health(true, 60, 3600, 0, None, false, 0, 1_000),
            ActiveHealthDue::Disabled
        );
        assert_eq!(
            evaluate_active_health(true, 60, 3600, 2, Some(1_000), true, 0, 2_000),
            ActiveHealthDue::ProbeInFlight
        );
        // Limit is reported before not-due once the window budget is spent.
        assert_eq!(
            evaluate_active_health(true, 600, 3600, 1, Some(1_000), false, 1, 1_100),
            ActiveHealthDue::LimitExhausted {
                next_window_at: 3_600
            }
        );
        assert_eq!(
            evaluate_active_health(true, 60, 3600, 2, Some(1_000), false, 0, 1_030),
            ActiveHealthDue::NotDue { next_due_at: 1_060 }
        );
        assert_eq!(
            evaluate_active_health(true, 60, 3600, 2, Some(1_000), false, 0, 1_060),
            ActiveHealthDue::Due
        );
        assert_eq!(
            evaluate_active_health(true, 60, 3600, 2, None, false, 0, 1_060),
            ActiveHealthDue::Due
        );
    }

    #[test]
    fn persistent_fault_reason_follows_breaker_open() {
        let candidate = RouteCandidate {
            provider: ProviderKind::OpenAi,
            account_id: "acct-a".into(),
            model: "gpt".into(),
            model_version: "v1".into(),
            effort: None,
            route_class: RouteClass::Official,
            experimental_opted_in: false,
            external: false,
            consented: true,
            manual_selected: false,
            supports_tools: true,
            supports_structured: true,
            context_tokens: 1_000,
            quality_tier: 1,
            subscription: false,
            available: true,
            breaker_open: true,
            persistent_fault: true,
            quota: QuotaState::unknown(),
            cost_micros: 0,
            fallback_billed: false,
            disclosure_refused: false,
        };
        let decision = evaluate_routes(&[candidate], &RouteRequirements::default());
        assert!(decision.selected.is_none());
        assert_eq!(
            decision.evaluations[0].reasons,
            vec!["breaker_open".to_string(), "persistent_fault".to_string()]
        );
    }

    #[test]
    fn dst_window_boundaries_use_local_midnight_not_fixed_seconds() {
        // Europe/Berlin spring-forward 2026-03-29: 04:00 local is 02:00Z and
        // the next local midnight is 22:00Z (20 hours later, not 24).
        assert_eq!(
            next_window_reset(ResetWindow::Daily, 1_774_749_600, "Europe/Berlin").unwrap(),
            1_774_821_600
        );
        // Europe/Berlin fall-back 2026-10-25: the local day is 25 hours long.
        assert_eq!(
            next_window_reset(ResetWindow::Daily, 1_792_879_200, "Europe/Berlin").unwrap(),
            1_792_969_200
        );
        // Weekly resets on Monday 00:00 local; monthly on the first at 00:00.
        assert_eq!(
            next_window_reset(ResetWindow::Weekly, 1_797_418_800, "Europe/Berlin").unwrap(),
            1_797_807_600
        );
        assert_eq!(
            next_window_reset(ResetWindow::Monthly, 1_797_573_600, "Europe/Berlin").unwrap(),
            1_798_758_000
        );
    }

    #[test]
    fn dst_gap_and_fold_choices_and_invalid_zone_fail_closed() {
        let tz = TimeZone::get("Europe/Berlin").unwrap();
        // Gap: 2026-03-29 02:30 does not exist; the pre-transition offset
        // shifts it forward by the gap duration to 03:30 CEST = 01:30Z.
        let gap_date = Date::new(2026, 3, 29).unwrap();
        assert_eq!(
            resolve_local_boundary(&tz, gap_date, 2, 30).unwrap(),
            1_774_747_800
        );
        // Fold: 2026-10-25 02:30 occurs twice; the earlier offset (+2)
        // resolves to 00:30Z.
        let fold_date = Date::new(2026, 10, 25).unwrap();
        assert_eq!(
            resolve_local_boundary(&tz, fold_date, 2, 30).unwrap(),
            1_792_888_200
        );
        // Midnight gap in America/Santiago shifts to the first valid instant
        // after the gap, 01:00 local = 04:00Z.
        assert_eq!(
            next_window_reset(ResetWindow::Daily, 1_788_663_600, "America/Santiago").unwrap(),
            1_788_667_200
        );
        assert_eq!(
            next_window_reset(ResetWindow::Daily, 1_774_742_400, "Mars/Olympus"),
            Err("health_zone")
        );
        assert_eq!(
            next_window_reset(ResetWindow::Daily, 1_774_742_400, ""),
            Err("health_zone")
        );
    }
}
