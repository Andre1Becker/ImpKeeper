//! WP11 adaptive route ranking: the deterministic rule baseline (beta D9) and
//! empirical ranking over the WP10 Model Performance Registry with evidence
//! thresholds, uncertainty, cold-start fallback and per-class matched strategy
//! comparison (beta D10, adaptive routing contract 3, ADR 0208/0210/0211). The
//! per-task advisory recommendation over this ranking lives in
//! `adaptive_recommendation`. Ranks only eligible routes from the unchanged
//! WP06 eligibility result; no provider call, network access, clock, database
//! or registry write.

use std::cmp::{Ordering, Reverse};

use impkeeper_core::adaptive_routing::{
    ADAPTIVE_MATCHED_COMPARISON_LABEL, ADAPTIVE_ROUTING_RECORD_LABEL, AdaptiveRouteRecommendation,
    CapacityOrder, EMPIRICAL_SCORING_VERSION, EmpiricalRankingReport, EmpiricalRouteEvidence,
    EmpiricalStrategyKind, EmpiricalStrategyState, ExcludedRoute, MATCHED_COMPARISON_VERSION,
    MAX_ADAPTIVE_ROUTES, MAX_MATCHED_TASKS, MIN_MATCHED_COMPARISON_TASKS, MatchedComparison,
    MatchedObservation, RULE_BASELINE_VERSION, RankedRoute, RankingOutcome, RoutingBasis,
    StrategyVerdict, UNKNOWN_WORKLOAD_CLASS, evidence_strength, is_adaptive_token, usable_evidence,
    valid_workload_class,
};
use impkeeper_core::performance_registry::{
    CalibrationStatus, EvidenceClass, MAX_PERFORMANCE_STALE_AGE_SECONDS, PerformanceRecord,
    PerformanceRegistry,
};
use impkeeper_core::quota::{RouteMode, TelemetryLabel, ThresholdStage};
use impkeeper_core::telemetry::{LabelledCount, LabelledText};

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

fn measured_value(text: &LabelledText) -> Option<&str> {
    if text.label == TelemetryLabel::Measured {
        text.value.as_deref()
    } else {
        None
    }
}

fn calculated_value(count: &LabelledCount) -> Option<u64> {
    if count.label == TelemetryLabel::Calculated {
        count.value
    } else {
        None
    }
}

fn eligible_and_excluded<'a>(
    candidates: &'a [RouteCandidate],
    requirements: &RouteRequirements,
) -> (
    Vec<(&'a RouteCandidate, QuotaEvaluation)>,
    Vec<ExcludedRoute>,
) {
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
    excluded.sort_by(|left, right| excluded_identity(left).cmp(&excluded_identity(right)));
    (eligible, excluded)
}

fn ranked_route(rank: usize, candidate: &RouteCandidate, quota: &QuotaEvaluation) -> RankedRoute {
    RankedRoute {
        rank: rank as u32 + 1,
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
    }
}

/// Ranks the eligible routes of one WP06 eligibility result with the
/// deterministic rule baseline (`RULE_BASELINE_VERSION = 1`), the D9 cold-start
/// path.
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
    let mode = requirements.route_mode;
    let (mut eligible, excluded) = eligible_and_excluded(candidates, requirements);
    eligible.sort_by(|(left, left_quota), (right, right_quota)| {
        rule_key(mode, left, left_quota).cmp(&rule_key(mode, right, right_quota))
    });
    let ranked: Vec<RankedRoute> = eligible
        .iter()
        .enumerate()
        .map(|(index, (candidate, quota))| ranked_route(index, candidate, quota))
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
        empirical_version: EMPIRICAL_SCORING_VERSION,
        workload_class: workload_class.to_string(),
        basis: RoutingBasis::RuleBased,
        evidence_class: EvidenceClass::Unknown,
        route_mode: mode,
        outcome,
        recommended,
        ranked,
        excluded,
    };
    record.validate()?;
    Ok(record)
}

/// The one registry record matching an eligible route: same workload class,
/// measured provider/model/effort/route_mode equal to the route context; among
/// multiple template versions the strongest evidence class, then most samples,
/// then the lexicographically smallest template version wins.
fn matching_record<'a>(
    candidate: &RouteCandidate,
    mode: RouteMode,
    workload_class: &str,
    history: &'a PerformanceRegistry,
) -> Option<&'a PerformanceRecord> {
    let mut best: Option<&'a PerformanceRecord> = None;
    let mut best_key: Option<(u8, u64, &'a str)> = None;
    for record in &history.records {
        if record.workload_class != workload_class {
            continue;
        }
        if measured_value(&record.provider) != Some(candidate.provider.as_str()) {
            continue;
        }
        if measured_value(&record.model) != Some(candidate.model.as_str()) {
            continue;
        }
        let record_effort = match record.effort.label {
            TelemetryLabel::Measured => record.effort.value.as_deref(),
            TelemetryLabel::Unknown => None,
            _ => continue,
        };
        if record_effort != candidate.effort.map(|effort| effort.as_str()) {
            continue;
        }
        if measured_value(&record.route_mode) != Some(mode.as_str()) {
            continue;
        }
        let Some(samples) = calculated_value(&record.samples) else {
            continue;
        };
        let template = measured_value(&record.template_version).unwrap_or("");
        let key = (evidence_strength(record.evidence_class), samples, template);
        let better = match best_key {
            None => true,
            Some((strength, best_samples, best_template)) => {
                key.0 > strength
                    || (key.0 == strength && key.1 > best_samples)
                    || (key.0 == strength && key.1 == best_samples && template < best_template)
            }
        };
        if better {
            best = Some(record);
            best_key = Some(key);
        }
    }
    best
}

