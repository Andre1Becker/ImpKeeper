//! WP11 adaptive routing contract (beta D9 rule baseline, beta D10 empirical
//! ranking, uncertainty, escalation and matched comparison, beta D11 per-task
//! advisory recommendation, adaptive routing contract 3, ADR 0208/0210/0211):
//! record shapes and fail-closed validation of the route recommendation, the
//! empirical evidence report, the Q99 escalation and effort decision, the
//! per-class matched strategy comparison and the per-task advisory
//! recommendation. No provider, network, storage or history write access.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ADAPTIVE_ROUTING_CONTRACT_VERSION;
use crate::performance_registry::{
    CalibrationStatus, DEVELOPING_EVIDENCE_SAMPLES, EvidenceClass,
    MIN_PERFORMANCE_EVIDENCE_SAMPLES, wilson_interval_percent,
};
use crate::quota::{FIXED_EXCLUSION_REASONS, RouteMode, ThresholdStage};

/// Version of the deterministic rule baseline emitted by the adaptive router.
pub const RULE_BASELINE_VERSION: u32 = 1;
/// Version of empirical ranking, evidence thresholds, uncertainty handling and
/// the strategy gate.
pub const EMPIRICAL_SCORING_VERSION: u32 = 1;
/// Version of the Q99 escalation and effort-reduction decision policy.
pub const ESCALATION_POLICY_VERSION: u32 = 1;
/// Version of the per-class matched strategy comparison.
pub const MATCHED_COMPARISON_VERSION: u32 = 1;
/// Version of the per-task advisory recommendation record and preview.
pub const RECOMMENDATION_VERSION: u32 = 1;
/// Most candidate routes (ranked plus excluded) one recommendation covers.
pub const MAX_ADAPTIVE_ROUTES: usize = 64;
/// Most matched tasks one strategy comparison covers.
pub const MAX_MATCHED_TASKS: usize = 256;
/// Non-cold-start matched tasks required before a strategy verdict is issued.
pub const MIN_MATCHED_COMPARISON_TASKS: u64 = 5;
/// Fixed validation label of the adaptive routing record.
pub const ADAPTIVE_ROUTING_RECORD_LABEL: &str = "adaptive_routing_record";
/// Fixed validation label of the empirical evidence report.
pub const ADAPTIVE_EMPIRICAL_REPORT_LABEL: &str = "adaptive_empirical_report";
/// Fixed validation label of the escalation and effort decision record.
pub const ADAPTIVE_ESCALATION_DECISION_LABEL: &str = "adaptive_escalation_decision";
/// Fixed validation label of the matched strategy comparison record.
pub const ADAPTIVE_MATCHED_COMPARISON_LABEL: &str = "adaptive_matched_comparison";
/// Fixed validation label of the per-task advisory recommendation record.
pub const ADAPTIVE_TASK_RECOMMENDATION_LABEL: &str = "adaptive_task_recommendation";
/// Placeholder workload class until a recorded Q97 class exists.
pub const UNKNOWN_WORKLOAD_CLASS: &str = "unknown";

/// Fixed effort vocabulary of the escalation decision (provider effort
/// labels); `minimal`..`extra_high` form an ordinal ladder, `adaptive` is not
/// reordered.
pub const EFFORT_LABELS: [&str; 6] = ["minimal", "low", "medium", "high", "extra_high", "adaptive"];

/// Ordinal position of an effort label on the `minimal`..`extra_high` ladder;
/// `None` for `adaptive` or an unknown label.
pub fn effort_ordinal(label: &str) -> Option<u8> {
    EFFORT_LABELS
        .iter()
        .position(|candidate| *candidate == label)
        .filter(|index| *index < 5)
        .map(|index| index as u8)
}

/// True when `label` is one of the fixed effort labels.
pub fn valid_effort_label(label: &str) -> bool {
    EFFORT_LABELS.contains(&label)
}

/// Strongest observed Q101 evidence class rank, used only for deterministic
/// reporting (never as a gate or ranking score): `unknown` < `stale` <
/// `preliminary` < `developing` < `established`.
pub fn evidence_strength(class: EvidenceClass) -> u8 {
    match class {
        EvidenceClass::Unknown => 0,
        EvidenceClass::Stale => 1,
        EvidenceClass::Preliminary => 2,
        EvidenceClass::Developing => 3,
        EvidenceClass::Established => 4,
    }
}

/// True when an evidence class may order routes (`developing`/`established`).
pub fn usable_evidence(class: EvidenceClass) -> bool {
    matches!(
        class,
        EvidenceClass::Developing | EvidenceClass::Established
    )
}

/// Basis label of a ranking result (Round 24 Q292). Version 1 emits only
/// `rule_based`; `history_based` and `mixed` are reserved for D10.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingBasis {
    RuleBased,
    HistoryBased,
    Mixed,
}

impl RoutingBasis {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RuleBased => "rule_based",
            Self::HistoryBased => "history_based",
            Self::Mixed => "mixed",
        }
    }
}

impl fmt::Display for RoutingBasis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Q26 capacity order of a route: subscription, validated local, paid API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapacityOrder {
    Subscription,
    Local,
    PaidApi,
}

impl CapacityOrder {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Subscription => "subscription",
            Self::Local => "local",
            Self::PaidApi => "paid_api",
        }
    }

    pub fn tier(self) -> u8 {
        match self {
            Self::Subscription => 0,
            Self::Local => 1,
            Self::PaidApi => 2,
        }
    }
}

impl fmt::Display for CapacityOrder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Outcome of one ranking call: a recommended route or a safe no-candidate
/// result (never a default route).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RankingOutcome {
    Recommended,
    NoCandidate,
}

impl RankingOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recommended => "recommended",
            Self::NoCandidate => "no_candidate",
        }
    }
}

impl fmt::Display for RankingOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One eligible route in rank order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RankedRoute {
    pub rank: u32,
    pub provider: String,
    pub account_id: String,
    pub model: String,
    pub model_version: String,
    pub effort: Option<String>,
    pub route_class: String,
    pub quality_tier: u8,
    pub cost_micros: u64,
    pub subscription: bool,
    pub external: bool,
    pub capacity_order: CapacityOrder,
    pub quota_stage: ThresholdStage,
    pub context_tokens: u64,
}

/// One excluded route with its WP06 fixed exclusion reasons. `route_class`
/// is part of the route identity (adaptive routing contract 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExcludedRoute {
    pub provider: String,
    pub account_id: String,
    pub model: String,
    pub model_version: String,
    pub effort: Option<String>,
    pub route_class: String,
    pub reasons: Vec<String>,
}

/// Deterministic rule-baseline and empirical explanation over the WP06
/// eligibility result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdaptiveRouteRecommendation {
    pub contract_version: u32,
    pub rule_baseline_version: u32,
    pub empirical_version: u32,
    pub workload_class: String,
    pub basis: RoutingBasis,
    pub evidence_class: EvidenceClass,
    pub route_mode: RouteMode,
    pub outcome: RankingOutcome,
    pub recommended: Option<RankedRoute>,
    pub ranked: Vec<RankedRoute>,
    pub excluded: Vec<ExcludedRoute>,
}

/// Q101 strategy outcome of one empirical ranking report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmpiricalStrategyKind {
    Applied,
    FallbackDisabled,
    FallbackSparse,
    FallbackStale,
    FallbackNoHistory,
}

impl EmpiricalStrategyKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::FallbackDisabled => "fallback_disabled",
            Self::FallbackSparse => "fallback_sparse",
            Self::FallbackStale => "fallback_stale",
            Self::FallbackNoHistory => "fallback_no_history",
        }
    }
}

impl fmt::Display for EmpiricalStrategyKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Evidence of one eligible route in the empirical report. The route identity
/// is the six-field WP06/D9 identity `(provider, account_id, model,
/// model_version, effort, route_class)` plus the request `route_mode`, so two
/// eligible routes of one provider/model/effort/mode that differ only by
/// account, model version or route class stay distinct entries. Unknown values
/// are `null` (`None`) and never `0`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmpiricalRouteEvidence {
    pub provider: String,
    pub account_id: String,
    pub model: String,
    pub model_version: String,
    pub effort: Option<String>,
    pub route_class: String,
    pub route_mode: String,
    pub template_version: Option<String>,
    pub samples: u64,
    pub successes: u64,
    pub failures: u64,
    pub cancelled: u64,
    pub retries: u64,
    pub success_rate_percent: Option<u64>,
    pub success_rate_lower_percent: Option<u64>,
    pub success_rate_upper_percent: Option<u64>,
    pub calibration: CalibrationStatus,
    pub evidence_class: EvidenceClass,
    pub used: bool,
}

/// Read-only evidence report of one empirical ranking call over the eligible
/// routes of one workload class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmpiricalRankingReport {
    pub contract_version: u32,
    pub empirical_version: u32,
    pub workload_class: String,
    pub captured_at: i64,
    pub strategy_enabled: bool,
    pub strategy: EmpiricalStrategyKind,
    pub evidence_class: EvidenceClass,
    pub routes: Vec<EmpiricalRouteEvidence>,
}

/// Phase class of one escalation decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseClass {
    Routine,
    Standard,
    Complex,
}

impl PhaseClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Routine => "routine",
            Self::Standard => "standard",
            Self::Complex => "complex",
        }
    }
}

impl fmt::Display for PhaseClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Q99 escalation trigger in its fixed order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EscalationTrigger {
    Complexity,
    FailedCheck,
    MissingCapability,
}

impl EscalationTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complexity => "complexity",
            Self::FailedCheck => "failed_check",
            Self::MissingCapability => "missing_capability",
        }
    }
}

impl fmt::Display for EscalationTrigger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Q99 escalation action derived from the triggers and the phase class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EscalationAction {
    ReduceEffort,
    Keep,
    Escalate,
}

impl EscalationAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReduceEffort => "reduce_effort",
            Self::Keep => "keep",
            Self::Escalate => "escalate",
        }
    }
}

impl fmt::Display for EscalationAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Handover continuity risk of an escalation decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContinuityRisk {
    Low,
    Medium,
    High,
}

