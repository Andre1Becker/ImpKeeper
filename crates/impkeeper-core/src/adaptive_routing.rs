//! WP11 adaptive routing contract (beta D9, adaptive routing contract 1,
//! ADR 0207): the deterministic rule-based route ranking record over the
//! WP06 eligibility result. Record shapes and fail-closed validation; no
//! provider, network, storage or history access.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ADAPTIVE_ROUTING_CONTRACT_VERSION;
use crate::performance_registry::EvidenceClass;
use crate::quota::{FIXED_EXCLUSION_REASONS, RouteMode, ThresholdStage};

/// Version of the deterministic rule baseline emitted by the adaptive router.
pub const RULE_BASELINE_VERSION: u32 = 1;
/// Most candidate routes (ranked plus excluded) one recommendation covers.
pub const MAX_ADAPTIVE_ROUTES: usize = 64;
/// Fixed validation label of the adaptive routing record.
pub const ADAPTIVE_ROUTING_RECORD_LABEL: &str = "adaptive_routing_record";
/// Placeholder workload class until a recorded Q97 class exists.
pub const UNKNOWN_WORKLOAD_CLASS: &str = "unknown";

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

/// Deterministic rule-baseline explanation over the WP06 eligibility result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdaptiveRouteRecommendation {
    pub contract_version: u32,
    pub rule_baseline_version: u32,
    pub workload_class: String,
    pub basis: RoutingBasis,
    pub evidence_class: EvidenceClass,
    pub route_mode: RouteMode,
    pub outcome: RankingOutcome,
    pub recommended: Option<RankedRoute>,
    pub ranked: Vec<RankedRoute>,
    pub excluded: Vec<ExcludedRoute>,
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
            || !valid_workload_class(&self.workload_class)
            || self.basis != RoutingBasis::RuleBased
            || self.evidence_class != EvidenceClass::Unknown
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
            }
            RankingOutcome::NoCandidate => {
                if self.recommended.is_some() || !self.ranked.is_empty() {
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
        wrong_version.contract_version = 2;
        breaks.push(wrong_version);
        let mut wrong_baseline = record();
        wrong_baseline.rule_baseline_version = 2;
        breaks.push(wrong_baseline);
        let mut bad_class = record();
        bad_class.workload_class = "bad class".into();
        breaks.push(bad_class);
        let mut history = record();
        history.basis = RoutingBasis::HistoryBased;
        breaks.push(history);
        let mut mixed = record();
        mixed.basis = RoutingBasis::Mixed;
        breaks.push(mixed);
        let mut established = record();
        established.evidence_class = EvidenceClass::Established;
        breaks.push(established);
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
}
