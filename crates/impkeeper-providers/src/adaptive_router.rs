//! WP11 deterministic rule-based route ranking (beta D9, adaptive routing
//! contract 1, ADR 0207). Ranks only eligible routes from the unchanged WP06
//! eligibility result; no provider call, network access, clock, database or
//! history.

use impkeeper_core::adaptive_routing::{
    ADAPTIVE_ROUTING_RECORD_LABEL, AdaptiveRouteRecommendation, CapacityOrder, ExcludedRoute,
    MAX_ADAPTIVE_ROUTES, RULE_BASELINE_VERSION, RankedRoute, RankingOutcome, RoutingBasis,
    UNKNOWN_WORKLOAD_CLASS, valid_workload_class,
};
use impkeeper_core::performance_registry::EvidenceClass;
use impkeeper_core::quota::{RouteMode, ThresholdStage};

use crate::quota_failover::{
    QuotaEvaluation, RouteCandidate, RouteRequirements, evaluate_quota, evaluate_routes,
};

/// Rank key of the deterministic rule baseline: mode rule components, Q26
/// capacity tier and canonical route identity.
type RuleKey<'a> = (
    i128,
    i128,
    i128,
    u8,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
);

fn stage_rank(stage: ThresholdStage) -> i128 {
    match stage {
        ThresholdStage::Normal => 0,
        ThresholdStage::PrepareAlternatives => 1,
        ThresholdStage::PrepareCheckpoint => 2,
        ThresholdStage::MoveNewWork => 3,
        ThresholdStage::Exhausted => 4,
    }
}

/// Q26 capacity order: subscription, then validated local (a local provider or
/// a non-external route), then paid API.
fn capacity_order(candidate: &RouteCandidate) -> CapacityOrder {
    if candidate.subscription {
        CapacityOrder::Subscription
    } else if candidate.provider.is_local() || !candidate.external {
        CapacityOrder::Local
    } else {
        CapacityOrder::PaidApi
    }
}

fn rule_key<'a>(
    mode: RouteMode,
    candidate: &'a RouteCandidate,
    quota: &QuotaEvaluation,
) -> RuleKey<'a> {
    let quality = -(candidate.quality_tier as i128);
    let cost = candidate.cost_micros as i128;
    let (primary, secondary, tertiary) = match mode {
        RouteMode::Automatic => (stage_rank(quota.stage), quality, cost),
        RouteMode::Quality | RouteMode::Balanced => (quality, cost, 0),
        RouteMode::Economy => (cost, quality, 0),
        RouteMode::SubscriptionFirst => (if candidate.subscription { 0 } else { 1 }, quality, cost),
        RouteMode::LocalFirst => (if candidate.external { 1 } else { 0 }, quality, cost),
        RouteMode::Manual | RouteMode::Pinned => (cost, 0, 0),
    };
    (
        primary,
        secondary,
        tertiary,
        capacity_order(candidate).tier(),
        candidate.provider.as_str(),
        candidate.account_id.as_str(),
        candidate.model.as_str(),
        candidate.model_version.as_str(),
        candidate.effort.map(|effort| effort.as_str()).unwrap_or(""),
        candidate.route_class.as_str(),
    )
}

type Identity<'a> = (&'a str, &'a str, &'a str, &'a str, &'a str, &'a str);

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