impl ContinuityRisk {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

impl fmt::Display for ContinuityRisk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Q99 escalation and effort-reduction decision record (library level only;
/// no provider request is sent by a decision or preview).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EscalationEffortDecision {
    pub contract_version: u32,
    pub escalation_policy_version: u32,
    pub phase_class: PhaseClass,
    pub triggers: Vec<EscalationTrigger>,
    pub action: EscalationAction,
    pub current_effort: Option<String>,
    pub next_effort: Option<String>,
    pub effort_changed: bool,
    pub basis: RoutingBasis,
    pub pinned: bool,
    pub pin_preserved: bool,
    pub handover_required: bool,
    pub handover_cost_charged: bool,
    pub continuity_risk: ContinuityRisk,
}

/// Verdict of one per-class matched strategy comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrategyVerdict {
    EmpiricalBetter,
    RulesBetter,
    Tie,
    Insufficient,
}

impl StrategyVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EmpiricalBetter => "empirical_better",
            Self::RulesBetter => "rules_better",
            Self::Tie => "tie",
            Self::Insufficient => "insufficient",
        }
    }
}

impl fmt::Display for StrategyVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether the empirical strategy is enabled for one workload class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmpiricalStrategyState {
    Enabled,
    DisabledLosingRules,
    RulesBaseline,
}

impl EmpiricalStrategyState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Enabled => "enabled",
            Self::DisabledLosingRules => "disabled_losing_rules",
            Self::RulesBaseline => "rules_baseline",
        }
    }
}

impl fmt::Display for EmpiricalStrategyState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Input of one matched comparison task: the same task evaluated by the rules
/// strategy and the empirical strategy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedObservation {
    pub task_id: String,
    pub workload_class: String,
    pub cold_start: bool,
    pub rules_succeeded: bool,
    pub empirical_succeeded: bool,
}

/// Per-class matched comparison of the rules and empirical strategies. No
/// cross-class aggregate exists (no universal leaderboard, Q97).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchedComparison {
    pub contract_version: u32,
    pub comparison_version: u32,
    pub workload_class: String,
    pub matched_tasks: u64,
    pub successes: u64,
    pub failures: u64,
    pub divergences: u64,
    pub cold_starts: u64,
    pub rules_successes: u64,
    pub empirical_successes: u64,
    pub rules_success_percent: Option<u64>,
    pub empirical_success_percent: Option<u64>,
    pub evidence_class: EvidenceClass,
    pub verdict: StrategyVerdict,
    pub empirical_strategy: EmpiricalStrategyState,
}

/// Fixed short reason vocabulary of the per-task advisory recommendation
/// (Round 24 Q291). Derived from the ranking; never free text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationReason {
    PinnedRoute,
    HistoryEvidence,
    RuleAutomaticPreference,
    RuleQualityFit,
    RuleLowerCost,
}

impl RecommendationReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PinnedRoute => "pinned_route",
            Self::HistoryEvidence => "history_evidence",
            Self::RuleAutomaticPreference => "rule_automatic_preference",
            Self::RuleQualityFit => "rule_quality_fit",
            Self::RuleLowerCost => "rule_lower_cost",
        }
    }
}

impl fmt::Display for RecommendationReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which selection wins for a composed task (Round 24 Q293): the advisory
/// recommendation, an explicit manual selection, the pinned route or none for
/// a no-candidate result. A manual selection always wins and never bypasses a
/// hard WP06 exclusion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectionSource {
    Recommendation,
    ManualSelection,
    Pinned,
    None,
}

impl SelectionSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recommendation => "recommendation",
            Self::ManualSelection => "manual_selection",
            Self::Pinned => "pinned",
            Self::None => "none",
        }
    }
}

impl fmt::Display for SelectionSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Effort rationale of the recommended pick: the route's configured effort
/// label, or `effort_unknown` when the route carries no effort.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffortRationale {
    ConfiguredRouteEffort,
    EffortUnknown,
}

impl EffortRationale {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConfiguredRouteEffort => "configured_route_effort",
            Self::EffortUnknown => "effort_unknown",
        }
    }
}

impl fmt::Display for EffortRationale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The single advisory recommended model plus effort (Round 24 Q291).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdvisoryPick {
    pub provider: String,
    pub account_id: String,
    pub model: String,
    pub model_version: String,
    pub effort: Option<String>,
    pub route_class: String,
    pub reason: RecommendationReason,
    pub effort_rationale: EffortRationale,
}

/// Echo of an explicit manual selection supplied to the preview (Round 24
/// Q293): it wins over the advisory pick but must name an eligible route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManualSelectionRecord {
    pub provider: String,
    pub model: String,
    pub effort: Option<String>,
}

/// One ranked alternate beyond the recommended pick (ranking ranks 2..n),
/// expandable in the composer with its identity, quality, cost and quota
/// stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdvisoryAlternate {
    pub rank: u32,
    pub provider: String,
    pub account_id: String,
    pub model: String,
    pub model_version: String,
    pub effort: Option<String>,
    pub route_class: String,
    pub quality_tier: u8,
    pub cost_micros: u64,
    pub quota_stage: ThresholdStage,
}

/// Per-task advisory recommendation for one composed task (beta D11, Round 24
/// Q291–Q294, adaptive routing contract 3). Advisory only: no provider
/// request, task start, grant use, spend or state write is caused by producing
/// or previewing a record; `manual_selection_wins` is always true and a manual
/// selection always wins over the advisory pick. No numeric score or star
/// rating field exists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskAdvisoryRecommendation {
    pub contract_version: u32,
    pub recommendation_version: u32,
    pub task_id: String,
    pub workload_class: String,
    pub basis: RoutingBasis,
    pub evidence_class: EvidenceClass,
    pub route_mode: RouteMode,
    pub outcome: RankingOutcome,
    pub selection_source: SelectionSource,
    pub manual_selection_wins: bool,
    pub recommended: Option<AdvisoryPick>,
    pub manual_selection: Option<ManualSelectionRecord>,
    pub alternates: Vec<AdvisoryAlternate>,
    pub excluded: Vec<ExcludedRoute>,
    pub estimated_cost_micros: Option<u64>,
    pub estimated_tokens: Option<u64>,
    pub estimate_evidence_class: EvidenceClass,
}

/// Short reason derived deterministically from the route mode and basis: a
/// pinned mode names the pin, a usable history basis names evidence, and the
/// rule baseline names the mode rule. Manual selections do not change the
/// advisory reason.
pub fn expected_recommendation_reason(
    route_mode: RouteMode,
    basis: RoutingBasis,
) -> RecommendationReason {
    if route_mode == RouteMode::Pinned {
        return RecommendationReason::PinnedRoute;
    }
    if matches!(basis, RoutingBasis::HistoryBased | RoutingBasis::Mixed) {
        return RecommendationReason::HistoryEvidence;
    }
    match route_mode {
        RouteMode::Automatic => RecommendationReason::RuleAutomaticPreference,
        RouteMode::Quality
        | RouteMode::Balanced
        | RouteMode::SubscriptionFirst
        | RouteMode::LocalFirst => RecommendationReason::RuleQualityFit,
        RouteMode::Economy | RouteMode::Manual => RecommendationReason::RuleLowerCost,
        RouteMode::Pinned => RecommendationReason::PinnedRoute,
    }
}

/// Effort rationale derived from whether the pick carries an effort label.
pub fn expected_effort_rationale(effort: Option<&str>) -> EffortRationale {
    if effort.is_some() {
        EffortRationale::ConfiguredRouteEffort
    } else {
        EffortRationale::EffortUnknown
    }
}

/// True when `value` is a bounded route token: 1..=`max_chars` characters
/// from `[A-Za-z0-9_.:-]`, aligned with the WP06 route token rule.
pub fn is_adaptive_token(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

/// True when `value` is a bounded workload class token.
pub fn valid_workload_class(value: &str) -> bool {
    is_adaptive_token(value, 128)
}

fn valid_route_class(value: &str) -> bool {
    matches!(value, "official" | "experimental")
}

fn valid_identity(
    provider: &str,
    account_id: &str,
    model: &str,
    model_version: &str,
    effort: Option<&str>,
) -> bool {
    is_adaptive_token(provider, 64)
        && is_adaptive_token(account_id, 128)
        && is_adaptive_token(model, 128)
        && is_adaptive_token(model_version, 64)
        && effort.is_none_or(|effort| is_adaptive_token(effort, 64))
}

type Identity<'a> = (&'a str, &'a str, &'a str, &'a str, &'a str, &'a str);

fn ranked_identity(route: &RankedRoute) -> Identity<'_> {
    (
        route.provider.as_str(),
        route.account_id.as_str(),
        route.model.as_str(),
        route.model_version.as_str(),
        route.effort.as_deref().unwrap_or(""),
        route.route_class.as_str(),
    )
}

fn excluded_identity(route: &ExcludedRoute) -> Identity<'_> {
    (
        route.provider.as_str(),
        route.account_id.as_str(),
        route.model.as_str(),
        route.model_version.as_str(),
        route.effort.as_deref().unwrap_or(""),
        route.route_class.as_str(),
    )
}

fn alternate_identity(route: &AdvisoryAlternate) -> Identity<'_> {
    (
        route.provider.as_str(),
        route.account_id.as_str(),
        route.model.as_str(),
        route.model_version.as_str(),
        route.effort.as_deref().unwrap_or(""),
        route.route_class.as_str(),
    )
}

type EvidenceIdentity<'a> = (
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
);

fn evidence_identity(entry: &EmpiricalRouteEvidence) -> EvidenceIdentity<'_> {
    (
        entry.provider.as_str(),
        entry.account_id.as_str(),
        entry.model.as_str(),
        entry.model_version.as_str(),
        entry.effort.as_deref().unwrap_or(""),
        entry.route_class.as_str(),
        entry.route_mode.as_str(),
    )
}

fn valid_reasons(reasons: &[String]) -> bool {
    if reasons.is_empty() {
        return false;
    }
    let mut previous: Option<usize> = None;
    for reason in reasons {
        let Some(index) = FIXED_EXCLUSION_REASONS
            .iter()
            .position(|label| label == reason)
        else {
            return false;
        };
        if previous.is_some_and(|previous| index <= previous) {
            return false;
        }
        previous = Some(index);
    }
    true
}