fn route_evidence(
    candidate: &RouteCandidate,
    mode: RouteMode,
    record: Option<&PerformanceRecord>,
    class_calibration: CalibrationStatus,
    snapshot_stale: bool,
    strategy_enabled: bool,
) -> EmpiricalRouteEvidence {
    let provider = candidate.provider.as_str().to_string();
    let account_id = candidate.account_id.clone();
    let model = candidate.model.clone();
    let model_version = candidate.model_version.clone();
    let effort = candidate.effort.map(|effort| effort.as_str().to_string());
    let route_class = candidate.route_class.as_str().to_string();
    let route_mode = mode.as_str().to_string();
    let Some(record) = record else {
        return EmpiricalRouteEvidence {
            provider,
            account_id,
            model,
            model_version,
            effort,
            route_class,
            route_mode,
            template_version: None,
            samples: 0,
            successes: 0,
            failures: 0,
            cancelled: 0,
            retries: 0,
            success_rate_percent: None,
            success_rate_lower_percent: None,
            success_rate_upper_percent: None,
            calibration: CalibrationStatus::Unknown,
            evidence_class: EvidenceClass::Unknown,
            used: false,
        };
    };
    let samples = calculated_value(&record.samples).unwrap_or(0);
    let evidence_class = if snapshot_stale && samples > 0 {
        EvidenceClass::Stale
    } else {
        record.evidence_class
    };
    let used = usable_evidence(evidence_class) && strategy_enabled;
    EmpiricalRouteEvidence {
        provider,
        account_id,
        model,
        model_version,
        effort,
        route_class,
        route_mode,
        template_version: measured_value(&record.template_version).map(str::to_string),
        samples,
        successes: calculated_value(&record.successes).unwrap_or(0),
        failures: calculated_value(&record.failures).unwrap_or(0),
        cancelled: calculated_value(&record.cancelled).unwrap_or(0),
        retries: calculated_value(&record.retries).unwrap_or(0),
        success_rate_percent: calculated_value(&record.success_rate_percent),
        success_rate_lower_percent: calculated_value(
            &record.uncertainty.success_rate_lower_percent,
        ),
        success_rate_upper_percent: calculated_value(
            &record.uncertainty.success_rate_upper_percent,
        ),
        calibration: if samples == 0 {
            CalibrationStatus::Unknown
        } else {
            class_calibration
        },
        evidence_class,
        used,
    }
}

/// Empirical ranking over the eligible routes of one WP06 eligibility result
/// with a validated read-only WP10 Model Performance Registry, the injected
/// `captured_at` clock and the per-class `strategy_enabled` gate from the
/// matched comparison (`EMPIRICAL_SCORING_VERSION = 1`).
///
/// `preliminary`, `stale`, `unknown` and aged records never influence the
/// ranking; only `developing`/`established` records order routes. Hard WP06
/// filters still run first, so a strong empirical score never overrides a pin,
/// consent, privacy or disclosure restriction, quota or budget. With no usable
/// history or a disabled strategy the ranking is the rule baseline.
pub fn rank_routes_with_history(
    candidates: &[RouteCandidate],
    requirements: &RouteRequirements,
    workload_class: Option<&str>,
    history: &PerformanceRegistry,
    captured_at: i64,
    strategy_enabled: bool,
) -> Result<AdaptiveRouteRecommendation, &'static str> {
    Ok(rank_routes_with_history_with_report(
        candidates,
        requirements,
        workload_class,
        history,
        captured_at,
        strategy_enabled,
    )?
    .0)
}

/// The read-only empirical evidence report of the same call (validated
/// `EmpiricalRankingReport`), obtained without recomputing the ranking.
pub fn empirical_report(
    candidates: &[RouteCandidate],
    requirements: &RouteRequirements,
    workload_class: Option<&str>,
    history: &PerformanceRegistry,
    captured_at: i64,
    strategy_enabled: bool,
) -> Result<EmpiricalRankingReport, &'static str> {
    Ok(rank_routes_with_history_with_report(
        candidates,
        requirements,
        workload_class,
        history,
        captured_at,
        strategy_enabled,
    )?
    .1)
}

fn rank_routes_with_history_with_report(
    candidates: &[RouteCandidate],
    requirements: &RouteRequirements,
    workload_class: Option<&str>,
    history: &PerformanceRegistry,
    captured_at: i64,
    strategy_enabled: bool,
) -> Result<(AdaptiveRouteRecommendation, EmpiricalRankingReport), &'static str> {
    if candidates.len() > MAX_ADAPTIVE_ROUTES || captured_at < 0 {
        return Err(ADAPTIVE_ROUTING_RECORD_LABEL);
    }
    let workload_class = workload_class.unwrap_or(UNKNOWN_WORKLOAD_CLASS);
    if !valid_workload_class(workload_class) {
        return Err(ADAPTIVE_ROUTING_RECORD_LABEL);
    }
    history
        .validate()
        .map_err(|_| ADAPTIVE_ROUTING_RECORD_LABEL)?;
    let snapshot_stale =
        captured_at.saturating_sub(history.captured_at) > MAX_PERFORMANCE_STALE_AGE_SECONDS;
    let class_calibration = history
        .calibration
        .iter()
        .find(|row| row.workload_class == workload_class)
        .map(|row| row.status)
        .unwrap_or(CalibrationStatus::Unknown);
    let mode = requirements.route_mode;
    let (eligible, excluded) = eligible_and_excluded(candidates, requirements);
    let mut planned: Vec<(&RouteCandidate, QuotaEvaluation, EmpiricalRouteEvidence)> = eligible
        .into_iter()
        .map(|(candidate, quota)| {
            let record = matching_record(candidate, mode, workload_class, history);
            let evidence = route_evidence(
                candidate,
                mode,
                record,
                class_calibration,
                snapshot_stale,
                strategy_enabled,
            );
            (candidate, quota, evidence)
        })
        .collect();
    if planned.iter().any(|(_, _, evidence)| evidence.used) {
        planned.sort_by(
            |(left, left_quota, left_evidence), (right, right_quota, right_evidence)| {
                right_evidence
                    .used
                    .cmp(&left_evidence.used)
                    .then_with(|| {
                        if left_evidence.used && right_evidence.used {
                            (
                                Reverse(left_evidence.success_rate_lower_percent.unwrap_or(0)),
                                Reverse(left_evidence.success_rate_percent.unwrap_or(0)),
                                Reverse(left_evidence.samples),
                            )
                                .cmp(&(
                                    Reverse(right_evidence.success_rate_lower_percent.unwrap_or(0)),
                                    Reverse(right_evidence.success_rate_percent.unwrap_or(0)),
                                    Reverse(right_evidence.samples),
                                ))
                        } else {
                            Ordering::Equal
                        }
                    })
                    .then_with(|| {
                        rule_key(mode, left, left_quota).cmp(&rule_key(mode, right, right_quota))
                    })
            },
        );
    } else {
        planned.sort_by(|(left, left_quota, _), (right, right_quota, _)| {
            rule_key(mode, left, left_quota).cmp(&rule_key(mode, right, right_quota))
        });
    }
    let total = planned.len();
    let used_count = planned
        .iter()
        .filter(|(_, _, evidence)| evidence.used)
        .count();
    let (basis, evidence_class) = if total == 0 {
        (RoutingBasis::RuleBased, EvidenceClass::Unknown)
    } else if used_count > 0 {
        let weakest = planned
            .iter()
            .filter(|(_, _, evidence)| evidence.used)
            .map(|(_, _, evidence)| evidence.evidence_class)
            .min_by_key(|class| evidence_strength(*class))
            .unwrap_or(EvidenceClass::Unknown);
        let basis = if used_count == total {
            RoutingBasis::HistoryBased
        } else {
            RoutingBasis::Mixed
        };
        (basis, weakest)
    } else {
        let strongest = planned
            .iter()
            .map(|(_, _, evidence)| evidence.evidence_class)
            .max_by_key(|class| evidence_strength(*class))
            .unwrap_or(EvidenceClass::Unknown);
        (RoutingBasis::RuleBased, strongest)
    };
    let any_usable = planned
        .iter()
        .any(|(_, _, evidence)| usable_evidence(evidence.evidence_class));
    let any_preliminary = planned
        .iter()
        .any(|(_, _, evidence)| evidence.evidence_class == EvidenceClass::Preliminary);
    let any_stale = planned
        .iter()
        .any(|(_, _, evidence)| evidence.evidence_class == EvidenceClass::Stale);
    let strategy = if any_usable {
        if strategy_enabled {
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
    let mut report_routes: Vec<EmpiricalRouteEvidence> = planned
        .iter()
        .map(|(_, _, evidence)| evidence.clone())
        .collect();
    report_routes.sort_by(|left, right| {
        (
            left.provider.as_str(),
            left.account_id.as_str(),
            left.model.as_str(),
            left.model_version.as_str(),
            left.effort.as_deref().unwrap_or(""),
            left.route_class.as_str(),
            left.route_mode.as_str(),
        )
            .cmp(&(
                right.provider.as_str(),
                right.account_id.as_str(),
                right.model.as_str(),
                right.model_version.as_str(),
                right.effort.as_deref().unwrap_or(""),
                right.route_class.as_str(),
                right.route_mode.as_str(),
            ))
    });
    let report_evidence = report_routes
        .iter()
        .map(|entry| entry.evidence_class)
        .max_by_key(|class| evidence_strength(*class))
        .unwrap_or(EvidenceClass::Unknown);
    let report = EmpiricalRankingReport {
        contract_version: impkeeper_core::ADAPTIVE_ROUTING_CONTRACT_VERSION,
        empirical_version: EMPIRICAL_SCORING_VERSION,
        workload_class: workload_class.to_string(),
        captured_at,
        strategy_enabled,
        strategy,
        evidence_class: report_evidence,
        routes: report_routes,
    };
    report.validate()?;
    let ranked: Vec<RankedRoute> = planned
        .iter()
        .enumerate()
        .map(|(index, (candidate, quota, _))| ranked_route(index, candidate, quota))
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
        empirical_version: EMPIRICAL_SCORING_VERSION,
        workload_class: workload_class.to_string(),
        basis,
        evidence_class,
        route_mode: mode,
        outcome,
        recommended,
        ranked,
        excluded,
    };
    record.validate()?;
    Ok((record, report))
}