/// Ranks the eligible routes of one WP06 eligibility result with the
/// deterministic rule baseline (`RULE_BASELINE_VERSION = 1`).
///
/// Hard filters run first through the unchanged WP06 `evaluate_routes`, so
/// pins, consent, privacy, disclosure, quota and budget exclusions can never
/// be overridden by a ranking rule. Excluded routes are returned separately
/// with their fixed exclusion reasons and are never ranked. No eligible route
/// yields `outcome = no_candidate` with `recommended = null` and `ranked = []`.
/// Identical candidate sets in any input order produce an identical record.
pub fn rank_routes(
    candidates: &[RouteCandidate],
    requirements: &RouteRequirements,
    workload_class: Option<&str>,
) -> Result<AdaptiveRouteRecommendation, &'static str> {
    if candidates.len() > MAX_ADAPTIVE_ROUTES {
        return Err(ADAPTIVE_ROUTING_RECORD_LABEL);
    }
    let workload_class = workload_class.unwrap_or(UNKNOWN_WORKLOAD_CLASS);
    if !valid_workload_class(workload_class) {
        return Err(ADAPTIVE_ROUTING_RECORD_LABEL);
    }
    let decision = evaluate_routes(candidates, requirements);
    let mut eligible: Vec<(&RouteCandidate, QuotaEvaluation)> = Vec::new();
    let mut excluded: Vec<ExcludedRoute> = Vec::new();
    for (candidate, evaluation) in candidates.iter().zip(decision.evaluations.iter()) {
        if evaluation.eligible {
            let quota = evaluate_quota(&candidate.quota);
            eligible.push((candidate, quota));
        } else {
            excluded.push(ExcludedRoute {
                provider: candidate.provider.as_str().to_string(),
                account_id: candidate.account_id.clone(),
                model: candidate.model.clone(),
                model_version: candidate.model_version.clone(),
                effort: candidate.effort.map(|effort| effort.as_str().to_string()),
                route_class: candidate.route_class.as_str().to_string(),
                reasons: evaluation.reasons.clone(),
            });
        }
    }
    eligible.sort_by(|(left, left_quota), (right, right_quota)| {
        rule_key(requirements.route_mode, left, left_quota).cmp(&rule_key(
            requirements.route_mode,
            right,
            right_quota,
        ))
    });
    excluded.sort_by(|left, right| excluded_identity(left).cmp(&excluded_identity(right)));
    let ranked: Vec<RankedRoute> = eligible
        .iter()
        .enumerate()
        .map(|(index, (candidate, quota))| RankedRoute {
            rank: index as u32 + 1,
            provider: candidate.provider.as_str().to_string(),
            account_id: candidate.account_id.clone(),
            model: candidate.model.clone(),
            model_version: candidate.model_version.clone(),
            effort: candidate.effort.map(|effort| effort.as_str().to_string()),
            route_class: candidate.route_class.as_str().to_string(),
            quality_tier: candidate.quality_tier,
            cost_micros: candidate.cost_micros,
            subscription: candidate.subscription,
            external: candidate.external,
            capacity_order: capacity_order(candidate),
            quota_stage: quota.stage,
            context_tokens: candidate.context_tokens,
        })
        .collect();
    let recommended = ranked.first().cloned();
    let outcome = if recommended.is_some() {
        RankingOutcome::Recommended
    } else {
        RankingOutcome::NoCandidate
    };
    let record = AdaptiveRouteRecommendation {
        contract_version: impkeeper_core::ADAPTIVE_ROUTING_CONTRACT_VERSION,
        rule_baseline_version: RULE_BASELINE_VERSION,
        workload_class: workload_class.to_string(),
        basis: RoutingBasis::RuleBased,
        evidence_class: EvidenceClass::Unknown,
        route_mode: requirements.route_mode,
        outcome,
        recommended,
        ranked,
        excluded,
    };
    record.validate()?;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{Effort, ProviderKind, RouteClass};
    use crate::quota_failover::QuotaState;
    use impkeeper_core::adaptive_routing::is_adaptive_token;
    use impkeeper_core::quota::{FIXED_EXCLUSION_REASONS, ProjectPolicy};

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

    fn requirements() -> RouteRequirements {
        RouteRequirements::default()
    }

    #[test]
    fn ranking_is_deterministic_and_independent_of_input_order() {
        let mut a = candidate(ProviderKind::OpenAi, "model-a");
        a.quality_tier = 4;
        a.cost_micros = 500;
        a.subscription = true;
        let mut b = candidate(ProviderKind::Anthropic, "model-b");
        b.quality_tier = 5;
        b.cost_micros = 400;
        let mut c = candidate(ProviderKind::Mistral, "model-c");
        c.quality_tier = 5;
        c.cost_micros = 300;
        let candidates = vec![a.clone(), b.clone(), c.clone()];
        let record = rank_routes(&candidates, &requirements(), None).expect("record");
        let reversed = vec![c, b, a];
        let again = rank_routes(&reversed, &requirements(), None).expect("record");
        assert_eq!(record, again);
        assert_eq!(record.outcome, RankingOutcome::Recommended);
        assert_eq!(record.basis, RoutingBasis::RuleBased);
        assert_eq!(record.evidence_class, EvidenceClass::Unknown);
        assert_eq!(record.workload_class, UNKNOWN_WORKLOAD_CLASS);
        // automatic: higher quality tier first, then lower cost.
        let models: Vec<&str> = record.ranked.iter().map(|r| r.model.as_str()).collect();
        assert_eq!(models, vec!["model-c", "model-b", "model-a"]);
        assert_eq!(record.recommended.as_ref().map(|r| r.rank), Some(1));
        assert_eq!(record.ranked[0].capacity_order, CapacityOrder::PaidApi);
        assert_eq!(record.ranked[2].capacity_order, CapacityOrder::Subscription);
        assert_eq!(record.excluded.len(), 0);
    }

    #[test]
    fn mode_rules_order_eligible_routes() {
        let mut cheap_low = candidate(ProviderKind::OpenAi, "cheap-low");
        cheap_low.quality_tier = 2;
        cheap_low.cost_micros = 10;
        let mut expensive_high = candidate(ProviderKind::Anthropic, "expensive-high");
        expensive_high.quality_tier = 5;
        expensive_high.cost_micros = 900;
        let mut local = candidate(ProviderKind::OllamaLocal, "local-mid");
        local.quality_tier = 3;
        local.cost_micros = 100;
        local.external = false;
        let candidates = vec![cheap_low, expensive_high, local];

        let mut quality = requirements();
        quality.route_mode = RouteMode::Quality;
        let quality = rank_routes(&candidates, &quality, None).expect("record");
        assert_eq!(quality.ranked[0].model, "expensive-high");

        let mut economy = requirements();
        economy.route_mode = RouteMode::Economy;
        let economy = rank_routes(&candidates, &economy, None).expect("record");
        assert_eq!(economy.ranked[0].model, "cheap-low");

        let mut local_first = requirements();
        local_first.route_mode = RouteMode::LocalFirst;
        let local_first = rank_routes(&candidates, &local_first, None).expect("record");
        assert_eq!(local_first.ranked[0].model, "local-mid");
        assert_eq!(local_first.ranked[0].capacity_order, CapacityOrder::Local);

        let mut subscription = requirements();
        subscription.route_mode = RouteMode::SubscriptionFirst;
        let mut subscribed = candidate(ProviderKind::OpenAi, "subscribed");
        subscribed.subscription = true;
        subscribed.quality_tier = 1;
        let mut list = candidates.clone();
        list.push(subscribed);
        let record = rank_routes(&list, &subscription, None).expect("record");
        assert_eq!(record.ranked[0].model, "subscribed");
        assert_eq!(record.ranked[0].capacity_order, CapacityOrder::Subscription);

        let mut automatic = requirements();
        automatic.route_mode = RouteMode::Automatic;
        let mut busy = candidate(ProviderKind::OpenAi, "busy");
        busy.quality_tier = 5;
        busy.cost_micros = 1;
        busy.quota = QuotaState::reported(100, 90, None);
        let mut list = candidates;
        list.push(busy);
        let record = rank_routes(&list, &automatic, None).expect("record");
        // automatic prefers the lower threshold stage before quality and cost.
        assert_ne!(record.ranked[0].model, "busy");
        assert_eq!(
            record
                .ranked
                .iter()
                .find(|route| route.model == "busy")
                .map(|route| route.quota_stage),
            Some(ThresholdStage::MoveNewWork)
        );
    }

    #[test]
    fn cold_start_capacity_order_breaks_rule_key_ties() {
        // The capacity order conflicts with provider-identity order here:
        // identity order is anthropic (paid) < ollama_local (local) <
        // openai (subscription), so deleting the capacity tier from the rule
        // key would reverse the expected ranking.
        let mut paid = candidate(ProviderKind::Anthropic, "paid");
        paid.quality_tier = 3;
        paid.cost_micros = 100;
        let mut local = candidate(ProviderKind::OllamaLocal, "local");
        local.quality_tier = 3;
        local.cost_micros = 100;
        local.external = false;
        let mut subscription = candidate(ProviderKind::OpenAi, "subscription");
        subscription.quality_tier = 3;
        subscription.cost_micros = 100;
        subscription.subscription = true;
        let candidates = vec![paid, local, subscription];
        let record = rank_routes(&candidates, &requirements(), None).expect("record");
        let models: Vec<&str> = record.ranked.iter().map(|r| r.model.as_str()).collect();
        assert_eq!(models, vec!["subscription", "local", "paid"]);
        let orders: Vec<CapacityOrder> = record.ranked.iter().map(|r| r.capacity_order).collect();
        assert_eq!(
            orders,
            vec![
                CapacityOrder::Subscription,
                CapacityOrder::Local,
                CapacityOrder::PaidApi
            ]
        );
        // Equal rule keys, capacity and identity: deterministic in any order.
        let reversed: Vec<RouteCandidate> = candidates.into_iter().rev().collect();
        assert_eq!(
            rank_routes(&reversed, &requirements(), None).expect("record"),
            record
        );
    }

    #[test]
    fn route_class_distinguishes_otherwise_identical_candidates() {
        let official = candidate(ProviderKind::OpenAi, "model-a");
        let mut experimental = candidate(ProviderKind::OpenAi, "model-a");
        experimental.route_class = RouteClass::Experimental;
        experimental.experimental_opted_in = true;
        let record = rank_routes(
            &[official.clone(), experimental.clone()],
            &requirements(),
            None,
        )
        .expect("record");
        assert_eq!(record.outcome, RankingOutcome::Recommended);
        assert_eq!(record.ranked.len(), 2);
        let classes: Vec<&str> = record
            .ranked
            .iter()
            .map(|route| route.route_class.as_str())
            .collect();
        // Canonical identity orders "experimental" before "official".
        assert_eq!(classes, vec!["experimental", "official"]);
        assert_eq!(
            rank_routes(
                &[experimental.clone(), official.clone()],
                &requirements(),
                None
            )
            .expect("record"),
            record
        );
        // The same two candidates excluded on consent stay separate entries.
        let mut refused_official = official;
        refused_official.consented = false;
        let mut refused_experimental = experimental;
        refused_experimental.consented = false;
        let record = rank_routes(
            &[refused_official, refused_experimental],
            &requirements(),
            None,
        )
        .expect("record");
        assert_eq!(record.outcome, RankingOutcome::NoCandidate);
        assert!(record.ranked.is_empty());
        assert_eq!(record.excluded.len(), 2);
        assert_eq!(record.excluded[0].route_class, "experimental");
        assert_eq!(record.excluded[1].route_class, "official");
        assert!(
            record
                .excluded
                .iter()
                .all(|route| route.reasons == vec!["consent_required".to_string()])
        );
    }

    #[test]
    fn ranked_first_matches_wp06_evaluator_selection_for_every_route_mode() {
        let mut cheap = candidate(ProviderKind::OpenAi, "m-cheap");
        cheap.quality_tier = 1;
        cheap.cost_micros = 10;
        let mut balanced = candidate(ProviderKind::Anthropic, "m-balanced");
        balanced.quality_tier = 3;
        balanced.cost_micros = 50;
        let mut local = candidate(ProviderKind::OllamaLocal, "m-local");
        local.quality_tier = 2;
        local.cost_micros = 30;
        local.external = false;
        local.quota = QuotaState::reported(100, 90, None);
        let mut subscribed = candidate(ProviderKind::OpenAi, "m-subscribed");
        subscribed.quality_tier = 4;
        subscribed.cost_micros = 200;
        subscribed.subscription = true;
        let mut high = candidate(ProviderKind::Mistral, "m-external-high");
        high.quality_tier = 5;
        high.cost_micros = 900;
        let mut candidates = vec![cheap, balanced, local, subscribed, high];
        for route in &mut candidates {
            route.manual_selected = true;
        }
        let modes = [
            RouteMode::Automatic,
            RouteMode::Quality,
            RouteMode::Balanced,
            RouteMode::Economy,
            RouteMode::SubscriptionFirst,
            RouteMode::LocalFirst,
            RouteMode::Manual,
            RouteMode::Pinned,
        ];
        assert_eq!(modes.len(), 8);
        for mode in modes {
            let mut reqs = requirements();
            reqs.route_mode = mode;
            if mode == RouteMode::Pinned {
                reqs.pinned_provider = Some(ProviderKind::OpenAi);
            }
            let decision = evaluate_routes(&candidates, &reqs);
            let selected = decision.selected.expect("evaluator selection");
            let record = rank_routes(&candidates, &reqs, None).expect("record");
            assert!(
                record.ranked.len() >= 2,
                "{mode:?} keeps several eligible routes"
            );
            let top = &record.ranked[0];
            assert_eq!(
                top.provider.as_str(),
                selected.provider.as_str(),
                "{mode:?}"
            );
            assert_eq!(top.account_id, selected.account_id, "{mode:?}");
            assert_eq!(top.model, selected.model, "{mode:?}");
            assert_eq!(
                top.effort.as_deref(),
                selected.effort.map(|effort| effort.as_str()),
                "{mode:?}"
            );
            assert_eq!(top.quality_tier, selected.quality_tier, "{mode:?}");
            assert_eq!(top.cost_micros, selected.cost_micros, "{mode:?}");
            assert_eq!(top.subscription, selected.subscription, "{mode:?}");
            assert_eq!(top.quota_stage, selected.quota_stage, "{mode:?}");
        }
    }

    #[test]
    fn hard_filters_never_override_consent_privacy_disclosure_budget_or_quota() {
        let base = candidate(ProviderKind::OpenAi, "allowed");
        let mut unconsented = candidate(ProviderKind::Anthropic, "unconsented");
        unconsented.quality_tier = 9;
        unconsented.consented = false;
        let mut refused_disclosure = candidate(ProviderKind::Gemini, "refused");
        refused_disclosure.quality_tier = 9;
        refused_disclosure.disclosure_refused = true;
        let mut over_budget = candidate(ProviderKind::Mistral, "expensive");
        over_budget.quality_tier = 9;
        over_budget.cost_micros = 1_000;
        let mut exhausted = candidate(ProviderKind::Kimi, "exhausted");
        exhausted.quality_tier = 9;
        exhausted.quota = QuotaState::reported(100, 100, None);
        let candidates = vec![
            base.clone(),
            unconsented.clone(),
            refused_disclosure.clone(),
            over_budget.clone(),
            exhausted.clone(),
        ];
        let mut reqs = requirements();
        reqs.budget_remaining_micros = 500;
        let record = rank_routes(&candidates, &reqs, None).expect("record");
        assert_eq!(record.ranked.len(), 1);
        assert_eq!(record.ranked[0].model, "allowed");
        let reasons = |model: &str| -> Vec<String> {
            record
                .excluded
                .iter()
                .find(|route| route.model == model)
                .map(|route| route.reasons.clone())
                .unwrap_or_default()
        };
        assert_eq!(reasons("unconsented"), vec!["consent_required"]);
        assert_eq!(reasons("refused"), vec!["disclosure_not_allowed"]);
        assert_eq!(reasons("expensive"), vec!["budget_insufficient"]);
        assert_eq!(reasons("exhausted"), vec!["quota_exhausted"]);
        // Positive control: the same candidates with the allowing values rank.
        let allowing = vec![
            base.clone(),
            {
                let mut c = unconsented;
                c.consented = true;
                c
            },
            {
                let mut c = refused_disclosure;
                c.disclosure_refused = false;
                c
            },
            {
                let mut c = over_budget;
                c.cost_micros = 10;
                c
            },
            {
                let mut c = exhausted;
                c.quota = QuotaState::reported(100, 0, None);
                c
            },
        ];
        let record = rank_routes(&allowing, &reqs, None).expect("record");
        assert_eq!(record.ranked.len(), 5);
        assert_eq!(record.excluded.len(), 0);
        assert_eq!(record.ranked[0].model, "expensive");

        // Privacy: local_only excludes every external route; allowing value ranks it.
        let mut local_req = requirements();
        local_req.policy = ProjectPolicy::LocalOnly;
        let record = rank_routes(std::slice::from_ref(&base), &local_req, None).expect("record");
        assert_eq!(record.outcome, RankingOutcome::NoCandidate);
        assert_eq!(
            record.excluded[0].reasons,
            vec!["policy_local_only".to_string()]
        );
        let record = rank_routes(&[base], &requirements(), None).expect("record");
        assert_eq!(record.outcome, RankingOutcome::Recommended);
    }

    #[test]
    fn a_hard_pin_is_never_displaced_and_its_control_ranks_unpinned() {
        let mut high = candidate(ProviderKind::Anthropic, "high");
        high.quality_tier = 9;
        let mut pinned = candidate(ProviderKind::OpenAi, "pinned");
        pinned.quality_tier = 1;
        let mut reqs = requirements();
        reqs.route_mode = RouteMode::Pinned;
        reqs.pinned_provider = Some(ProviderKind::OpenAi);
        reqs.pinned_model = Some("pinned".into());
        let record = rank_routes(&[high.clone(), pinned.clone()], &reqs, None).expect("record");
        assert_eq!(record.ranked.len(), 1);
        assert_eq!(record.ranked[0].model, "pinned");
        assert_eq!(record.excluded.len(), 1);
        assert_eq!(record.excluded[0].model, "high");
        assert_eq!(record.excluded[0].reasons, vec!["pinned_mismatch"]);
        // Positive control: without the pin the high-quality route ranks first.
        reqs.route_mode = RouteMode::Automatic;
        reqs.pinned_provider = None;
        reqs.pinned_model = None;
        let record = rank_routes(&[pinned, high], &reqs, None).expect("record");
        assert_eq!(record.ranked[0].model, "high");
        assert_eq!(record.ranked.len(), 2);

        // pinned mode without a configured pin excludes everything.
        let mut missing = requirements();
        missing.route_mode = RouteMode::Pinned;
        let record =
            rank_routes(&[candidate(ProviderKind::OpenAi, "a")], &missing, None).expect("record");
        assert_eq!(record.outcome, RankingOutcome::NoCandidate);
        assert_eq!(record.excluded[0].reasons, vec!["pin_required"]);
    }

    #[test]
    fn no_candidate_result_is_safe_and_never_invents_a_route() {
        let mut a = candidate(ProviderKind::OpenAi, "a");
        a.consented = false;
        let mut b = candidate(ProviderKind::Anthropic, "b");
        b.available = false;
        let record = rank_routes(&[a, b], &requirements(), None).expect("record");
        assert_eq!(record.outcome, RankingOutcome::NoCandidate);
        assert!(record.recommended.is_none());
        assert!(record.ranked.is_empty());
        assert_eq!(record.excluded.len(), 2);
        assert!(
            record
                .excluded
                .iter()
                .all(|route| !route.reasons.is_empty())
        );
        record.validate().expect("valid no-candidate record");
        // Empty candidate list is also a safe no-candidate result.
        let empty = rank_routes(&[], &requirements(), None).expect("record");
        assert_eq!(empty.outcome, RankingOutcome::NoCandidate);
        assert!(empty.excluded.is_empty());
    }

    #[test]
    fn excluded_reasons_keep_the_fixed_wp06_order() {
        let mut c = candidate(ProviderKind::OpenAi, "bad");
        c.consented = false;
        c.disclosure_refused = true;
        c.cost_micros = 5_000;
        c.quota = QuotaState::reported(100, 100, None);
        let mut reqs = requirements();
        reqs.budget_remaining_micros = 100;
        let record = rank_routes(&[c], &reqs, None).expect("record");
        assert_eq!(
            record.excluded[0].reasons,
            vec![
                "consent_required",
                "budget_insufficient",
                "disclosure_not_allowed",
                "quota_exhausted"
            ]
        );
        let positions: Vec<usize> = record.excluded[0]
            .reasons
            .iter()
            .map(|reason| {
                FIXED_EXCLUSION_REASONS
                    .iter()
                    .position(|label| label == reason)
                    .expect("fixed reason")
            })
            .collect();
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn candidate_bound_and_tokens_fail_closed() {
        let too_many: Vec<RouteCandidate> = (0..=MAX_ADAPTIVE_ROUTES)
            .map(|index| candidate(ProviderKind::OpenAi, &format!("model-{index}")))
            .collect();
        assert_eq!(
            rank_routes(&too_many, &requirements(), None),
            Err(ADAPTIVE_ROUTING_RECORD_LABEL)
        );
        assert_eq!(
            rank_routes(
                &[candidate(ProviderKind::OpenAi, "model-a")],
                &requirements(),
                Some("bad class")
            ),
            Err(ADAPTIVE_ROUTING_RECORD_LABEL)
        );
        assert!(is_adaptive_token("workflow:alpha", 128));
        let record = rank_routes(
            &[candidate(ProviderKind::OpenAi, "model-a")],
            &requirements(),
            Some("workflow:alpha"),
        )
        .expect("record");
        assert_eq!(record.workload_class, "workflow:alpha");
        assert!(record.validate().is_ok());
    }

    #[test]
    fn record_validation_refuses_unknown_keys_and_shape_breaks() {
        let record = rank_routes(
            &[candidate(ProviderKind::OpenAi, "model-a")],
            &requirements(),
            None,
        )
        .expect("record");
        let value = serde_json::to_value(&record).expect("json");
        let keys: Vec<&str> = value
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            vec![
                "basis",
                "contract_version",
                "evidence_class",
                "excluded",
                "outcome",
                "ranked",
                "recommended",
                "route_mode",
                "rule_baseline_version",
                "workload_class"
            ]
        );
        let mut extra = value.clone();
        extra
            .as_object_mut()
            .expect("object")
            .insert("note".to_string(), serde_json::json!("canary"));
        assert_eq!(
            AdaptiveRouteRecommendation::parse_json(&extra.to_string()),
            Err(ADAPTIVE_ROUTING_RECORD_LABEL)
        );
        let mut wrong_version = value.clone();
        wrong_version["contract_version"] = serde_json::json!(2);
        assert_eq!(
            AdaptiveRouteRecommendation::parse_json(&wrong_version.to_string()),
            Err(ADAPTIVE_ROUTING_RECORD_LABEL)
        );
        let mut history_basis = value.clone();
        history_basis["basis"] = serde_json::json!("history_based");
        assert_eq!(
            AdaptiveRouteRecommendation::parse_json(&history_basis.to_string()),
            Err(ADAPTIVE_ROUTING_RECORD_LABEL)
        );
        let mut established = value.clone();
        established["evidence_class"] = serde_json::json!("established");
        assert_eq!(
            AdaptiveRouteRecommendation::parse_json(&established.to_string()),
            Err(ADAPTIVE_ROUTING_RECORD_LABEL)
        );
        let mut wrong_rank = value.clone();
        wrong_rank["ranked"][0]["rank"] = serde_json::json!(2);
        assert_eq!(
            AdaptiveRouteRecommendation::parse_json(&wrong_rank.to_string()),
            Err(ADAPTIVE_ROUTING_RECORD_LABEL)
        );
        let mut recommended_mismatch = value.clone();
        recommended_mismatch["recommended"]["model"] = serde_json::json!("other");
        assert_eq!(
            AdaptiveRouteRecommendation::parse_json(&recommended_mismatch.to_string()),
            Err(ADAPTIVE_ROUTING_RECORD_LABEL)
        );
        assert!(
            AdaptiveRouteRecommendation::parse_json(&record.to_json_line().expect("line")).is_ok()
        );
    }
}