impl AdaptiveRouteRecommendation {
    /// Fail-closed shape and invariant validation under the fixed label
    /// `adaptive_routing_record`. Unknown keys, wrong versions, an
    /// outcome/rank/reason inconsistency or more than `MAX_ADAPTIVE_ROUTES`
    /// entries per list are refused.
    pub fn validate(&self) -> Result<(), &'static str> {
        let invalid = || ADAPTIVE_ROUTING_RECORD_LABEL;
        if self.contract_version != ADAPTIVE_ROUTING_CONTRACT_VERSION
            || self.rule_baseline_version != RULE_BASELINE_VERSION
            || self.empirical_version != EMPIRICAL_SCORING_VERSION
            || !valid_workload_class(&self.workload_class)
            || self.ranked.len() > MAX_ADAPTIVE_ROUTES
            || self.excluded.len() > MAX_ADAPTIVE_ROUTES
        {
            return Err(invalid());
        }
        let mut seen_ranked: Vec<Identity<'_>> = Vec::new();
        for (index, route) in self.ranked.iter().enumerate() {
            if route.rank != index as u32 + 1
                || !valid_identity(
                    &route.provider,
                    &route.account_id,
                    &route.model,
                    &route.model_version,
                    route.effort.as_deref(),
                )
                || !valid_route_class(&route.route_class)
            {
                return Err(invalid());
            }
            let identity = ranked_identity(route);
            if seen_ranked.contains(&identity) {
                return Err(invalid());
            }
            seen_ranked.push(identity);
        }
        match self.outcome {
            RankingOutcome::Recommended => {
                if self.ranked.is_empty() || self.recommended.as_ref() != self.ranked.first() {
                    return Err(invalid());
                }
                if matches!(self.basis, RoutingBasis::HistoryBased | RoutingBasis::Mixed)
                    && !usable_evidence(self.evidence_class)
                {
                    return Err(invalid());
                }
            }
            RankingOutcome::NoCandidate => {
                if self.recommended.is_some()
                    || !self.ranked.is_empty()
                    || self.basis != RoutingBasis::RuleBased
                    || self.evidence_class != EvidenceClass::Unknown
                {
                    return Err(invalid());
                }
            }
        }
        let mut previous_excluded: Option<Identity<'_>> = None;
        for route in &self.excluded {
            if !valid_identity(
                &route.provider,
                &route.account_id,
                &route.model,
                &route.model_version,
                route.effort.as_deref(),
            ) || !valid_route_class(&route.route_class)
                || !valid_reasons(&route.reasons)
            {
                return Err(invalid());
            }
            let identity = excluded_identity(route);
            if previous_excluded.is_some_and(|previous| previous >= identity)
                || self
                    .ranked
                    .iter()
                    .any(|ranked| ranked_identity(ranked) == identity)
            {
                return Err(invalid());
            }
            previous_excluded = Some(identity);
        }
        Ok(())
    }

    /// Serializes the record as one compact JSON line after validation.
    pub fn to_json_line(&self) -> Result<String, &'static str> {
        self.validate()?;
        serde_json::to_string(self).map_err(|_| ADAPTIVE_ROUTING_RECORD_LABEL)
    }

    /// Parses and validates one JSON record fail-closed: malformed JSON,
    /// unknown or missing keys and invalid invariants all return the fixed
    /// label `adaptive_routing_record`.
    pub fn parse_json(text: &str) -> Result<Self, &'static str> {
        let record: Self = serde_json::from_str(text).map_err(|_| ADAPTIVE_ROUTING_RECORD_LABEL)?;
        record.validate()?;
        Ok(record)
    }
}

/// Resulting effort label of one escalation action: one step up on `escalate`,
/// one step down on `reduce_effort`, unchanged on `keep`, at a ceiling or
/// floor, for `adaptive` and for an absent effort.
pub fn next_effort_label(current: Option<&str>, action: EscalationAction) -> Option<String> {
    let current = current?;
    let Some(ordinal) = effort_ordinal(current) else {
        return Some(current.to_string());
    };
    let next = match action {
        EscalationAction::Escalate => (ordinal + 1).min(4),
        EscalationAction::ReduceEffort => ordinal.saturating_sub(1),
        EscalationAction::Keep => ordinal,
    };
    Some(EFFORT_LABELS[next as usize].to_string())
}

/// Continuity risk derived from the handover requirement and the triggers.
pub fn expected_continuity_risk(
    handover_required: bool,
    triggers: &[EscalationTrigger],
) -> ContinuityRisk {
    let failed_check = triggers.contains(&EscalationTrigger::FailedCheck);
    if handover_required && failed_check {
        ContinuityRisk::High
    } else if handover_required || failed_check {
        ContinuityRisk::Medium
    } else {
        ContinuityRisk::Low
    }
}

fn valid_route_mode_label(value: &str) -> bool {
    matches!(
        value,
        "automatic"
            | "quality"
            | "balanced"
            | "economy"
            | "subscription_first"
            | "local_first"
            | "manual"
            | "pinned"
    )
}

fn validate_evidence_entry(entry: &EmpiricalRouteEvidence) -> Result<(), &'static str> {
    let invalid = || ADAPTIVE_EMPIRICAL_REPORT_LABEL;
    if !is_adaptive_token(&entry.provider, 64)
        || !is_adaptive_token(&entry.account_id, 128)
        || !is_adaptive_token(&entry.model, 128)
        || !is_adaptive_token(&entry.model_version, 64)
        || !entry
            .effort
            .as_deref()
            .is_none_or(|effort| is_adaptive_token(effort, 64))
        || !valid_route_class(&entry.route_class)
        || !entry
            .template_version
            .as_deref()
            .is_none_or(|version| is_adaptive_token(version, 128))
        || !valid_route_mode_label(&entry.route_mode)
    {
        return Err(invalid());
    }
    let total = entry
        .successes
        .checked_add(entry.failures)
        .and_then(|sum| sum.checked_add(entry.cancelled))
        .ok_or_else(invalid)?;
    if total != entry.samples || entry.successes > entry.samples {
        return Err(invalid());
    }
    if entry.samples == 0 {
        if entry.success_rate_percent.is_some()
            || entry.success_rate_lower_percent.is_some()
            || entry.success_rate_upper_percent.is_some()
            || entry.calibration != CalibrationStatus::Unknown
            || entry.evidence_class != EvidenceClass::Unknown
            || entry.used
        {
            return Err(invalid());
        }
        return Ok(());
    }
    let rate = u64::try_from((u128::from(entry.successes) * 100) / u128::from(entry.samples))
        .map_err(|_| invalid())?;
    let (lower, upper) =
        wilson_interval_percent(entry.successes, entry.samples).ok_or_else(invalid)?;
    if entry.success_rate_percent != Some(rate)
        || entry.success_rate_lower_percent != Some(lower)
        || entry.success_rate_upper_percent != Some(upper)
        || lower > rate
        || rate > upper
    {
        return Err(invalid());
    }
    let class_ok = match entry.evidence_class {
        EvidenceClass::Unknown => false,
        EvidenceClass::Stale => true,
        EvidenceClass::Preliminary => entry.samples < MIN_PERFORMANCE_EVIDENCE_SAMPLES,
        EvidenceClass::Developing => {
            (MIN_PERFORMANCE_EVIDENCE_SAMPLES..DEVELOPING_EVIDENCE_SAMPLES).contains(&entry.samples)
        }
        EvidenceClass::Established => entry.samples >= DEVELOPING_EVIDENCE_SAMPLES,
    };
    if !class_ok {
        return Err(invalid());
    }
    Ok(())
}

impl EmpiricalRankingReport {
    /// Fail-closed validation under the fixed label `adaptive_empirical_report`.
    /// Unknown keys, wrong versions, unordered or duplicate route identities
    /// (the six-field WP06/D9 identity plus `route_mode`), count/rate/bound
    /// inconsistencies, `null` replaced by `0`, impossible evidence classes or
    /// a mislabelled strategy are refused.
    pub fn validate(&self) -> Result<(), &'static str> {
        let invalid = || ADAPTIVE_EMPIRICAL_REPORT_LABEL;
        if self.contract_version != ADAPTIVE_ROUTING_CONTRACT_VERSION
            || self.empirical_version != EMPIRICAL_SCORING_VERSION
            || !valid_workload_class(&self.workload_class)
            || self.captured_at < 0
            || self.routes.len() > MAX_ADAPTIVE_ROUTES
        {
            return Err(invalid());
        }
        let mut previous: Option<EvidenceIdentity<'_>> = None;
        for entry in &self.routes {
            validate_evidence_entry(entry)?;
            let identity = evidence_identity(entry);
            if previous.as_ref().is_some_and(|last| *last >= identity) {
                return Err(invalid());
            }
            previous = Some(identity);
            if entry.used != (usable_evidence(entry.evidence_class) && self.strategy_enabled) {
                return Err(invalid());
            }
        }
        let any_usable = self
            .routes
            .iter()
            .any(|entry| usable_evidence(entry.evidence_class));
        let any_preliminary = self
            .routes
            .iter()
            .any(|entry| entry.evidence_class == EvidenceClass::Preliminary);
        let any_stale = self
            .routes
            .iter()
            .any(|entry| entry.evidence_class == EvidenceClass::Stale);
        let expected_strategy = if any_usable {
            if self.strategy_enabled {
                EmpiricalStrategyKind::Applied
            } else {
                EmpiricalStrategyKind::FallbackDisabled
            }
        } else if any_preliminary {
            EmpiricalStrategyKind::FallbackSparse
        } else if any_stale {
            EmpiricalStrategyKind::FallbackStale
        } else {
            EmpiricalStrategyKind::FallbackNoHistory
        };
        if self.strategy != expected_strategy {
            return Err(invalid());
        }
        if self.strategy == EmpiricalStrategyKind::Applied
            && !self.routes.iter().any(|entry| entry.used)
        {
            return Err(invalid());
        }
        let strongest = self
            .routes
            .iter()
            .map(|entry| entry.evidence_class)
            .max_by_key(|class| evidence_strength(*class))
            .unwrap_or(EvidenceClass::Unknown);
        if self.evidence_class != strongest {
            return Err(invalid());
        }
        Ok(())
    }

    /// Serializes the report as one compact JSON line after validation.
    pub fn to_json_line(&self) -> Result<String, &'static str> {
        self.validate()?;
        serde_json::to_string(self).map_err(|_| ADAPTIVE_EMPIRICAL_REPORT_LABEL)
    }

    /// Parses and validates one report fail-closed.
    pub fn parse_json(text: &str) -> Result<Self, &'static str> {
        let report: Self =
            serde_json::from_str(text).map_err(|_| ADAPTIVE_EMPIRICAL_REPORT_LABEL)?;
        report.validate()?;
        Ok(report)
    }
}