/// Compares the rules strategy and the empirical strategy on one matched task
/// set of exactly one workload class (`MATCHED_COMPARISON_VERSION = 1`).
/// Cold starts must agree (the empirical strategy falls back to rules there);
/// a divergence, a foreign workload class, a duplicate task id or more than
/// `MAX_MATCHED_TASKS` observations fail closed with
/// `adaptive_matched_comparison`. A losing strategy is disabled for the class.
pub fn compare_matched_strategies(
    workload_class: &str,
    observations: &[MatchedObservation],
    evidence_class: EvidenceClass,
) -> Result<MatchedComparison, &'static str> {
    if !valid_workload_class(workload_class) || observations.len() > MAX_MATCHED_TASKS {
        return Err(ADAPTIVE_MATCHED_COMPARISON_LABEL);
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut successes = 0u64;
    let mut failures = 0u64;
    let mut divergences = 0u64;
    let mut cold_starts = 0u64;
    let mut rules_successes = 0u64;
    let mut empirical_successes = 0u64;
    for observation in observations {
        if !is_adaptive_token(&observation.task_id, 128)
            || observation.workload_class != workload_class
            || seen.contains(&observation.task_id.as_str())
        {
            return Err(ADAPTIVE_MATCHED_COMPARISON_LABEL);
        }
        seen.push(observation.task_id.as_str());
        if observation.cold_start && observation.rules_succeeded != observation.empirical_succeeded
        {
            return Err(ADAPTIVE_MATCHED_COMPARISON_LABEL);
        }
        if observation.rules_succeeded {
            rules_successes += 1;
        }
        if observation.empirical_succeeded {
            empirical_successes += 1;
        }
        if observation.cold_start {
            cold_starts += 1;
        } else if observation.rules_succeeded && observation.empirical_succeeded {
            successes += 1;
        } else if !observation.rules_succeeded && !observation.empirical_succeeded {
            failures += 1;
        } else {
            divergences += 1;
        }
    }
    let matched_tasks = observations.len() as u64;
    let percent = |count: u64| -> Option<u64> {
        if matched_tasks == 0 {
            None
        } else {
            Some((u128::from(count) * 100 / u128::from(matched_tasks)) as u64)
        }
    };
    let non_cold = matched_tasks - cold_starts;
    let verdict = if non_cold < MIN_MATCHED_COMPARISON_TASKS {
        StrategyVerdict::Insufficient
    } else if empirical_successes > rules_successes {
        StrategyVerdict::EmpiricalBetter
    } else if empirical_successes < rules_successes {
        StrategyVerdict::RulesBetter
    } else {
        StrategyVerdict::Tie
    };
    let empirical_strategy = match verdict {
        StrategyVerdict::EmpiricalBetter => EmpiricalStrategyState::Enabled,
        StrategyVerdict::RulesBetter => EmpiricalStrategyState::DisabledLosingRules,
        StrategyVerdict::Tie | StrategyVerdict::Insufficient => {
            EmpiricalStrategyState::RulesBaseline
        }
    };
    let comparison = MatchedComparison {
        contract_version: impkeeper_core::ADAPTIVE_ROUTING_CONTRACT_VERSION,
        comparison_version: MATCHED_COMPARISON_VERSION,
        workload_class: workload_class.to_string(),
        matched_tasks,
        successes,
        failures,
        divergences,
        cold_starts,
        rules_successes,
        empirical_successes,
        rules_success_percent: percent(rules_successes),
        empirical_success_percent: percent(empirical_successes),
        evidence_class,
        verdict,
        empirical_strategy,
    };
    comparison.validate()?;
    Ok(comparison)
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
                "empirical_version",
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
        wrong_version["contract_version"] = serde_json::json!(4);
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
        established["basis"] = serde_json::json!("history_based");
        assert!(
            AdaptiveRouteRecommendation::parse_json(&established.to_string()).is_ok(),
            "history_based with established evidence is a valid v2 record"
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

    fn cost_empty() -> impkeeper_core::telemetry::CostUsageReport {
        impkeeper_core::telemetry::CostUsageReport {
            buckets: Vec::new(),
            records_by_label: impkeeper_core::telemetry::TELEMETRY_LABEL_ORDER
                .iter()
                .map(|label| impkeeper_core::telemetry::LabelRecordCount {
                    label: *label,
                    records: 0,
                })
                .collect(),
        }
    }

    fn text(value: Option<&str>) -> impkeeper_core::telemetry::LabelledText {
        match value {
            Some(value) => impkeeper_core::telemetry::LabelledText::measured(value),
            None => impkeeper_core::telemetry::LabelledText::unknown(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn perf_record(
        class: &str,
        template: Option<&str>,
        provider: &str,
        model: &str,
        effort: Option<&str>,
        route_mode: &str,
        samples: u64,
        successes: u64,
        evidence_class: EvidenceClass,
    ) -> PerformanceRecord {
        let (rate, lower, upper) = match (successes * 100).checked_div(samples) {
            None => (None, None, None),
            Some(rate) => {
                let (lower, upper) = impkeeper_core::performance_registry::wilson_interval_percent(
                    successes, samples,
                )
                .expect("bounds");
                (Some(rate), Some(lower), Some(upper))
            }
        };
        PerformanceRecord {
            workload_class: class.into(),
            template_version: text(template),
            provider: impkeeper_core::telemetry::LabelledText::measured(provider),
            model: impkeeper_core::telemetry::LabelledText::measured(model),
            effort: text(effort),
            route_mode: impkeeper_core::telemetry::LabelledText::measured(route_mode),
            samples: impkeeper_core::telemetry::LabelledCount::calculated(samples),
            successes: impkeeper_core::telemetry::LabelledCount::calculated(successes),
            partial_results: impkeeper_core::telemetry::LabelledCount::calculated(0),
            failures: impkeeper_core::telemetry::LabelledCount::calculated(samples - successes),
            cancelled: impkeeper_core::telemetry::LabelledCount::calculated(0),
            in_progress: impkeeper_core::telemetry::LabelledCount::calculated(0),
            attempts: impkeeper_core::telemetry::LabelledCount::calculated(samples),
            retries: impkeeper_core::telemetry::LabelledCount::calculated(0),
            elapsed_seconds: impkeeper_core::telemetry::LabelledCount::unknown(),
            success_rate_percent: match rate {
                Some(value) => impkeeper_core::telemetry::LabelledCount::calculated(value),
                None => impkeeper_core::telemetry::LabelledCount::unknown(),
            },
            uncertainty: impkeeper_core::performance_registry::PerformanceUncertainty {
                success_rate_lower_percent: match lower {
                    Some(value) => impkeeper_core::telemetry::LabelledCount::calculated(value),
                    None => impkeeper_core::telemetry::LabelledCount::unknown(),
                },
                success_rate_upper_percent: match upper {
                    Some(value) => impkeeper_core::telemetry::LabelledCount::calculated(value),
                    None => impkeeper_core::telemetry::LabelledCount::unknown(),
                },
            },
            evidence_class,
            cost: cost_empty(),
        }
    }

    fn calibration_row(
        class: &str,
        state: Option<bool>,
    ) -> impkeeper_core::performance_registry::PerformanceCalibrationRow {
        use impkeeper_core::performance_registry::CalibrationStatus;
        use impkeeper_core::performance_registry::PerformanceCalibrationRow;
        use impkeeper_core::telemetry::LabelledCount;
        match state {
            None => PerformanceCalibrationRow {
                workload_class: class.into(),
                estimated_success_percent: LabelledCount::unknown(),
                observed_success_percent: LabelledCount::unknown(),
                error_percent_points: LabelledCount::unknown(),
                status: CalibrationStatus::Unknown,
                estimation_samples: LabelledCount::calculated(0),
                held_out_samples: LabelledCount::calculated(0),
            },
            Some(calibrated) => {
                let (estimated, observed): (u64, u64) =
                    if calibrated { (80, 80) } else { (90, 50) };
                let error = estimated.abs_diff(observed);
                PerformanceCalibrationRow {
                    workload_class: class.into(),
                    estimated_success_percent: LabelledCount::calculated(estimated),
                    observed_success_percent: LabelledCount::calculated(observed),
                    error_percent_points: LabelledCount::calculated(error),
                    status: if calibrated {
                        CalibrationStatus::Calibrated
                    } else {
                        CalibrationStatus::Miscalibrated
                    },
                    estimation_samples: LabelledCount::calculated(10),
                    held_out_samples: LabelledCount::calculated(10),
                }
            }
        }
    }

    fn registry(
        captured_at: i64,
        mut records: Vec<PerformanceRecord>,
        calibration: Vec<impkeeper_core::performance_registry::PerformanceCalibrationRow>,
    ) -> PerformanceRegistry {
        records.sort_by_key(|record| {
            (
                record.workload_class.clone(),
                record.template_version.value.clone(),
                record.provider.value.clone(),
                record.model.value.clone(),
                record.effort.value.clone(),
                record.route_mode.value.clone(),
            )
        });
        let registry = PerformanceRegistry {
            contract_version: impkeeper_core::TELEMETRY_CONTRACT_VERSION,
            project_id: "project-a".into(),
            captured_at,
            held_out_start: 10,
            records,
            calibration,
            truncated: false,
        };
        registry.validate().expect("valid fixture registry");
        registry
    }

    fn automatic() -> RouteRequirements {
        RouteRequirements::default()
    }

    #[test]
    fn empirical_ranking_uses_established_history_and_reports_uncertainty() {
        let mut preferred = candidate(ProviderKind::OpenAi, "model-a");
        preferred.quality_tier = 4;
        preferred.cost_micros = 300;
        let mut rule_top = candidate(ProviderKind::Anthropic, "model-b");
        rule_top.quality_tier = 5;
        rule_top.cost_micros = 500;
        let candidates = vec![rule_top.clone(), preferred.clone()];
        // Rule baseline prefers model-b (higher quality tier).
        let rules =
            rank_routes(&candidates, &automatic(), Some("workflow:coding")).expect("rule record");
        assert_eq!(rules.ranked[0].model, "model-b");
        assert_eq!(rules.basis, RoutingBasis::RuleBased);
        assert_eq!(rules.evidence_class, EvidenceClass::Unknown);

        let history = registry(
            1_000,
            vec![
                perf_record(
                    "workflow:coding",
                    Some("v1"),
                    "openai",
                    "model-a",
                    Some("medium"),
                    "automatic",
                    30,
                    28,
                    EvidenceClass::Established,
                ),
                perf_record(
                    "workflow:coding",
                    Some("v1"),
                    "anthropic",
                    "model-b",
                    Some("medium"),
                    "automatic",
                    10,
                    5,
                    EvidenceClass::Developing,
                ),
            ],
            vec![calibration_row("workflow:coding", Some(true))],
        );
        let record = rank_routes_with_history(
            &candidates,
            &automatic(),
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("empirical record");
        assert_eq!(record.basis, RoutingBasis::HistoryBased);
        assert_eq!(record.evidence_class, EvidenceClass::Developing);
        assert_eq!(record.ranked[0].model, "model-a");
        assert_eq!(record.ranked[1].model, "model-b");
        assert_eq!(record.ranked[0].rank, 1);
        // Deterministic in any input order.
        assert_eq!(
            rank_routes_with_history(
                &[preferred, rule_top],
                &automatic(),
                Some("workflow:coding"),
                &history,
                1_000,
                true,
            )
            .expect("record"),
            record
        );
        // Report entries carry samples, outcomes, Wilson bounds and nulls.
        let report = EmpiricalRankingReport {
            contract_version: impkeeper_core::ADAPTIVE_ROUTING_CONTRACT_VERSION,
            empirical_version: EMPIRICAL_SCORING_VERSION,
            workload_class: "workflow:coding".into(),
            captured_at: 1_000,
            strategy_enabled: true,
            strategy: EmpiricalStrategyKind::Applied,
            evidence_class: EvidenceClass::Established,
            routes: vec![
                EmpiricalRouteEvidence {
                    provider: "anthropic".into(),
                    account_id: "acct-a".into(),
                    model: "model-b".into(),
                    model_version: "v1".into(),
                    effort: Some("medium".into()),
                    route_class: "official".into(),
                    route_mode: "automatic".into(),
                    template_version: Some("v1".into()),
                    samples: 10,
                    successes: 5,
                    failures: 5,
                    cancelled: 0,
                    retries: 0,
                    success_rate_percent: Some(50),
                    success_rate_lower_percent: Some(
                        impkeeper_core::performance_registry::wilson_interval_percent(5, 10)
                            .expect("bounds")
                            .0,
                    ),
                    success_rate_upper_percent: Some(
                        impkeeper_core::performance_registry::wilson_interval_percent(5, 10)
                            .expect("bounds")
                            .1,
                    ),
                    calibration: CalibrationStatus::Calibrated,
                    evidence_class: EvidenceClass::Developing,
                    used: true,
                },
                EmpiricalRouteEvidence {
                    provider: "openai".into(),
                    account_id: "acct-a".into(),
                    model: "model-a".into(),
                    model_version: "v1".into(),
                    effort: Some("medium".into()),
                    route_class: "official".into(),
                    route_mode: "automatic".into(),
                    template_version: Some("v1".into()),
                    samples: 30,
                    successes: 28,
                    failures: 2,
                    cancelled: 0,
                    retries: 0,
                    success_rate_percent: Some(93),
                    success_rate_lower_percent: Some(
                        impkeeper_core::performance_registry::wilson_interval_percent(28, 30)
                            .expect("bounds")
                            .0,
                    ),
                    success_rate_upper_percent: Some(
                        impkeeper_core::performance_registry::wilson_interval_percent(28, 30)
                            .expect("bounds")
                            .1,
                    ),
                    calibration: CalibrationStatus::Calibrated,
                    evidence_class: EvidenceClass::Established,
                    used: true,
                },
            ],
        };
        assert!(report.validate().is_ok());
        assert!(report.to_json_line().is_ok());
    }

    #[test]
    fn empirical_ranking_keeps_routes_differing_only_by_route_class_or_account_distinct() {
        let official = candidate(ProviderKind::OpenAi, "model-a");
        let mut experimental = candidate(ProviderKind::OpenAi, "model-a");
        experimental.route_class = RouteClass::Experimental;
        experimental.experimental_opted_in = true;
        let mut other_account = candidate(ProviderKind::OpenAi, "model-a");
        other_account.account_id = "acct-b".into();
        let candidates = vec![official, experimental, other_account];
        let history = registry(
            1_000,
            vec![perf_record(
                "workflow:coding",
                Some("v1"),
                "openai",
                "model-a",
                Some("medium"),
                "automatic",
                30,
                28,
                EvidenceClass::Established,
            )],
            vec![calibration_row("workflow:coding", Some(true))],
        );
        // Three eligible routes share provider, model, model version, effort
        // and route mode; the rule path keeps them distinct.
        let rules =
            rank_routes(&candidates, &automatic(), Some("workflow:coding")).expect("rule record");
        assert_eq!(rules.ranked.len(), 3);
        // The empirical call must not abort on a 4-tuple report identity: the
        // report identity is the six-field route identity plus route_mode.
        let record = rank_routes_with_history(
            &candidates,
            &automatic(),
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("empirical record");
        assert_eq!(record.ranked.len(), 3);
        assert_eq!(record.basis, RoutingBasis::HistoryBased);
        let report = empirical_report(
            &candidates,
            &automatic(),
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("empirical report");
        assert_eq!(report.routes.len(), 3);
        let identities: Vec<(&str, &str, &str, &str)> = report
            .routes
            .iter()
            .map(|entry| {
                (
                    entry.account_id.as_str(),
                    entry.model_version.as_str(),
                    entry.route_class.as_str(),
                    entry.route_mode.as_str(),
                )
            })
            .collect();
        assert_eq!(
            identities,
            vec![
                ("acct-a", "v1", "experimental", "automatic"),
                ("acct-a", "v1", "official", "automatic"),
                ("acct-b", "v1", "official", "automatic"),
            ]
        );
        assert!(report.routes.iter().all(|entry| entry.used));
        assert!(report.validate().is_ok());
    }

    #[test]
    fn sparse_stale_and_aged_history_stay_at_rules_with_fresh_positive_control() {
        let mut preferred = candidate(ProviderKind::OpenAi, "model-a");
        preferred.quality_tier = 4;
        let mut rule_top = candidate(ProviderKind::Anthropic, "model-b");
        rule_top.quality_tier = 5;
        let candidates = vec![rule_top, preferred];
        let rules =
            rank_routes(&candidates, &automatic(), Some("workflow:coding")).expect("rule record");
        assert_eq!(rules.ranked[0].model, "model-b");

        // Sparse (< 5 samples) stays at the rule ordering with preliminary.
        let sparse = registry(
            1_000,
            vec![perf_record(
                "workflow:coding",
                Some("v1"),
                "openai",
                "model-a",
                Some("medium"),
                "automatic",
                3,
                3,
                EvidenceClass::Preliminary,
            )],
            vec![calibration_row("workflow:coding", None)],
        );
        let record = rank_routes_with_history(
            &candidates,
            &automatic(),
            Some("workflow:coding"),
            &sparse,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(record.basis, RoutingBasis::RuleBased);
        assert_eq!(record.evidence_class, EvidenceClass::Preliminary);
        assert_eq!(record.ranked, rules.ranked);

        // A fresh snapshot with established evidence reorders (positive control).
        let fresh = registry(
            1_000,
            vec![perf_record(
                "workflow:coding",
                Some("v1"),
                "openai",
                "model-a",
                Some("medium"),
                "automatic",
                30,
                30,
                EvidenceClass::Established,
            )],
            vec![calibration_row("workflow:coding", Some(true))],
        );
        let fresh_record = rank_routes_with_history(
            &candidates,
            &automatic(),
            Some("workflow:coding"),
            &fresh,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(fresh_record.basis, RoutingBasis::Mixed);
        assert_eq!(fresh_record.evidence_class, EvidenceClass::Established);
        assert_eq!(fresh_record.ranked[0].model, "model-a");

        // An aged snapshot (injected clock past the stale age) is ignored.
        let aged = rank_routes_with_history(
            &candidates,
            &automatic(),
            Some("workflow:coding"),
            &fresh,
            1_000 + impkeeper_core::performance_registry::MAX_PERFORMANCE_STALE_AGE_SECONDS + 1,
            true,
        )
        .expect("record");
        assert_eq!(aged.ranked, rules.ranked);
        assert_eq!(aged.basis, RoutingBasis::RuleBased);
        assert_eq!(aged.evidence_class, EvidenceClass::Stale);

        // A record explicitly classified stale is ignored on the fresh clock.
        let stale = registry(
            1_000,
            vec![perf_record(
                "workflow:coding",
                Some("v1"),
                "openai",
                "model-a",
                Some("medium"),
                "automatic",
                30,
                30,
                EvidenceClass::Stale,
            )],
            vec![calibration_row("workflow:coding", None)],
        );
        let stale_record = rank_routes_with_history(
            &candidates,
            &automatic(),
            Some("workflow:coding"),
            &stale,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(stale_record.basis, RoutingBasis::RuleBased);
        assert_eq!(stale_record.evidence_class, EvidenceClass::Stale);
        assert_eq!(stale_record.ranked, rules.ranked);

        // Empty registry is the identical D9 cold-start record.
        let empty = registry(1_000, Vec::new(), Vec::new());
        let cold = rank_routes_with_history(
            &candidates,
            &automatic(),
            Some("workflow:coding"),
            &empty,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(cold.basis, RoutingBasis::RuleBased);
        assert_eq!(cold.evidence_class, EvidenceClass::Unknown);
        assert_eq!(cold.ranked, rules.ranked);
    }

    #[test]
    fn strong_empirical_score_never_overrides_pin_consent_privacy_disclosure_budget_or_quota() {
        let allowed = candidate(ProviderKind::OpenAi, "allowed");
        let mut strong = candidate(ProviderKind::Anthropic, "strong");
        strong.quality_tier = 5;
        strong.cost_micros = 500;
        let strong_record = |class: &str| {
            perf_record(
                class,
                Some("v1"),
                "anthropic",
                "strong",
                Some("medium"),
                "automatic",
                30,
                30,
                EvidenceClass::Established,
            )
        };
        let history = registry(
            1_000,
            vec![strong_record("workflow:coding")],
            vec![calibration_row("workflow:coding", Some(true))],
        );

        // Consent: refused strong route never ranks; allowing value ranks it.
        let mut unconsented = strong.clone();
        unconsented.consented = false;
        let record = rank_routes_with_history(
            &[allowed.clone(), unconsented],
            &automatic(),
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(record.ranked.len(), 1);
        assert_eq!(record.ranked[0].model, "allowed");
        assert_eq!(record.excluded[0].model, "strong");
        assert_eq!(
            record.excluded[0].reasons,
            vec!["consent_required".to_string()]
        );
        let control = rank_routes_with_history(
            &[allowed.clone(), strong.clone()],
            &automatic(),
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(control.ranked[0].model, "strong");
        assert_eq!(control.basis, RoutingBasis::Mixed);

        // Privacy: local_only excludes the external strong route; control ranks it.
        let mut local_req = automatic();
        local_req.policy = ProjectPolicy::LocalOnly;
        let mut local = candidate(ProviderKind::OllamaLocal, "local");
        local.external = false;
        let record = rank_routes_with_history(
            &[local.clone(), strong.clone()],
            &local_req,
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(record.ranked.len(), 1);
        assert_eq!(record.excluded[0].model, "strong");
        assert_eq!(
            record.excluded[0].reasons,
            vec!["policy_local_only".to_string()]
        );
        let control = rank_routes_with_history(
            &[local, strong.clone()],
            &automatic(),
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("record");
        assert!(control.ranked.iter().any(|route| route.model == "strong"));

        // Disclosure: refused strong route stays excluded; control ranks it.
        let mut refused = strong.clone();
        refused.disclosure_refused = true;
        let record = rank_routes_with_history(
            &[allowed.clone(), refused],
            &automatic(),
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(record.ranked[0].model, "allowed");
        assert_eq!(
            record.excluded[0].reasons,
            vec!["disclosure_not_allowed".to_string()]
        );
        let disclosure_control = rank_routes_with_history(
            &[allowed.clone(), strong.clone()],
            &automatic(),
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(disclosure_control.ranked[0].model, "strong");

        // Quota: an exhausted strong route stays excluded; the fresh quota ranks it.
        let mut exhausted = strong.clone();
        exhausted.quota = QuotaState::reported(100, 100, None);
        let record = rank_routes_with_history(
            &[allowed.clone(), exhausted],
            &automatic(),
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(record.ranked.len(), 1);
        assert_eq!(record.ranked[0].model, "allowed");
        assert_eq!(
            record.excluded[0].reasons,
            vec!["quota_exhausted".to_string()]
        );
        let quota_control = rank_routes_with_history(
            &[allowed.clone(), strong.clone()],
            &automatic(),
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(quota_control.ranked[0].model, "strong");

        // Budget: the strong route costs more than the remaining budget.
        let mut tight = automatic();
        tight.budget_remaining_micros = 400;
        let record = rank_routes_with_history(
            &[allowed.clone(), strong.clone()],
            &tight,
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(record.ranked.len(), 1);
        assert_eq!(
            record.excluded[0].reasons,
            vec!["budget_insufficient".to_string()]
        );
        let mut wide = automatic();
        wide.budget_remaining_micros = 600;
        let control = rank_routes_with_history(
            &[allowed.clone(), strong.clone()],
            &wide,
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(control.ranked[0].model, "strong");

        // Pin: pinned mode keeps the pinned route; control ranks the strong one.
        let mut pinned = automatic();
        pinned.route_mode = RouteMode::Pinned;
        pinned.pinned_provider = Some(ProviderKind::OpenAi);
        pinned.pinned_model = Some("allowed".into());
        let record = rank_routes_with_history(
            &[allowed.clone(), strong.clone()],
            &pinned,
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(record.ranked.len(), 1);
        assert_eq!(record.ranked[0].model, "allowed");
        assert_eq!(
            record.excluded[0].reasons,
            vec!["pinned_mismatch".to_string()]
        );
        let pin_control = rank_routes_with_history(
            &[allowed, strong],
            &automatic(),
            Some("workflow:coding"),
            &history,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(pin_control.ranked[0].model, "strong");
    }

    #[test]
    fn evidence_context_mismatch_yields_no_history_and_template_pick_is_deterministic() {
        let mut preferred = candidate(ProviderKind::OpenAi, "model-a");
        preferred.quality_tier = 4;
        let mut rule_top = candidate(ProviderKind::Anthropic, "model-b");
        rule_top.quality_tier = 5;
        let candidates = vec![rule_top, preferred];

        // Record for another route mode never matches the automatic request.
        let other_mode = registry(
            1_000,
            vec![perf_record(
                "workflow:coding",
                Some("v1"),
                "openai",
                "model-a",
                Some("medium"),
                "quality",
                30,
                30,
                EvidenceClass::Established,
            )],
            vec![calibration_row("workflow:coding", Some(true))],
        );
        let automatic_record = rank_routes_with_history(
            &candidates,
            &automatic(),
            Some("workflow:coding"),
            &other_mode,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(automatic_record.basis, RoutingBasis::RuleBased);
        assert_eq!(automatic_record.evidence_class, EvidenceClass::Unknown);
        // Positive control: the matching mode reads the same record.
        let mut quality = automatic();
        quality.route_mode = RouteMode::Quality;
        let quality_record = rank_routes_with_history(
            &candidates,
            &quality,
            Some("workflow:coding"),
            &other_mode,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(quality_record.basis, RoutingBasis::Mixed);
        assert_eq!(quality_record.evidence_class, EvidenceClass::Established);

        // Record for another effort or another workload class does not match.
        let other_effort = registry(
            1_000,
            vec![perf_record(
                "workflow:coding",
                Some("v1"),
                "openai",
                "model-a",
                Some("low"),
                "automatic",
                30,
                30,
                EvidenceClass::Established,
            )],
            vec![calibration_row("workflow:coding", Some(true))],
        );
        let record = rank_routes_with_history(
            &candidates,
            &automatic(),
            Some("workflow:coding"),
            &other_effort,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(record.basis, RoutingBasis::RuleBased);
        let other_class = rank_routes_with_history(
            &candidates,
            &automatic(),
            Some("workflow:research"),
            &other_effort,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(other_class.basis, RoutingBasis::RuleBased);
        assert_eq!(other_class.evidence_class, EvidenceClass::Unknown);

        // Two template versions: strongest evidence wins, deterministic.
        let versions = registry(
            1_000,
            vec![
                perf_record(
                    "workflow:coding",
                    Some("v1"),
                    "openai",
                    "model-a",
                    Some("medium"),
                    "automatic",
                    5,
                    5,
                    EvidenceClass::Developing,
                ),
                perf_record(
                    "workflow:coding",
                    Some("v2"),
                    "openai",
                    "model-a",
                    Some("medium"),
                    "automatic",
                    25,
                    25,
                    EvidenceClass::Established,
                ),
            ],
            vec![calibration_row("workflow:coding", Some(true))],
        );
        let record = rank_routes_with_history(
            &candidates,
            &automatic(),
            Some("workflow:coding"),
            &versions,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(record.basis, RoutingBasis::Mixed);
        assert_eq!(record.evidence_class, EvidenceClass::Established);
        assert_eq!(record.ranked[0].model, "model-a");
    }

    #[test]
    fn matched_comparison_enables_a_winner_and_disables_a_loser() {
        let observation =
            |id: &str, class: &str, cold: bool, rules: bool, empirical: bool| MatchedObservation {
                task_id: id.into(),
                workload_class: class.into(),
                cold_start: cold,
                rules_succeeded: rules,
                empirical_succeeded: empirical,
            };
        let winning = vec![
            observation("t1", "workflow:coding", false, true, true),
            observation("t2", "workflow:coding", false, true, true),
            observation("t3", "workflow:coding", false, true, true),
            observation("t4", "workflow:coding", false, false, false),
            observation("t5", "workflow:coding", false, false, true),
            observation("t6", "workflow:coding", true, true, true),
        ];
        let win =
            compare_matched_strategies("workflow:coding", &winning, EvidenceClass::Established)
                .expect("comparison");
        assert_eq!(win.matched_tasks, 6);
        assert_eq!(win.successes, 3);
        assert_eq!(win.failures, 1);
        assert_eq!(win.divergences, 1);
        assert_eq!(win.cold_starts, 1);
        assert_eq!(win.rules_successes, 4);
        assert_eq!(win.empirical_successes, 5);
        assert_eq!(win.rules_success_percent, Some(66));
        assert_eq!(win.empirical_success_percent, Some(83));
        assert_eq!(win.verdict, StrategyVerdict::EmpiricalBetter);
        assert_eq!(win.empirical_strategy, EmpiricalStrategyState::Enabled);
        assert!(win.validate().is_ok());

        let losing = vec![
            observation("t1", "workflow:research", false, true, true),
            observation("t2", "workflow:research", false, true, true),
            observation("t3", "workflow:research", false, true, true),
            observation("t4", "workflow:research", false, false, false),
            observation("t5", "workflow:research", false, true, false),
            observation("t6", "workflow:research", true, false, false),
        ];
        let loss =
            compare_matched_strategies("workflow:research", &losing, EvidenceClass::Established)
                .expect("comparison");
        assert_eq!(loss.rules_successes, 4);
        assert_eq!(loss.empirical_successes, 3);
        assert_eq!(loss.verdict, StrategyVerdict::RulesBetter);
        assert_eq!(
            loss.empirical_strategy,
            EmpiricalStrategyState::DisabledLosingRules
        );
        // A loser disables the empirical strategy even with established history;
        // the enabling control reorders (non-vacuous both ways).
        let mut preferred = candidate(ProviderKind::OpenAi, "model-a");
        preferred.quality_tier = 4;
        let mut rule_top = candidate(ProviderKind::Anthropic, "model-b");
        rule_top.quality_tier = 5;
        let candidates = vec![rule_top, preferred];
        let history = registry(
            1_000,
            vec![perf_record(
                "workflow:research",
                Some("v1"),
                "openai",
                "model-a",
                Some("medium"),
                "automatic",
                30,
                30,
                EvidenceClass::Established,
            )],
            vec![calibration_row("workflow:research", Some(true))],
        );
        let disabled = rank_routes_with_history(
            &candidates,
            &automatic(),
            Some("workflow:research"),
            &history,
            1_000,
            loss.empirical_strategy == EmpiricalStrategyState::Enabled,
        )
        .expect("record");
        assert_eq!(disabled.basis, RoutingBasis::RuleBased);
        assert_eq!(disabled.evidence_class, EvidenceClass::Established);
        assert_eq!(disabled.ranked[0].model, "model-b");
        let enabled = rank_routes_with_history(
            &candidates,
            &automatic(),
            Some("workflow:research"),
            &history,
            1_000,
            win.empirical_strategy == EmpiricalStrategyState::Enabled,
        )
        .expect("record");
        assert_eq!(enabled.basis, RoutingBasis::Mixed);
        assert_eq!(enabled.ranked[0].model, "model-a");

        // Tie and insufficient evidence keep the rules baseline.
        let mut tie_observations = Vec::new();
        for index in 0..5 {
            tie_observations.push(observation(
                &format!("tie-{index}"),
                "workflow:tie",
                false,
                index < 3,
                index < 3,
            ));
        }
        let tie = compare_matched_strategies(
            "workflow:tie",
            &tie_observations,
            EvidenceClass::Developing,
        )
        .expect("comparison");
        assert_eq!(tie.verdict, StrategyVerdict::Tie);
        assert_eq!(
            tie.empirical_strategy,
            EmpiricalStrategyState::RulesBaseline
        );

        let short = vec![
            observation("s1", "workflow:short", false, true, true),
            observation("s2", "workflow:short", false, true, false),
        ];
        let insufficient =
            compare_matched_strategies("workflow:short", &short, EvidenceClass::Developing)
                .expect("comparison");
        assert_eq!(insufficient.verdict, StrategyVerdict::Insufficient);
        assert_eq!(
            insufficient.empirical_strategy,
            EmpiricalStrategyState::RulesBaseline
        );
        let empty = compare_matched_strategies("workflow:none", &[], EvidenceClass::Unknown)
            .expect("comparison");
        assert_eq!(empty.verdict, StrategyVerdict::Insufficient);
        assert_eq!(empty.rules_success_percent, None);
    }

    #[test]
    fn matched_comparison_refuses_foreign_classes_cold_start_divergence_and_duplicates() {
        let observation =
            |id: &str, class: &str, cold: bool, rules: bool, empirical: bool| MatchedObservation {
                task_id: id.into(),
                workload_class: class.into(),
                cold_start: cold,
                rules_succeeded: rules,
                empirical_succeeded: empirical,
            };
        // Mixed workload classes: no universal leaderboard.
        assert_eq!(
            compare_matched_strategies(
                "workflow:coding",
                &[
                    observation("t1", "workflow:coding", false, true, true),
                    observation("t2", "workflow:research", false, true, true),
                ],
                EvidenceClass::Established,
            ),
            Err(ADAPTIVE_MATCHED_COMPARISON_LABEL)
        );
        // Cold starts must agree because the empirical path falls back to rules.
        assert_eq!(
            compare_matched_strategies(
                "workflow:coding",
                &[observation("t1", "workflow:coding", true, true, false)],
                EvidenceClass::Unknown,
            ),
            Err(ADAPTIVE_MATCHED_COMPARISON_LABEL)
        );
        // Duplicate task ids and invalid tokens fail closed.
        assert_eq!(
            compare_matched_strategies(
                "workflow:coding",
                &[
                    observation("t1", "workflow:coding", false, true, true),
                    observation("t1", "workflow:coding", false, true, true),
                ],
                EvidenceClass::Established,
            ),
            Err(ADAPTIVE_MATCHED_COMPARISON_LABEL)
        );
        assert_eq!(
            compare_matched_strategies(
                "workflow:coding",
                &[observation("bad id", "workflow:coding", false, true, true)],
                EvidenceClass::Established,
            ),
            Err(ADAPTIVE_MATCHED_COMPARISON_LABEL)
        );
        assert_eq!(
            compare_matched_strategies(
                "bad class",
                &[observation("t1", "workflow:coding", false, true, true)],
                EvidenceClass::Established,
            ),
            Err(ADAPTIVE_MATCHED_COMPARISON_LABEL)
        );
    }

    #[test]
    fn empirical_and_comparison_inputs_fail_closed_with_positive_controls() {
        let candidates = vec![candidate(ProviderKind::OpenAi, "model-a")];
        let valid = registry(1_000, Vec::new(), Vec::new());
        // A negative injected clock fails closed (fail-closed provider test).
        assert_eq!(
            rank_routes_with_history(&candidates, &automatic(), None, &valid, -1, true),
            Err(ADAPTIVE_ROUTING_RECORD_LABEL)
        );
        // An invalid registry snapshot fails closed.
        let mut invalid = registry(1_000, Vec::new(), Vec::new());
        invalid.contract_version += 1;
        assert_eq!(
            rank_routes_with_history(
                &candidates,
                &automatic(),
                Some("workflow:coding"),
                &invalid,
                1_000,
                true,
            ),
            Err(ADAPTIVE_ROUTING_RECORD_LABEL)
        );
        // Positive control: the valid snapshot ranks the same input.
        let control = rank_routes_with_history(
            &candidates,
            &automatic(),
            Some("workflow:coding"),
            &valid,
            1_000,
            true,
        )
        .expect("record");
        assert_eq!(control.ranked.len(), 1);
        // More than MAX_MATCHED_TASKS observations fail closed.
        let too_many: Vec<MatchedObservation> = (0..=MAX_MATCHED_TASKS)
            .map(|index| MatchedObservation {
                task_id: format!("t{index}"),
                workload_class: "workflow:coding".into(),
                cold_start: false,
                rules_succeeded: true,
                empirical_succeeded: true,
            })
            .collect();
        assert_eq!(too_many.len(), MAX_MATCHED_TASKS + 1);
        assert_eq!(
            compare_matched_strategies("workflow:coding", &too_many, EvidenceClass::Established),
            Err(ADAPTIVE_MATCHED_COMPARISON_LABEL)
        );
        // Positive control: exactly MAX_MATCHED_TASKS is accepted.
        let at_max: Vec<MatchedObservation> =
            too_many.iter().take(MAX_MATCHED_TASKS).cloned().collect();
        assert_eq!(
            compare_matched_strategies("workflow:coding", &at_max, EvidenceClass::Established)
                .expect("comparison")
                .matched_tasks,
            MAX_MATCHED_TASKS as u64
        );
    }
}