impl EscalationEffortDecision {
    /// Fail-closed validation under the fixed label
    /// `adaptive_escalation_decision`: unknown keys, wrong versions, unordered
    /// or duplicate triggers, a refused pin preservation, a missing handover
    /// charge or an inconsistent action/effort step/continuity risk are refused.
    pub fn validate(&self) -> Result<(), &'static str> {
        let invalid = || ADAPTIVE_ESCALATION_DECISION_LABEL;
        if self.contract_version != ADAPTIVE_ROUTING_CONTRACT_VERSION
            || self.escalation_policy_version != ESCALATION_POLICY_VERSION
            || self.basis != RoutingBasis::RuleBased
            || !self.pin_preserved
        {
            return Err(invalid());
        }
        if self.triggers.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(invalid());
        }
        let expected_action = if !self.triggers.is_empty() {
            EscalationAction::Escalate
        } else if self.phase_class == PhaseClass::Routine {
            EscalationAction::ReduceEffort
        } else {
            EscalationAction::Keep
        };
        if self.action != expected_action {
            return Err(invalid());
        }
        if self
            .current_effort
            .as_deref()
            .is_some_and(|label| !valid_effort_label(label))
            || self
                .next_effort
                .as_deref()
                .is_some_and(|label| !valid_effort_label(label))
        {
            return Err(invalid());
        }
        if self.next_effort != next_effort_label(self.current_effort.as_deref(), self.action) {
            return Err(invalid());
        }
        if self.effort_changed != (self.next_effort != self.current_effort) {
            return Err(invalid());
        }
        if self.handover_cost_charged != self.handover_required {
            return Err(invalid());
        }
        if self.continuity_risk != expected_continuity_risk(self.handover_required, &self.triggers)
        {
            return Err(invalid());
        }
        Ok(())
    }

    /// Serializes the decision as one compact JSON line after validation.
    pub fn to_json_line(&self) -> Result<String, &'static str> {
        self.validate()?;
        serde_json::to_string(self).map_err(|_| ADAPTIVE_ESCALATION_DECISION_LABEL)
    }

    /// Parses and validates one decision fail-closed.
    pub fn parse_json(text: &str) -> Result<Self, &'static str> {
        let decision: Self =
            serde_json::from_str(text).map_err(|_| ADAPTIVE_ESCALATION_DECISION_LABEL)?;
        decision.validate()?;
        Ok(decision)
    }
}

impl MatchedComparison {
    /// Fail-closed validation under the fixed label
    /// `adaptive_matched_comparison`: unknown keys, wrong versions, count and
    /// percentage inconsistencies, a mislabelled verdict or strategy state and
    /// more than `MAX_MATCHED_TASKS` tasks are refused.
    pub fn validate(&self) -> Result<(), &'static str> {
        let invalid = || ADAPTIVE_MATCHED_COMPARISON_LABEL;
        if self.contract_version != ADAPTIVE_ROUTING_CONTRACT_VERSION
            || self.comparison_version != MATCHED_COMPARISON_VERSION
            || !valid_workload_class(&self.workload_class)
            || self.matched_tasks > MAX_MATCHED_TASKS as u64
        {
            return Err(invalid());
        }
        let total = self
            .successes
            .checked_add(self.failures)
            .and_then(|sum| sum.checked_add(self.divergences))
            .and_then(|sum| sum.checked_add(self.cold_starts))
            .ok_or_else(invalid)?;
        if total != self.matched_tasks {
            return Err(invalid());
        }
        let solved = 2u64
            .checked_mul(self.successes)
            .and_then(|twice| twice.checked_add(self.divergences))
            .ok_or_else(invalid)?;
        let counted = self
            .rules_successes
            .checked_add(self.empirical_successes)
            .ok_or_else(invalid)?;
        // Cold starts agree, so each successful cold start adds 2 to the
        // combined success count without adding to successes/divergences.
        let extra = counted.checked_sub(solved).ok_or_else(invalid)?;
        if extra % 2 != 0
            || extra / 2 > self.cold_starts
            || self.rules_successes > self.matched_tasks
            || self.empirical_successes > self.matched_tasks
        {
            return Err(invalid());
        }
        let percent = |count: u64| -> Result<Option<u64>, &'static str> {
            if self.matched_tasks == 0 {
                Ok(None)
            } else {
                Ok(Some(
                    u64::try_from((u128::from(count) * 100) / u128::from(self.matched_tasks))
                        .map_err(|_| invalid())?,
                ))
            }
        };
        if self.rules_success_percent != percent(self.rules_successes)?
            || self.empirical_success_percent != percent(self.empirical_successes)?
        {
            return Err(invalid());
        }
        let non_cold = self.matched_tasks - self.cold_starts;
        let verdict = if non_cold < MIN_MATCHED_COMPARISON_TASKS {
            StrategyVerdict::Insufficient
        } else if self.empirical_successes > self.rules_successes {
            StrategyVerdict::EmpiricalBetter
        } else if self.empirical_successes < self.rules_successes {
            StrategyVerdict::RulesBetter
        } else {
            StrategyVerdict::Tie
        };
        if self.verdict != verdict {
            return Err(invalid());
        }
        let strategy = match verdict {
            StrategyVerdict::EmpiricalBetter => EmpiricalStrategyState::Enabled,
            StrategyVerdict::RulesBetter => EmpiricalStrategyState::DisabledLosingRules,
            StrategyVerdict::Tie | StrategyVerdict::Insufficient => {
                EmpiricalStrategyState::RulesBaseline
            }
        };
        if self.empirical_strategy != strategy {
            return Err(invalid());
        }
        Ok(())
    }

    /// Serializes the comparison as one compact JSON line after validation.
    pub fn to_json_line(&self) -> Result<String, &'static str> {
        self.validate()?;
        serde_json::to_string(self).map_err(|_| ADAPTIVE_MATCHED_COMPARISON_LABEL)
    }

    /// Parses and validates one comparison fail-closed.
    pub fn parse_json(text: &str) -> Result<Self, &'static str> {
        let comparison: Self =
            serde_json::from_str(text).map_err(|_| ADAPTIVE_MATCHED_COMPARISON_LABEL)?;
        comparison.validate()?;
        Ok(comparison)
    }
}

impl TaskAdvisoryRecommendation {
    /// Fail-closed validation under the fixed label
    /// `adaptive_task_recommendation`: unknown keys, wrong versions, a refused
    /// manual-selection win, outcome/source/reason/effort-rationale
    /// inconsistencies, alternate or excluded shape breaks and
    /// unknown-estimate breaks are refused.
    pub fn validate(&self) -> Result<(), &'static str> {
        let invalid = || ADAPTIVE_TASK_RECOMMENDATION_LABEL;
        if self.contract_version != ADAPTIVE_ROUTING_CONTRACT_VERSION
            || self.recommendation_version != RECOMMENDATION_VERSION
            || !is_adaptive_token(&self.task_id, 128)
            || !valid_workload_class(&self.workload_class)
            || !self.manual_selection_wins
            || self.alternates.len() >= MAX_ADAPTIVE_ROUTES
            || self.excluded.len() > MAX_ADAPTIVE_ROUTES
        {
            return Err(invalid());
        }
        if let Some(manual) = &self.manual_selection
            && (!is_adaptive_token(&manual.provider, 64)
                || !is_adaptive_token(&manual.model, 128)
                || !manual.effort.as_deref().is_none_or(valid_effort_label))
        {
            return Err(invalid());
        }
        if self.estimate_evidence_class == EvidenceClass::Unknown {
            if self.estimated_cost_micros.is_some() || self.estimated_tokens.is_some() {
                return Err(invalid());
            }
        } else if self.estimated_cost_micros.is_none() && self.estimated_tokens.is_none() {
            return Err(invalid());
        }
        match self.outcome {
            RankingOutcome::Recommended => {
                let Some(pick) = &self.recommended else {
                    return Err(invalid());
                };
                if matches!(self.basis, RoutingBasis::HistoryBased | RoutingBasis::Mixed)
                    && !usable_evidence(self.evidence_class)
                {
                    return Err(invalid());
                }
                let expected_source = if self.manual_selection.is_some() {
                    SelectionSource::ManualSelection
                } else if self.route_mode == RouteMode::Pinned {
                    SelectionSource::Pinned
                } else {
                    SelectionSource::Recommendation
                };
                if self.selection_source != expected_source
                    || pick
                        .effort
                        .as_deref()
                        .is_some_and(|effort| !valid_effort_label(effort))
                    || !valid_identity(
                        &pick.provider,
                        &pick.account_id,
                        &pick.model,
                        &pick.model_version,
                        pick.effort.as_deref(),
                    )
                    || !valid_route_class(&pick.route_class)
                    || pick.reason != expected_recommendation_reason(self.route_mode, self.basis)
                    || pick.effort_rationale != expected_effort_rationale(pick.effort.as_deref())
                {
                    return Err(invalid());
                }
                let pick_identity = (
                    pick.provider.as_str(),
                    pick.account_id.as_str(),
                    pick.model.as_str(),
                    pick.model_version.as_str(),
                    pick.effort.as_deref().unwrap_or(""),
                    pick.route_class.as_str(),
                );
                let mut seen_alternates: Vec<Identity<'_>> = Vec::new();
                for (index, alternate) in self.alternates.iter().enumerate() {
                    if alternate.rank != index as u32 + 2
                        || alternate
                            .effort
                            .as_deref()
                            .is_some_and(|effort| !valid_effort_label(effort))
                        || !valid_identity(
                            &alternate.provider,
                            &alternate.account_id,
                            &alternate.model,
                            &alternate.model_version,
                            alternate.effort.as_deref(),
                        )
                        || !valid_route_class(&alternate.route_class)
                    {
                        return Err(invalid());
                    }
                    let identity = alternate_identity(alternate);
                    if identity == pick_identity || seen_alternates.contains(&identity) {
                        return Err(invalid());
                    }
                    seen_alternates.push(identity);
                }
                let mut previous_excluded: Option<Identity<'_>> = None;
                for route in &self.excluded {
                    if !valid_identity(
                        &route.provider,
                        &route.account_id,
                        &route.model,
                        &route.model_version,
                        route.effort.as_deref(),
                    ) || !valid_route_class(&route.route_class)
                        || !valid_reasons(&route.reasons)
                    {
                        return Err(invalid());
                    }
                    let identity = excluded_identity(route);
                    if previous_excluded.is_some_and(|previous| previous >= identity)
                        || identity == pick_identity
                        || seen_alternates.contains(&identity)
                    {
                        return Err(invalid());
                    }
                    previous_excluded = Some(identity);
                }
            }
            RankingOutcome::NoCandidate => {
                if self.recommended.is_some()
                    || self.manual_selection.is_some()
                    || !self.alternates.is_empty()
                    || self.selection_source != SelectionSource::None
                    || self.basis != RoutingBasis::RuleBased
                    || self.evidence_class != EvidenceClass::Unknown
                {
                    return Err(invalid());
                }
                let mut previous_excluded: Option<Identity<'_>> = None;
                for route in &self.excluded {
                    if !valid_identity(
                        &route.provider,
                        &route.account_id,
                        &route.model,
                        &route.model_version,
                        route.effort.as_deref(),
                    ) || !valid_route_class(&route.route_class)
                        || !valid_reasons(&route.reasons)
                    {
                        return Err(invalid());
                    }
                    let identity = excluded_identity(route);
                    if previous_excluded.is_some_and(|previous| previous >= identity) {
                        return Err(invalid());
                    }
                    previous_excluded = Some(identity);
                }
            }
        }
        Ok(())
    }

    /// Serializes the recommendation as one compact JSON line after validation.
    pub fn to_json_line(&self) -> Result<String, &'static str> {
        self.validate()?;
        serde_json::to_string(self).map_err(|_| ADAPTIVE_TASK_RECOMMENDATION_LABEL)
    }

    /// Parses and validates one recommendation fail-closed.
    pub fn parse_json(text: &str) -> Result<Self, &'static str> {
        let recommendation: Self =
            serde_json::from_str(text).map_err(|_| ADAPTIVE_TASK_RECOMMENDATION_LABEL)?;
        recommendation.validate()?;
        Ok(recommendation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranked(rank: u32, model: &str) -> RankedRoute {
        RankedRoute {
            rank,
            provider: "openai".into(),
            account_id: "acct-a".into(),
            model: model.into(),
            model_version: "v1".into(),
            effort: Some("medium".into()),
            route_class: "official".into(),
            quality_tier: 3,
            cost_micros: 100,
            subscription: false,
            external: true,
            capacity_order: CapacityOrder::PaidApi,
            quota_stage: ThresholdStage::Normal,
            context_tokens: 200_000,
        }
    }

    fn excluded(model: &str, reasons: &[&str]) -> ExcludedRoute {
        ExcludedRoute {
            provider: "anthropic".into(),
            account_id: "acct-b".into(),
            model: model.into(),
            model_version: "v1".into(),
            effort: None,
            route_class: "official".into(),
            reasons: reasons.iter().map(|reason| reason.to_string()).collect(),
        }
    }

    fn record() -> AdaptiveRouteRecommendation {
        let first = ranked(1, "model-a");
        AdaptiveRouteRecommendation {
            contract_version: ADAPTIVE_ROUTING_CONTRACT_VERSION,
            rule_baseline_version: RULE_BASELINE_VERSION,
            empirical_version: EMPIRICAL_SCORING_VERSION,
            workload_class: UNKNOWN_WORKLOAD_CLASS.into(),
            basis: RoutingBasis::RuleBased,
            evidence_class: EvidenceClass::Unknown,
            route_mode: RouteMode::Automatic,
            outcome: RankingOutcome::Recommended,
            recommended: Some(first.clone()),
            ranked: vec![first],
            excluded: vec![excluded("model-b", &["consent_required"])],
        }
    }

    #[test]
    fn valid_record_round_trips_as_one_json_line() {
        let record = record();
        assert!(record.validate().is_ok());
        let line = record.to_json_line().expect("line");
        assert!(!line.contains('\n'));
        assert_eq!(AdaptiveRouteRecommendation::parse_json(&line), Ok(record));
    }

    #[test]
    fn route_class_partakes_in_the_record_identity() {
        // Two eligible routes that differ only in route_class are both valid.
        let mut two_ranked = record();
        let mut experimental = ranked(2, "model-a");
        experimental.route_class = "experimental".into();
        two_ranked.ranked.push(experimental);
        two_ranked.excluded.clear();
        assert!(two_ranked.validate().is_ok());
        // The same route_class is still a duplicate identity.
        let mut duplicate = record();
        duplicate.ranked.push(ranked(2, "model-a"));
        duplicate.excluded.clear();
        assert_eq!(duplicate.validate(), Err(ADAPTIVE_ROUTING_RECORD_LABEL));
        // Two excluded routes that differ only in route_class are both valid
        // and sorted by the six-field identity.
        let mut two_excluded = record();
        let mut experimental = excluded("model-b", &["consent_required"]);
        experimental.route_class = "experimental".into();
        two_excluded.excluded = vec![experimental, excluded("model-b", &["consent_required"])];
        assert!(two_excluded.validate().is_ok());
        // The same route_class in excluded is a duplicate identity.
        let mut duplicate_excluded = record();
        duplicate_excluded.excluded = vec![
            excluded("model-b", &["consent_required"]),
            excluded("model-b", &["budget_insufficient"]),
        ];
        assert_eq!(
            duplicate_excluded.validate(),
            Err(ADAPTIVE_ROUTING_RECORD_LABEL)
        );
    }

    #[test]
    fn validation_refuses_shape_and_invariant_breaks_fail_closed() {
        let mut breaks: Vec<AdaptiveRouteRecommendation> = Vec::new();
        let mut wrong_version = record();
        wrong_version.contract_version = 4;
        breaks.push(wrong_version);
        let mut wrong_baseline = record();
        wrong_baseline.rule_baseline_version = 2;
        breaks.push(wrong_baseline);
        let mut wrong_empirical = record();
        wrong_empirical.empirical_version = 2;
        breaks.push(wrong_empirical);
        let mut bad_class = record();
        bad_class.workload_class = "bad class".into();
        breaks.push(bad_class);
        let mut history = record();
        history.basis = RoutingBasis::HistoryBased;
        history.evidence_class = EvidenceClass::Established;
        history.outcome = RankingOutcome::NoCandidate;
        history.recommended = None;
        history.ranked.clear();
        breaks.push(history);
        let mut mixed = record();
        mixed.basis = RoutingBasis::Mixed;
        mixed.evidence_class = EvidenceClass::Developing;
        mixed.outcome = RankingOutcome::NoCandidate;
        mixed.recommended = None;
        mixed.ranked.clear();
        breaks.push(mixed);
        let mut established_history = record();
        established_history.basis = RoutingBasis::HistoryBased;
        established_history.evidence_class = EvidenceClass::Preliminary;
        breaks.push(established_history);
        let mut mixed_rules = record();
        mixed_rules.basis = RoutingBasis::Mixed;
        mixed_rules.evidence_class = EvidenceClass::Preliminary;
        breaks.push(mixed_rules);
        let mut gap = record();
        gap.ranked[0].rank = 2;
        gap.recommended = gap.ranked.first().cloned();
        breaks.push(gap);
        let mut missing_recommended = record();
        missing_recommended.recommended = None;
        breaks.push(missing_recommended);
        let mut no_candidate_with_rank = record();
        no_candidate_with_rank.outcome = RankingOutcome::NoCandidate;
        no_candidate_with_rank.recommended = None;
        breaks.push(no_candidate_with_rank);
        let mut recommended_empty = record();
        recommended_empty.ranked.clear();
        recommended_empty.recommended = None;
        breaks.push(recommended_empty);
        let mut duplicate_ranked = record();
        duplicate_ranked.ranked.push(ranked(2, "model-a"));
        breaks.push(duplicate_ranked);
        let mut overlap = record();
        overlap.excluded = vec![ExcludedRoute {
            provider: "openai".into(),
            account_id: "acct-a".into(),
            model: "model-a".into(),
            model_version: "v1".into(),
            effort: Some("medium".into()),
            route_class: "official".into(),
            reasons: vec!["consent_required".into()],
        }];
        breaks.push(overlap);
        let mut unordered_excluded = record();
        unordered_excluded.excluded = vec![
            excluded("model-z", &["consent_required"]),
            excluded("model-c", &["consent_required"]),
        ];
        breaks.push(unordered_excluded);
        let mut empty_reasons = record();
        empty_reasons.excluded = vec![excluded("model-b", &[])];
        breaks.push(empty_reasons);
        let mut unknown_reason = record();
        unknown_reason.excluded = vec![excluded("model-b", &["mystery_reason"])];
        breaks.push(unknown_reason);
        let mut reason_order = record();
        reason_order.excluded = vec![excluded(
            "model-b",
            &["quota_exhausted", "consent_required"],
        )];
        breaks.push(reason_order);
        let mut duplicate_reason = record();
        duplicate_reason.excluded = vec![excluded(
            "model-b",
            &["consent_required", "consent_required"],
        )];
        breaks.push(duplicate_reason);
        let mut bad_route_class = record();
        bad_route_class.ranked[0].route_class = "other".into();
        bad_route_class.recommended = bad_route_class.ranked.first().cloned();
        breaks.push(bad_route_class);
        let mut bad_token = record();
        bad_token.ranked[0].model = "bad model".into();
        bad_token.recommended = bad_token.ranked.first().cloned();
        breaks.push(bad_token);
        let mut too_many = record();
        too_many.ranked = (0..=MAX_ADAPTIVE_ROUTES as u32)
            .map(|index| ranked(index + 1, &format!("model-{index}")))
            .collect();
        too_many.recommended = too_many.ranked.first().cloned();
        breaks.push(too_many);
        for broken in breaks {
            assert_eq!(broken.validate(), Err(ADAPTIVE_ROUTING_RECORD_LABEL));
        }
    }

    #[test]
    fn parse_refuses_unknown_missing_and_malformed_shapes() {
        let value = serde_json::to_value(record()).expect("json");
        for key in ["note", "score", "prompt"] {
            let mut extra = value.clone();
            extra
                .as_object_mut()
                .expect("object")
                .insert(key.to_string(), serde_json::json!("canary-value"));
            assert_eq!(
                AdaptiveRouteRecommendation::parse_json(&extra.to_string()),
                Err(ADAPTIVE_ROUTING_RECORD_LABEL)
            );
        }
        let mut missing = value.clone();
        missing.as_object_mut().expect("object").remove("excluded");
        assert_eq!(
            AdaptiveRouteRecommendation::parse_json(&missing.to_string()),
            Err(ADAPTIVE_ROUTING_RECORD_LABEL)
        );
        assert_eq!(
            AdaptiveRouteRecommendation::parse_json("{not json"),
            Err(ADAPTIVE_ROUTING_RECORD_LABEL)
        );
        let mut nested_unknown = value.clone();
        nested_unknown["ranked"][0]
            .as_object_mut()
            .expect("object")
            .insert("score".to_string(), serde_json::json!(5));
        assert_eq!(
            AdaptiveRouteRecommendation::parse_json(&nested_unknown.to_string()),
            Err(ADAPTIVE_ROUTING_RECORD_LABEL)
        );
    }

    fn evidence(
        model: &str,
        samples: u64,
        successes: u64,
        evidence_class: EvidenceClass,
        used: bool,
    ) -> EmpiricalRouteEvidence {
        let (rate, lower, upper) = match (successes * 100).checked_div(samples) {
            None => (None, None, None),
            Some(rate) => {
                let (lower, upper) = wilson_interval_percent(successes, samples).expect("bounds");
                (Some(rate), Some(lower), Some(upper))
            }
        };
        EmpiricalRouteEvidence {
            provider: "openai".into(),
            account_id: "acct-a".into(),
            model: model.into(),
            model_version: "v1".into(),
            effort: Some("medium".into()),
            route_class: "official".into(),
            route_mode: "automatic".into(),
            template_version: Some("v1".into()),
            samples,
            successes,
            failures: samples - successes,
            cancelled: 0,
            retries: 0,
            success_rate_percent: rate,
            success_rate_lower_percent: lower,
            success_rate_upper_percent: upper,
            calibration: if samples == 0 {
                CalibrationStatus::Unknown
            } else {
                CalibrationStatus::Calibrated
            },
            evidence_class,
            used,
        }
    }

    fn report() -> EmpiricalRankingReport {
        let mut first = evidence("model-a", 20, 18, EvidenceClass::Established, true);
        first.template_version = None;
        let second = evidence("model-b", 0, 0, EvidenceClass::Unknown, false);
        EmpiricalRankingReport {
            contract_version: ADAPTIVE_ROUTING_CONTRACT_VERSION,
            empirical_version: EMPIRICAL_SCORING_VERSION,
            workload_class: "workflow:coding".into(),
            captured_at: 1_000,
            strategy_enabled: true,
            strategy: EmpiricalStrategyKind::Applied,
            evidence_class: EvidenceClass::Established,
            routes: vec![first, second],
        }
    }

    fn decision() -> EscalationEffortDecision {
        EscalationEffortDecision {
            contract_version: ADAPTIVE_ROUTING_CONTRACT_VERSION,
            escalation_policy_version: ESCALATION_POLICY_VERSION,
            phase_class: PhaseClass::Standard,
            triggers: vec![EscalationTrigger::FailedCheck],
            action: EscalationAction::Escalate,
            current_effort: Some("medium".into()),
            next_effort: Some("high".into()),
            effort_changed: true,
            basis: RoutingBasis::RuleBased,
            pinned: true,
            pin_preserved: true,
            handover_required: true,
            handover_cost_charged: true,
            continuity_risk: ContinuityRisk::High,
        }
    }

    fn comparison() -> MatchedComparison {
        MatchedComparison {
            contract_version: ADAPTIVE_ROUTING_CONTRACT_VERSION,
            comparison_version: MATCHED_COMPARISON_VERSION,
            workload_class: "workflow:coding".into(),
            matched_tasks: 6,
            successes: 3,
            failures: 1,
            divergences: 1,
            cold_starts: 1,
            rules_successes: 4,
            empirical_successes: 5,
            rules_success_percent: Some(66),
            empirical_success_percent: Some(83),
            evidence_class: EvidenceClass::Established,
            verdict: StrategyVerdict::EmpiricalBetter,
            empirical_strategy: EmpiricalStrategyState::Enabled,
        }
    }

    #[test]
    fn v2_recommendation_allows_history_basis_only_with_usable_evidence() {
        let mut history = record();
        history.basis = RoutingBasis::HistoryBased;
        history.evidence_class = EvidenceClass::Established;
        assert!(history.validate().is_ok());
        let mut mixed = record();
        mixed.basis = RoutingBasis::Mixed;
        mixed.evidence_class = EvidenceClass::Developing;
        assert!(mixed.validate().is_ok());
        let mut rules_established = record();
        rules_established.evidence_class = EvidenceClass::Established;
        assert!(rules_established.validate().is_ok());
        let line = history.to_json_line().expect("line");
        assert_eq!(AdaptiveRouteRecommendation::parse_json(&line), Ok(history));
        let mut no_candidate = record();
        no_candidate.outcome = RankingOutcome::NoCandidate;
        no_candidate.recommended = None;
        no_candidate.ranked.clear();
        no_candidate.evidence_class = EvidenceClass::Stale;
        assert_eq!(no_candidate.validate(), Err(ADAPTIVE_ROUTING_RECORD_LABEL));
    }

    #[test]
    fn empirical_report_validation_is_fail_closed() {
        let valid = report();
        assert!(valid.validate().is_ok());
        let line = valid.to_json_line().expect("line");
        assert_eq!(EmpiricalRankingReport::parse_json(&line), Ok(valid));
        let mut breaks = Vec::new();
        let mut not_used = report();
        not_used.routes[0].used = false;
        breaks.push(not_used);
        let mut wrong_strategy = report();
        wrong_strategy.strategy = EmpiricalStrategyKind::FallbackNoHistory;
        breaks.push(wrong_strategy);
        let mut wrong_evidence = report();
        wrong_evidence.evidence_class = EvidenceClass::Developing;
        breaks.push(wrong_evidence);
        let mut wrong_version = report();
        wrong_version.empirical_version = 2;
        breaks.push(wrong_version);
        let mut negative_clock = report();
        negative_clock.captured_at = -1;
        breaks.push(negative_clock);
        let mut unordered = report();
        unordered.routes.reverse();
        breaks.push(unordered);
        let mut zero_as_known = report();
        zero_as_known.routes[1].success_rate_percent = Some(0);
        breaks.push(zero_as_known);
        let mut count_mismatch = report();
        count_mismatch.routes[0].failures += 1;
        breaks.push(count_mismatch);
        let mut wrong_bounds = report();
        wrong_bounds.routes[0].success_rate_lower_percent = Some(50);
        breaks.push(wrong_bounds);
        let mut wrong_class = report();
        wrong_class.routes[0].evidence_class = EvidenceClass::Preliminary;
        breaks.push(wrong_class);
        let mut unknown_with_samples = report();
        unknown_with_samples.routes[0].evidence_class = EvidenceClass::Unknown;
        breaks.push(unknown_with_samples);
        for broken in breaks {
            assert_eq!(broken.validate(), Err(ADAPTIVE_EMPIRICAL_REPORT_LABEL));
        }
        let mut disabled = report();
        disabled.strategy_enabled = false;
        disabled.routes[0].used = false;
        disabled.strategy = EmpiricalStrategyKind::FallbackDisabled;
        assert!(disabled.validate().is_ok());
        let mut sparse = report();
        sparse.routes[0] = evidence("model-a", 3, 3, EvidenceClass::Preliminary, false);
        sparse.strategy = EmpiricalStrategyKind::FallbackSparse;
        sparse.evidence_class = EvidenceClass::Preliminary;
        assert!(sparse.validate().is_ok());
        let mut extra = serde_json::to_value(report()).expect("json");
        extra
            .as_object_mut()
            .expect("object")
            .insert("note".to_string(), serde_json::json!("canary"));
        assert_eq!(
            EmpiricalRankingReport::parse_json(&extra.to_string()),
            Err(ADAPTIVE_EMPIRICAL_REPORT_LABEL)
        );
        let mut bad_route_class = report();
        bad_route_class.routes[0].route_class = "other".into();
        assert_eq!(
            bad_route_class.validate(),
            Err(ADAPTIVE_EMPIRICAL_REPORT_LABEL)
        );
        let mut bad_account = report();
        bad_account.routes[0].account_id = String::new();
        assert_eq!(bad_account.validate(), Err(ADAPTIVE_EMPIRICAL_REPORT_LABEL));
    }

    #[test]
    fn empirical_report_accepts_routes_differing_only_by_route_class_account_or_version() {
        // Two eligible routes of one provider/model/effort/mode that differ
        // only by route class are distinct entries, never a duplicate identity;
        // "experimental" < "official", so this pair is in ascending order.
        let mut experimental = evidence("model-b", 20, 15, EvidenceClass::Established, true);
        experimental.route_class = "experimental".into();
        let official = evidence("model-b", 20, 18, EvidenceClass::Established, true);
        let mut pair = report();
        pair.routes = vec![experimental, official.clone()];
        assert!(pair.validate().is_ok());
        assert!(pair.to_json_line().is_ok());
        // The same full identity twice is still refused.
        let mut duplicate = report();
        duplicate.routes = vec![official.clone(), official];
        assert_eq!(duplicate.validate(), Err(ADAPTIVE_EMPIRICAL_REPORT_LABEL));
        // Another account or another model version is a distinct identity.
        let mut other_account = evidence("model-b", 20, 12, EvidenceClass::Established, true);
        other_account.account_id = "acct-b".into();
        let mut by_account = report();
        by_account.routes = vec![
            evidence("model-b", 20, 18, EvidenceClass::Established, true),
            other_account,
        ];
        assert!(by_account.validate().is_ok());
        let mut other_version = evidence("model-b", 20, 11, EvidenceClass::Established, true);
        other_version.model_version = "v2".into();
        let mut by_version = report();
        by_version.routes = vec![
            evidence("model-b", 20, 18, EvidenceClass::Established, true),
            other_version,
        ];
        assert!(by_version.validate().is_ok());
    }

    #[test]
    fn empirical_report_template_version_uses_the_registry_128_bound() {
        let mut at_bound = report();
        at_bound.routes[0].template_version = Some("t".repeat(128));
        assert!(at_bound.validate().is_ok());
        let mut over_bound = report();
        over_bound.routes[0].template_version = Some("t".repeat(129));
        assert_eq!(over_bound.validate(), Err(ADAPTIVE_EMPIRICAL_REPORT_LABEL));
    }

    #[test]
    fn escalation_decision_validation_is_fail_closed() {
        let valid = decision();
        assert!(valid.validate().is_ok());
        let line = valid.to_json_line().expect("line");
        assert_eq!(EscalationEffortDecision::parse_json(&line), Ok(valid));
        let mut breaks = Vec::new();
        let mut pin_broken = decision();
        pin_broken.pin_preserved = false;
        breaks.push(pin_broken);
        let mut wrong_action = decision();
        wrong_action.action = EscalationAction::Keep;
        breaks.push(wrong_action);
        let mut wrong_step = decision();
        wrong_step.next_effort = Some("extra_high".into());
        breaks.push(wrong_step);
        let mut wrong_changed = decision();
        wrong_changed.effort_changed = false;
        breaks.push(wrong_changed);
        let mut handover_free = decision();
        handover_free.handover_cost_charged = false;
        breaks.push(handover_free);
        let mut risk = decision();
        risk.continuity_risk = ContinuityRisk::Low;
        breaks.push(risk);
        let mut unordered = decision();
        unordered.phase_class = PhaseClass::Standard;
        unordered.triggers = vec![
            EscalationTrigger::FailedCheck,
            EscalationTrigger::Complexity,
        ];
        breaks.push(unordered);
        let mut duplicate = decision();
        duplicate.triggers = vec![
            EscalationTrigger::FailedCheck,
            EscalationTrigger::FailedCheck,
        ];
        breaks.push(duplicate);
        let mut wrong_basis = decision();
        wrong_basis.basis = RoutingBasis::HistoryBased;
        breaks.push(wrong_basis);
        for broken in breaks {
            assert_eq!(broken.validate(), Err(ADAPTIVE_ESCALATION_DECISION_LABEL));
        }
        let routine = EscalationEffortDecision {
            phase_class: PhaseClass::Routine,
            triggers: Vec::new(),
            action: EscalationAction::ReduceEffort,
            current_effort: Some("high".into()),
            next_effort: Some("medium".into()),
            effort_changed: true,
            handover_required: false,
            handover_cost_charged: false,
            continuity_risk: ContinuityRisk::Low,
            ..decision()
        };
        assert!(routine.validate().is_ok());
        let saturated = EscalationEffortDecision {
            current_effort: Some("extra_high".into()),
            next_effort: Some("extra_high".into()),
            effort_changed: false,
            ..decision()
        };
        assert!(saturated.validate().is_ok());
        let mut extra = serde_json::to_value(decision()).expect("json");
        extra
            .as_object_mut()
            .expect("object")
            .insert("note".to_string(), serde_json::json!("canary"));
        assert_eq!(
            EscalationEffortDecision::parse_json(&extra.to_string()),
            Err(ADAPTIVE_ESCALATION_DECISION_LABEL)
        );
    }

    #[test]
    fn matched_comparison_validation_is_fail_closed() {
        let valid = comparison();
        assert!(valid.validate().is_ok());
        let line = valid.to_json_line().expect("line");
        assert_eq!(MatchedComparison::parse_json(&line), Ok(valid));
        let mut breaks = Vec::new();
        let mut wrong_total = comparison();
        wrong_total.cold_starts = 2;
        breaks.push(wrong_total);
        let mut wrong_counts = comparison();
        wrong_counts.rules_successes = 5;
        breaks.push(wrong_counts);
        let mut wrong_percent = comparison();
        wrong_percent.empirical_success_percent = Some(84);
        breaks.push(wrong_percent);
        let mut wrong_verdict = comparison();
        wrong_verdict.verdict = StrategyVerdict::RulesBetter;
        breaks.push(wrong_verdict);
        let mut wrong_strategy = comparison();
        wrong_strategy.empirical_strategy = EmpiricalStrategyState::RulesBaseline;
        breaks.push(wrong_strategy);
        let mut wrong_version = comparison();
        wrong_version.comparison_version = 2;
        breaks.push(wrong_version);
        for broken in breaks {
            assert_eq!(broken.validate(), Err(ADAPTIVE_MATCHED_COMPARISON_LABEL));
        }
        let insufficient = MatchedComparison {
            matched_tasks: 4,
            successes: 2,
            failures: 1,
            divergences: 0,
            cold_starts: 1,
            rules_successes: 2,
            empirical_successes: 2,
            rules_success_percent: Some(50),
            empirical_success_percent: Some(50),
            verdict: StrategyVerdict::Insufficient,
            empirical_strategy: EmpiricalStrategyState::RulesBaseline,
            ..comparison()
        };
        assert!(insufficient.validate().is_ok());
        let empty = MatchedComparison {
            matched_tasks: 0,
            successes: 0,
            failures: 0,
            divergences: 0,
            cold_starts: 0,
            rules_successes: 0,
            empirical_successes: 0,
            rules_success_percent: None,
            empirical_success_percent: None,
            verdict: StrategyVerdict::Insufficient,
            empirical_strategy: EmpiricalStrategyState::RulesBaseline,
            ..comparison()
        };
        assert!(empty.validate().is_ok());
        let mut extra = serde_json::to_value(comparison()).expect("json");
        extra
            .as_object_mut()
            .expect("object")
            .insert("score".to_string(), serde_json::json!(1));
        assert_eq!(
            MatchedComparison::parse_json(&extra.to_string()),
            Err(ADAPTIVE_MATCHED_COMPARISON_LABEL)
        );
    }

    fn alternate(rank: u32, model: &str) -> AdvisoryAlternate {
        AdvisoryAlternate {
            rank,
            provider: "openai".into(),
            account_id: "acct-a".into(),
            model: model.into(),
            model_version: "v1".into(),
            effort: Some("medium".into()),
            route_class: "official".into(),
            quality_tier: 4,
            cost_micros: 300,
            quota_stage: ThresholdStage::Normal,
        }
    }

    fn recommendation() -> TaskAdvisoryRecommendation {
        TaskAdvisoryRecommendation {
            contract_version: ADAPTIVE_ROUTING_CONTRACT_VERSION,
            recommendation_version: RECOMMENDATION_VERSION,
            task_id: "task-1".into(),
            workload_class: "workflow:coding".into(),
            basis: RoutingBasis::RuleBased,
            evidence_class: EvidenceClass::Unknown,
            route_mode: RouteMode::Automatic,
            outcome: RankingOutcome::Recommended,
            selection_source: SelectionSource::Recommendation,
            manual_selection_wins: true,
            recommended: Some(AdvisoryPick {
                provider: "openai".into(),
                account_id: "acct-a".into(),
                model: "model-a".into(),
                model_version: "v1".into(),
                effort: Some("medium".into()),
                route_class: "official".into(),
                reason: RecommendationReason::RuleAutomaticPreference,
                effort_rationale: EffortRationale::ConfiguredRouteEffort,
            }),
            manual_selection: None,
            alternates: vec![alternate(2, "model-b")],
            excluded: vec![ExcludedRoute {
                provider: "anthropic".into(),
                account_id: "acct-b".into(),
                model: "model-c".into(),
                model_version: "v1".into(),
                effort: Some("medium".into()),
                route_class: "official".into(),
                reasons: vec!["consent_required".into()],
            }],
            estimated_cost_micros: None,
            estimated_tokens: None,
            estimate_evidence_class: EvidenceClass::Unknown,
        }
    }

    #[test]
    fn task_recommendation_round_trips_with_manual_history_and_estimate_variants() {
        let base = recommendation();
        assert!(base.validate().is_ok());
        let line = base.to_json_line().expect("line");
        assert_eq!(TaskAdvisoryRecommendation::parse_json(&line), Ok(base));

        // A manual selection wins over a different advisory pick, unchanged.
        let manual = TaskAdvisoryRecommendation {
            selection_source: SelectionSource::ManualSelection,
            manual_selection: Some(ManualSelectionRecord {
                provider: "openai".into(),
                model: "model-b".into(),
                effort: Some("high".into()),
            }),
            ..recommendation()
        };
        assert!(manual.validate().is_ok());
        assert_eq!(manual.recommended.as_ref().expect("pick").model, "model-a");

        // History basis names the history evidence reason; absent effort stays
        // null with effort_unknown and an estimate keeps its caller class.
        let mut history = recommendation();
        history.basis = RoutingBasis::HistoryBased;
        history.evidence_class = EvidenceClass::Established;
        history.recommended.as_mut().expect("pick").reason = RecommendationReason::HistoryEvidence;
        history.recommended.as_mut().expect("pick").effort = None;
        history.recommended.as_mut().expect("pick").effort_rationale =
            EffortRationale::EffortUnknown;
        history.estimated_cost_micros = Some(450);
        history.estimate_evidence_class = EvidenceClass::Preliminary;
        assert!(history.validate().is_ok());

        let no_candidate = TaskAdvisoryRecommendation {
            outcome: RankingOutcome::NoCandidate,
            selection_source: SelectionSource::None,
            recommended: None,
            alternates: Vec::new(),
            ..recommendation()
        };
        assert!(no_candidate.validate().is_ok());
    }

    #[test]
    fn task_recommendation_reason_and_effort_rationale_follow_route_mode_and_effort() {
        let modes = [
            (
                RouteMode::Automatic,
                RecommendationReason::RuleAutomaticPreference,
            ),
            (RouteMode::Quality, RecommendationReason::RuleQualityFit),
            (RouteMode::Balanced, RecommendationReason::RuleQualityFit),
            (
                RouteMode::SubscriptionFirst,
                RecommendationReason::RuleQualityFit,
            ),
            (RouteMode::LocalFirst, RecommendationReason::RuleQualityFit),
            (RouteMode::Economy, RecommendationReason::RuleLowerCost),
            (RouteMode::Manual, RecommendationReason::RuleLowerCost),
            (RouteMode::Pinned, RecommendationReason::PinnedRoute),
        ];
        for (mode, reason) in modes {
            let mut record = recommendation();
            record.route_mode = mode;
            record.selection_source = if mode == RouteMode::Pinned {
                SelectionSource::Pinned
            } else {
                SelectionSource::Recommendation
            };
            record.recommended.as_mut().expect("pick").reason = reason;
            assert!(record.validate().is_ok(), "{mode:?}");
            // A foreign reason for the mode is refused.
            let mut wrong = record.clone();
            wrong.recommended.as_mut().expect("pick").reason =
                if reason == RecommendationReason::RuleLowerCost {
                    RecommendationReason::RuleQualityFit
                } else {
                    RecommendationReason::RuleLowerCost
                };
            assert_eq!(
                wrong.validate(),
                Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL),
                "{mode:?}"
            );
        }
        assert_eq!(
            expected_recommendation_reason(RouteMode::Pinned, RoutingBasis::HistoryBased),
            RecommendationReason::PinnedRoute
        );
        assert_eq!(
            expected_recommendation_reason(RouteMode::Automatic, RoutingBasis::Mixed),
            RecommendationReason::HistoryEvidence
        );
        assert_eq!(
            expected_effort_rationale(Some("medium")),
            EffortRationale::ConfiguredRouteEffort
        );
        assert_eq!(
            expected_effort_rationale(None),
            EffortRationale::EffortUnknown
        );
    }

    #[test]
    fn task_recommendation_validation_is_fail_closed() {
        let mut breaks: Vec<TaskAdvisoryRecommendation> = Vec::new();
        let mut wrong_contract = recommendation();
        wrong_contract.contract_version = 4;
        breaks.push(wrong_contract);
        let mut wrong_recommendation = recommendation();
        wrong_recommendation.recommendation_version = 2;
        breaks.push(wrong_recommendation);
        let mut bad_task = recommendation();
        bad_task.task_id = "bad task".into();
        breaks.push(bad_task);
        let mut bad_class = recommendation();
        bad_class.workload_class = "bad class".into();
        breaks.push(bad_class);
        let mut refused_win = recommendation();
        refused_win.manual_selection_wins = false;
        breaks.push(refused_win);
        let mut missing_pick = recommendation();
        missing_pick.recommended = None;
        breaks.push(missing_pick);
        let mut source_none = recommendation();
        source_none.selection_source = SelectionSource::None;
        breaks.push(source_none);
        let mut manual_without_echo = recommendation();
        manual_without_echo.selection_source = SelectionSource::ManualSelection;
        breaks.push(manual_without_echo);
        let mut echo_without_source = recommendation();
        echo_without_source.manual_selection = Some(ManualSelectionRecord {
            provider: "openai".into(),
            model: "model-b".into(),
            effort: None,
        });
        breaks.push(echo_without_source);
        let mut pinned_source = recommendation();
        pinned_source.selection_source = SelectionSource::Pinned;
        breaks.push(pinned_source);
        let mut wrong_reason = recommendation();
        wrong_reason.recommended.as_mut().expect("pick").reason =
            RecommendationReason::RuleQualityFit;
        breaks.push(wrong_reason);
        let mut wrong_rationale = recommendation();
        wrong_rationale
            .recommended
            .as_mut()
            .expect("pick")
            .effort_rationale = EffortRationale::EffortUnknown;
        breaks.push(wrong_rationale);
        let mut bad_effort = recommendation();
        bad_effort.recommended.as_mut().expect("pick").effort = Some("turbo".into());
        breaks.push(bad_effort);
        let mut bad_task_token = recommendation();
        bad_task_token.task_id = "t".repeat(129);
        breaks.push(bad_task_token);
        let mut bad_manual_effort = recommendation();
        bad_manual_effort.selection_source = SelectionSource::ManualSelection;
        bad_manual_effort.manual_selection = Some(ManualSelectionRecord {
            provider: "openai".into(),
            model: "model-b".into(),
            effort: Some("turbo".into()),
        });
        breaks.push(bad_manual_effort);
        let mut bad_manual_provider = recommendation();
        bad_manual_provider.selection_source = SelectionSource::ManualSelection;
        bad_manual_provider.manual_selection = Some(ManualSelectionRecord {
            provider: "bad provider".into(),
            model: "model-b".into(),
            effort: None,
        });
        breaks.push(bad_manual_provider);
        let mut rank_gap = recommendation();
        rank_gap.alternates[0].rank = 3;
        breaks.push(rank_gap);
        let mut duplicate_alternate = recommendation();
        duplicate_alternate.alternates.push(alternate(3, "model-b"));
        breaks.push(duplicate_alternate);
        let mut alternate_pick = recommendation();
        alternate_pick.alternates[0].model = "model-a".into();
        breaks.push(alternate_pick);
        let mut excluded_pick = recommendation();
        excluded_pick.excluded[0].provider = "openai".into();
        excluded_pick.excluded[0].account_id = "acct-a".into();
        excluded_pick.excluded[0].model = "model-a".into();
        breaks.push(excluded_pick);
        let mut excluded_alternate = recommendation();
        excluded_alternate.excluded[0].provider = "openai".into();
        excluded_alternate.excluded[0].account_id = "acct-a".into();
        excluded_alternate.excluded[0].model = "model-b".into();
        breaks.push(excluded_alternate);
        let mut bad_reasons = recommendation();
        bad_reasons.excluded[0].reasons = vec!["quota_exhausted".into(), "consent_required".into()];
        breaks.push(bad_reasons);
        let mut unknown_with_estimate = recommendation();
        unknown_with_estimate.estimated_cost_micros = Some(10);
        breaks.push(unknown_with_estimate);
        let mut estimate_without_value = recommendation();
        estimate_without_value.estimate_evidence_class = EvidenceClass::Developing;
        breaks.push(estimate_without_value);
        let mut too_many = recommendation();
        too_many.alternates = (0..MAX_ADAPTIVE_ROUTES as u32 - 1)
            .map(|index| alternate(index + 2, &format!("alt-{index}")))
            .collect();
        assert!(
            too_many.validate().is_ok(),
            "63 alternates plus the pick fit"
        );
        too_many
            .alternates
            .push(alternate(MAX_ADAPTIVE_ROUTES as u32, "alt-overflow"));
        breaks.push(too_many);
        let mut no_candidate_pick = recommendation();
        no_candidate_pick.outcome = RankingOutcome::NoCandidate;
        no_candidate_pick.selection_source = SelectionSource::None;
        breaks.push(no_candidate_pick);
        let mut no_candidate_alternates = recommendation();
        no_candidate_alternates.outcome = RankingOutcome::NoCandidate;
        no_candidate_alternates.selection_source = SelectionSource::None;
        no_candidate_alternates.recommended = None;
        breaks.push(no_candidate_alternates);
        let mut no_candidate_source = recommendation();
        no_candidate_source.outcome = RankingOutcome::NoCandidate;
        no_candidate_source.recommended = None;
        no_candidate_source.alternates.clear();
        breaks.push(no_candidate_source);
        let mut no_candidate_history = recommendation();
        no_candidate_history.outcome = RankingOutcome::NoCandidate;
        no_candidate_history.selection_source = SelectionSource::None;
        no_candidate_history.recommended = None;
        no_candidate_history.alternates.clear();
        no_candidate_history.basis = RoutingBasis::HistoryBased;
        no_candidate_history.evidence_class = EvidenceClass::Established;
        breaks.push(no_candidate_history);
        let mut no_candidate_manual = recommendation();
        no_candidate_manual.outcome = RankingOutcome::NoCandidate;
        no_candidate_manual.selection_source = SelectionSource::None;
        no_candidate_manual.recommended = None;
        no_candidate_manual.alternates.clear();
        no_candidate_manual.manual_selection = Some(ManualSelectionRecord {
            provider: "openai".into(),
            model: "model-a".into(),
            effort: None,
        });
        breaks.push(no_candidate_manual);
        let mut weak_history = recommendation();
        weak_history.basis = RoutingBasis::Mixed;
        weak_history.evidence_class = EvidenceClass::Preliminary;
        weak_history.recommended.as_mut().expect("pick").reason =
            RecommendationReason::HistoryEvidence;
        breaks.push(weak_history);
        for broken in breaks {
            assert_eq!(broken.validate(), Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL));
        }
    }

    #[test]
    fn task_recommendation_parse_refuses_unknown_and_missing_keys() {
        let value = serde_json::to_value(recommendation()).expect("json");
        for key in ["score", "stars", "note"] {
            let mut extra = value.clone();
            extra
                .as_object_mut()
                .expect("object")
                .insert(key.to_string(), serde_json::json!("canary-value"));
            assert_eq!(
                TaskAdvisoryRecommendation::parse_json(&extra.to_string()),
                Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
            );
        }
        let mut nested = value.clone();
        nested["recommended"]
            .as_object_mut()
            .expect("object")
            .insert("score".to_string(), serde_json::json!(5));
        assert_eq!(
            TaskAdvisoryRecommendation::parse_json(&nested.to_string()),
            Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
        );
        for (field, label) in [("reason", "free_text"), ("effort_rationale", "free")] {
            let mut unknown_pick_label = value.clone();
            unknown_pick_label["recommended"]
                .as_object_mut()
                .expect("object")
                .insert(field.to_string(), serde_json::json!(label));
            assert_eq!(
                TaskAdvisoryRecommendation::parse_json(&unknown_pick_label.to_string()),
                Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
            );
        }
        let mut unknown_source_label = value.clone();
        unknown_source_label
            .as_object_mut()
            .expect("object")
            .insert("selection_source".to_string(), serde_json::json!("auto"));
        assert_eq!(
            TaskAdvisoryRecommendation::parse_json(&unknown_source_label.to_string()),
            Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
        );
        let mut missing = value.clone();
        missing
            .as_object_mut()
            .expect("object")
            .remove("alternates");
        assert_eq!(
            TaskAdvisoryRecommendation::parse_json(&missing.to_string()),
            Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
        );
        assert_eq!(
            TaskAdvisoryRecommendation::parse_json("{not json"),
            Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
        );
    }
}
