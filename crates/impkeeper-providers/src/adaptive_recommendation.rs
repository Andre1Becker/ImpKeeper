//! WP11 per-task advisory recommendation (beta D11, adaptive routing contract
//! 3, ADR 0211). Builds the advisory record and preview over the unchanged
//! D9/D10 ranking: one recommended model plus effort with a fixed short reason
//! and effort rationale, ranked alternates with exclusion reasons, basis label
//! and evidence class. Manual selection wins without bypassing a hard
//! exclusion; producing a preview makes zero provider requests and writes no
//! row.

use impkeeper_core::adaptive_routing::{
    ADAPTIVE_TASK_RECOMMENDATION_LABEL, AdvisoryAlternate, AdvisoryPick, ManualSelectionRecord,
    RECOMMENDATION_VERSION, RankingOutcome, SelectionSource, TaskAdvisoryRecommendation,
    expected_effort_rationale, expected_recommendation_reason, is_adaptive_token,
};
use impkeeper_core::performance_registry::{EvidenceClass, PerformanceRegistry};
use impkeeper_core::quota::{ProjectPolicy, QuotaLabel, RouteMode};
use impkeeper_security::product_api::ProductRecommendationPreviewRequest;

use crate::adaptive_router::{rank_routes, rank_routes_with_history};
use crate::contract::{Effort, ProviderKind, RouteClass};
use crate::quota_failover::{QuotaState, RouteCandidate, RouteRequirements};

/// Caller-supplied estimate for one composed task. Absent values stay `null`
/// in the record (`unknown` evidence class) and are never derived from route
/// fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEstimate {
    pub estimated_cost_micros: Option<u64>,
    pub estimated_tokens: Option<u64>,
    pub evidence_class: EvidenceClass,
}

/// Explicit manual selection made by the user in the composer. It wins over
/// the advisory pick but must name an eligible ranked route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualSelection {
    pub provider: ProviderKind,
    pub model: String,
    pub effort: Option<Effort>,
}

/// Input of one per-task advisory recommendation preview. Every input is a
/// read-only reference or an injected value; no wall clock is read.
#[derive(Debug, Clone)]
pub struct RecommendationRequest<'a> {
    pub task_id: &'a str,
    pub candidates: &'a [RouteCandidate],
    pub requirements: &'a RouteRequirements,
    pub workload_class: Option<&'a str>,
    pub history: Option<&'a PerformanceRegistry>,
    pub captured_at: i64,
    pub strategy_enabled: bool,
    pub estimate: Option<&'a TaskEstimate>,
    pub manual_selection: Option<&'a ManualSelection>,
}

/// Produces the advisory per-task recommendation and preview record for one
/// composed task (`RECOMMENDATION_VERSION = 1`).
///
/// Runs the unchanged D9/D10 ranking (`rank_routes` without a registry,
/// `rank_routes_with_history` with one), so pins, consent, privacy,
/// disclosure, quotas and budgets keep priority. A supplied manual selection
/// must name an eligible ranked route, otherwise the call fails closed with
/// `adaptive_task_recommendation`; when it matches it is echoed,
/// `selection_source = manual_selection` and the advisory pick is unchanged,
/// so the manual choice wins. The record carries no score or star field, no
/// request is sent and nothing is written.
pub fn preview_task_recommendation(
    request: RecommendationRequest<'_>,
) -> Result<TaskAdvisoryRecommendation, &'static str> {
    let RecommendationRequest {
        task_id,
        candidates,
        requirements,
        workload_class,
        history,
        captured_at,
        strategy_enabled,
        estimate,
        manual_selection,
    } = request;
    if !is_adaptive_token(task_id, 128) || captured_at < 0 {
        return Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL);
    }
    let ranking = match history {
        Some(history) => rank_routes_with_history(
            candidates,
            requirements,
            workload_class,
            history,
            captured_at,
            strategy_enabled,
        ),
        None => rank_routes(candidates, requirements, workload_class),
    }
    .map_err(|_| ADAPTIVE_TASK_RECOMMENDATION_LABEL)?;
    if let Some(manual) = manual_selection {
        let matches = ranking
            .ranked
            .iter()
            .any(|route| route.provider == manual.provider.as_str() && route.model == manual.model);
        if !matches {
            return Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL);
        }
    }
    let manual_record = manual_selection.map(|manual| ManualSelectionRecord {
        provider: manual.provider.as_str().to_string(),
        model: manual.model.clone(),
        effort: manual.effort.map(|effort| effort.as_str().to_string()),
    });
    let (recommended, selection_source) = match &ranking.recommended {
        Some(top) => {
            let source = if manual_selection.is_some() {
                SelectionSource::ManualSelection
            } else if requirements.route_mode == RouteMode::Pinned {
                SelectionSource::Pinned
            } else {
                SelectionSource::Recommendation
            };
            let pick = AdvisoryPick {
                provider: top.provider.clone(),
                account_id: top.account_id.clone(),
                model: top.model.clone(),
                model_version: top.model_version.clone(),
                effort: top.effort.clone(),
                route_class: top.route_class.clone(),
                reason: expected_recommendation_reason(ranking.route_mode, ranking.basis),
                effort_rationale: expected_effort_rationale(top.effort.as_deref()),
            };
            (Some(pick), source)
        }
        None => (None, SelectionSource::None),
    };
    let alternates: Vec<AdvisoryAlternate> = if ranking.outcome == RankingOutcome::NoCandidate {
        Vec::new()
    } else {
        ranking
            .ranked
            .iter()
            .skip(1)
            .map(|route| AdvisoryAlternate {
                rank: route.rank,
                provider: route.provider.clone(),
                account_id: route.account_id.clone(),
                model: route.model.clone(),
                model_version: route.model_version.clone(),
                effort: route.effort.clone(),
                route_class: route.route_class.clone(),
                quality_tier: route.quality_tier,
                cost_micros: route.cost_micros,
                quota_stage: route.quota_stage,
            })
            .collect()
    };
    let (estimated_cost_micros, estimated_tokens, estimate_evidence_class) = match estimate {
        Some(estimate) => (
            estimate.estimated_cost_micros,
            estimate.estimated_tokens,
            estimate.evidence_class,
        ),
        None => (None, None, EvidenceClass::Unknown),
    };
    let record = TaskAdvisoryRecommendation {
        contract_version: impkeeper_core::ADAPTIVE_ROUTING_CONTRACT_VERSION,
        recommendation_version: RECOMMENDATION_VERSION,
        task_id: task_id.to_string(),
        workload_class: ranking.workload_class.clone(),
        basis: ranking.basis,
        evidence_class: ranking.evidence_class,
        route_mode: ranking.route_mode,
        outcome: ranking.outcome,
        selection_source,
        manual_selection_wins: true,
        recommended,
        manual_selection: manual_record,
        alternates,
        excluded: ranking.excluded.clone(),
        estimated_cost_micros,
        estimated_tokens,
        estimate_evidence_class,
    };
    record.validate()?;
    Ok(record)
}

fn product_effort(value: &str) -> Option<Effort> {
    match value {
        "minimal" => Some(Effort::Minimal),
        "low" => Some(Effort::Low),
        "medium" => Some(Effort::Medium),
        "high" => Some(Effort::High),
        "extra_high" => Some(Effort::ExtraHigh),
        "adaptive" => Some(Effort::Adaptive),
        _ => None,
    }
}

fn product_route_class(value: &str) -> Option<RouteClass> {
    match value {
        "official" => Some(RouteClass::Official),
        "experimental" => Some(RouteClass::Experimental),
        _ => None,
    }
}

fn product_evidence_class(value: &str) -> Option<EvidenceClass> {
    match value {
        "unknown" => Some(EvidenceClass::Unknown),
        "preliminary" => Some(EvidenceClass::Preliminary),
        "developing" => Some(EvidenceClass::Developing),
        "established" => Some(EvidenceClass::Established),
        "stale" => Some(EvidenceClass::Stale),
        _ => None,
    }
}

/// Bounded server-side request builder over the unchanged preview: maps the
/// contract-version-32 product API preview request to the `RecommendationRequest`
/// inputs at one injected capture time and returns the validated record. No
/// history registry, wall clock, provider client or write is involved; an
/// unknown label, an invalid request or an ineligible manual selection fails
/// closed with `adaptive_task_recommendation`.
pub fn preview_product_recommendation(
    request: &ProductRecommendationPreviewRequest,
    captured_at: i64,
) -> Result<TaskAdvisoryRecommendation, &'static str> {
    let invalid = || ADAPTIVE_TASK_RECOMMENDATION_LABEL;
    let mut candidates = Vec::with_capacity(request.candidates.len());
    for candidate in &request.candidates {
        let provider = candidate
            .provider
            .parse::<ProviderKind>()
            .map_err(|_| invalid())?;
        let effort = match candidate.effort.as_deref() {
            Some(value) => Some(product_effort(value).ok_or_else(invalid)?),
            None => None,
        };
        let route_class = product_route_class(&candidate.route_class).ok_or_else(invalid)?;
        let quota_label = candidate
            .quota
            .label
            .parse::<QuotaLabel>()
            .map_err(|_| invalid())?;
        candidates.push(RouteCandidate {
            provider,
            account_id: candidate.account_id.clone(),
            model: candidate.model.clone(),
            model_version: candidate.model_version.clone(),
            effort,
            route_class,
            experimental_opted_in: candidate.experimental_opted_in,
            external: candidate.external,
            consented: candidate.consented,
            manual_selected: candidate.manual_selected,
            supports_tools: candidate.supports_tools,
            supports_structured: candidate.supports_structured,
            context_tokens: candidate.context_tokens,
            quality_tier: candidate.quality_tier,
            subscription: candidate.subscription,
            available: candidate.available,
            breaker_open: candidate.breaker_open,
            persistent_fault: candidate.persistent_fault,
            quota: QuotaState {
                label: quota_label,
                limit: candidate.quota.limit,
                used: candidate.quota.used,
                reset_at: candidate.quota.reset_at,
            },
            cost_micros: candidate.cost_micros,
            fallback_billed: candidate.fallback_billed,
            disclosure_refused: candidate.disclosure_refused,
        });
    }
    let requirements = &request.requirements;
    let allowed_providers = requirements
        .allowed_providers
        .iter()
        .map(|provider| {
            provider
                .as_str()
                .parse::<ProviderKind>()
                .map_err(|_| invalid())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let pinned_provider = match requirements.pinned_provider.as_deref() {
        Some(provider) => Some(provider.parse::<ProviderKind>().map_err(|_| invalid())?),
        None => None,
    };
    let route_requirements = RouteRequirements {
        route_mode: requirements
            .route_mode
            .parse::<RouteMode>()
            .map_err(|_| invalid())?,
        policy: requirements
            .policy
            .parse::<ProjectPolicy>()
            .map_err(|_| invalid())?,
        local_only: requirements.local_only,
        allowed_providers,
        pinned_provider,
        pinned_model: requirements.pinned_model.clone(),
        requires_tools: requirements.requires_tools,
        requires_structured: requirements.requires_structured,
        min_context_tokens: requirements.min_context_tokens,
        budget_remaining_micros: requirements.budget_remaining_micros,
        paid_fallback_authorized: requirements.paid_fallback_authorized,
    };
    let estimate = match &request.estimate {
        Some(estimate) => Some(TaskEstimate {
            estimated_cost_micros: estimate.estimated_cost_micros,
            estimated_tokens: estimate.estimated_tokens,
            evidence_class: product_evidence_class(&estimate.evidence_class).ok_or_else(invalid)?,
        }),
        None => None,
    };
    let manual_selection = match &request.manual_selection {
        Some(manual) => Some(ManualSelection {
            provider: manual
                .provider
                .parse::<ProviderKind>()
                .map_err(|_| invalid())?,
            model: manual.model.clone(),
            effort: match manual.effort.as_deref() {
                Some(value) => Some(product_effort(value).ok_or_else(invalid)?),
                None => None,
            },
        }),
        None => None,
    };
    preview_task_recommendation(RecommendationRequest {
        task_id: &request.task_id,
        candidates: &candidates,
        requirements: &route_requirements,
        workload_class: request.workload_class.as_deref(),
        history: None,
        captured_at,
        strategy_enabled: request.strategy_enabled,
        estimate: estimate.as_ref(),
        manual_selection: manual_selection.as_ref(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn preview(
        task_id: &str,
        candidates: &[RouteCandidate],
        requirements: &RouteRequirements,
        workload_class: Option<&str>,
        history: Option<&PerformanceRegistry>,
        captured_at: i64,
        strategy_enabled: bool,
        estimate: Option<&TaskEstimate>,
        manual_selection: Option<&ManualSelection>,
    ) -> Result<TaskAdvisoryRecommendation, &'static str> {
        preview_task_recommendation(RecommendationRequest {
            task_id,
            candidates,
            requirements,
            workload_class,
            history,
            captured_at,
            strategy_enabled,
            estimate,
            manual_selection,
        })
    }
    use crate::contract::RouteClass;
    use crate::quota_failover::QuotaState;
    use impkeeper_core::adaptive_routing::{
        RecommendationReason, RoutingBasis, UNKNOWN_WORKLOAD_CLASS,
    };
    use impkeeper_core::performance_registry::{
        CalibrationStatus, PerformanceCalibrationRow, PerformanceRecord, PerformanceUncertainty,
        wilson_interval_percent,
    };
    use impkeeper_core::quota::ProjectPolicy;
    use impkeeper_core::telemetry::{
        CostUsageReport, LabelRecordCount, LabelledCount, LabelledText, TELEMETRY_LABEL_ORDER,
    };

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

    fn simple_workload() -> Vec<RouteCandidate> {
        let mut quality = candidate(ProviderKind::OpenAi, "model-a");
        quality.quality_tier = 4;
        quality.cost_micros = 300;
        let mut best_quality = candidate(ProviderKind::Anthropic, "model-b");
        best_quality.quality_tier = 5;
        best_quality.cost_micros = 500;
        let mut cheaper = candidate(ProviderKind::Mistral, "model-c");
        cheaper.quality_tier = 4;
        cheaper.cost_micros = 200;
        let mut unconsented = candidate(ProviderKind::DeepSeek, "model-d");
        unconsented.consented = false;
        let mut expensive = candidate(ProviderKind::Kimi, "model-e");
        expensive.cost_micros = 900;
        vec![quality, best_quality, cheaper, unconsented, expensive]
    }

    fn requirements() -> RouteRequirements {
        RouteRequirements {
            budget_remaining_micros: 600,
            ..RouteRequirements::default()
        }
    }

    fn cost_empty() -> CostUsageReport {
        CostUsageReport {
            buckets: Vec::new(),
            records_by_label: TELEMETRY_LABEL_ORDER
                .iter()
                .map(|label| LabelRecordCount {
                    label: *label,
                    records: 0,
                })
                .collect(),
        }
    }

    fn perf_record(class: &str, model: &str, samples: u64, successes: u64) -> PerformanceRecord {
        let rate = successes * 100 / samples;
        let (lower, upper) = wilson_interval_percent(successes, samples).expect("bounds");
        PerformanceRecord {
            workload_class: class.into(),
            template_version: LabelledText::measured("v1"),
            provider: LabelledText::measured("mistral"),
            model: LabelledText::measured(model),
            effort: LabelledText::measured("medium"),
            route_mode: LabelledText::measured("automatic"),
            samples: LabelledCount::calculated(samples),
            successes: LabelledCount::calculated(successes),
            partial_results: LabelledCount::calculated(0),
            failures: LabelledCount::calculated(samples - successes),
            cancelled: LabelledCount::calculated(0),
            in_progress: LabelledCount::calculated(0),
            attempts: LabelledCount::calculated(samples),
            retries: LabelledCount::calculated(0),
            elapsed_seconds: LabelledCount::unknown(),
            success_rate_percent: LabelledCount::calculated(rate),
            uncertainty: PerformanceUncertainty {
                success_rate_lower_percent: LabelledCount::calculated(lower),
                success_rate_upper_percent: LabelledCount::calculated(upper),
            },
            evidence_class: EvidenceClass::Established,
            cost: cost_empty(),
        }
    }

    fn established_registry() -> PerformanceRegistry {
        let registry = PerformanceRegistry {
            contract_version: impkeeper_core::TELEMETRY_CONTRACT_VERSION,
            project_id: "project-a".into(),
            captured_at: 1_000,
            held_out_start: 10,
            records: vec![perf_record("workflow:coding", "model-c", 30, 30)],
            calibration: vec![PerformanceCalibrationRow {
                workload_class: "workflow:coding".into(),
                estimated_success_percent: LabelledCount::calculated(80),
                observed_success_percent: LabelledCount::calculated(80),
                error_percent_points: LabelledCount::calculated(0),
                status: CalibrationStatus::Calibrated,
                estimation_samples: LabelledCount::calculated(10),
                held_out_samples: LabelledCount::calculated(10),
            }],
            truncated: false,
        };
        registry.validate().expect("valid registry");
        registry
    }

    #[test]
    fn rule_baseline_recommendation_carries_reason_effort_alternates_and_exclusions() {
        let record = preview(
            "task-1",
            &simple_workload(),
            &requirements(),
            None,
            None,
            1_000,
            true,
            None,
            None,
        )
        .expect("recommendation");
        assert_eq!(record.contract_version, 3);
        assert_eq!(record.recommendation_version, RECOMMENDATION_VERSION);
        assert_eq!(record.workload_class, UNKNOWN_WORKLOAD_CLASS);
        assert_eq!(record.basis, RoutingBasis::RuleBased);
        assert_eq!(record.evidence_class, EvidenceClass::Unknown);
        assert_eq!(record.selection_source, SelectionSource::Recommendation);
        assert!(record.manual_selection_wins);
        let pick = record.recommended.as_ref().expect("pick");
        assert_eq!(pick.model, "model-b");
        assert_eq!(pick.effort.as_deref(), Some("medium"));
        assert_eq!(pick.reason, RecommendationReason::RuleAutomaticPreference);
        assert_eq!(
            pick.effort_rationale,
            impkeeper_core::adaptive_routing::EffortRationale::ConfiguredRouteEffort
        );
        let alternates: Vec<(&str, u32)> = record
            .alternates
            .iter()
            .map(|route| (route.model.as_str(), route.rank))
            .collect();
        assert_eq!(alternates, vec![("model-c", 2), ("model-a", 3)]);
        assert_eq!(record.excluded.len(), 2);
        assert_eq!(record.excluded[0].model, "model-d");
        assert_eq!(
            record.excluded[0].reasons,
            vec!["consent_required".to_string()]
        );
        assert_eq!(record.excluded[1].model, "model-e");
        assert_eq!(
            record.excluded[1].reasons,
            vec!["budget_insufficient".to_string()]
        );
        // Unknown estimate stays null, never 0 or derived.
        assert!(record.estimated_cost_micros.is_none());
        assert!(record.estimated_tokens.is_none());
        assert_eq!(record.estimate_evidence_class, EvidenceClass::Unknown);
        assert!(record.to_json_line().is_ok());
    }

    #[test]
    fn history_basis_pick_names_history_evidence_and_is_deterministic() {
        let registry = established_registry();
        let record = preview(
            "task-1",
            &simple_workload(),
            &requirements(),
            Some("workflow:coding"),
            Some(&registry),
            1_000,
            true,
            None,
            None,
        )
        .expect("recommendation");
        assert_eq!(record.basis, RoutingBasis::Mixed);
        assert_eq!(record.evidence_class, EvidenceClass::Established);
        let pick = record.recommended.clone().expect("pick");
        assert_eq!(pick.model, "model-c");
        assert_eq!(pick.reason, RecommendationReason::HistoryEvidence);
        assert_eq!(record.alternates[0].model, "model-b");
        assert_eq!(record.alternates[1].model, "model-a");
        // Deterministic with the same injected history and clock.
        let again = preview(
            "task-1",
            &simple_workload(),
            &requirements(),
            Some("workflow:coding"),
            Some(&registry),
            1_000,
            true,
            None,
            None,
        )
        .expect("recommendation");
        assert_eq!(again, record);
        // An aged clock against the same registry falls back to the rule baseline.
        let aged = preview(
            "task-1",
            &simple_workload(),
            &requirements(),
            Some("workflow:coding"),
            Some(&registry),
            1_000 + impkeeper_core::performance_registry::MAX_PERFORMANCE_STALE_AGE_SECONDS + 1,
            true,
            None,
            None,
        )
        .expect("recommendation");
        assert_eq!(aged.basis, RoutingBasis::RuleBased);
        assert_eq!(
            aged.recommended.expect("pick").reason,
            RecommendationReason::RuleAutomaticPreference
        );
    }

    #[test]
    fn manual_selection_wins_over_a_different_advisory_pick() {
        let manual = ManualSelection {
            provider: ProviderKind::Anthropic,
            model: "model-b".into(),
            effort: Some(Effort::High),
        };
        let record = preview(
            "task-1",
            &simple_workload(),
            &requirements(),
            Some("workflow:coding"),
            Some(&established_registry()),
            1_000,
            true,
            None,
            Some(&manual),
        )
        .expect("recommendation");
        // The advisory pick stays the history-based model-c; the manual
        // selection of model-b wins.
        assert_eq!(record.selection_source, SelectionSource::ManualSelection);
        assert!(record.manual_selection_wins);
        assert_eq!(record.recommended.as_ref().expect("pick").model, "model-c");
        let echo = record.manual_selection.as_ref().expect("echo");
        assert_eq!(echo.provider, "anthropic");
        assert_eq!(echo.model, "model-b");
        assert_eq!(echo.effort.as_deref(), Some("high"));
        // Positive control: without the manual selection the advisory source is used.
        let control = preview(
            "task-1",
            &simple_workload(),
            &requirements(),
            Some("workflow:coding"),
            Some(&established_registry()),
            1_000,
            true,
            None,
            None,
        )
        .expect("recommendation");
        assert_eq!(control.selection_source, SelectionSource::Recommendation);
        assert!(control.manual_selection.is_none());
        assert_eq!(control.recommended.as_ref().expect("pick").model, "model-c");
        // Same advisory fields, only the manual selection and source differ.
        assert_eq!(control.recommended, record.recommended);
    }

    #[test]
    fn manual_selection_naming_an_excluded_route_fails_closed() {
        let excluded = ManualSelection {
            provider: ProviderKind::DeepSeek,
            model: "model-d".into(),
            effort: None,
        };
        assert_eq!(
            preview(
                "task-1",
                &simple_workload(),
                &requirements(),
                None,
                None,
                1_000,
                true,
                None,
                Some(&excluded),
            ),
            Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
        );
        // Positive control: the same selection succeeds when the route is eligible.
        let allowed = ManualSelection {
            provider: ProviderKind::DeepSeek,
            model: "model-d".into(),
            effort: None,
        };
        let mut routes = simple_workload();
        routes[3].consented = true;
        let record = preview(
            "task-1",
            &routes,
            &requirements(),
            None,
            None,
            1_000,
            true,
            None,
            Some(&allowed),
        )
        .expect("recommendation");
        assert_eq!(record.selection_source, SelectionSource::ManualSelection);
    }

    #[test]
    fn pinned_mode_names_the_pin_and_unknown_estimate_stays_null() {
        let mut pinned = requirements();
        pinned.route_mode = RouteMode::Pinned;
        pinned.pinned_provider = Some(ProviderKind::Anthropic);
        pinned.pinned_model = Some("model-b".into());
        let estimate = TaskEstimate {
            estimated_cost_micros: Some(450),
            estimated_tokens: None,
            evidence_class: EvidenceClass::Preliminary,
        };
        let record = preview(
            "task-1",
            &simple_workload(),
            &pinned,
            None,
            None,
            1_000,
            true,
            Some(&estimate),
            None,
        )
        .expect("recommendation");
        assert_eq!(record.selection_source, SelectionSource::Pinned);
        let pick = record.recommended.as_ref().expect("pick");
        assert_eq!(pick.model, "model-b");
        assert_eq!(pick.reason, RecommendationReason::PinnedRoute);
        assert_eq!(record.estimated_cost_micros, Some(450));
        assert!(record.estimated_tokens.is_none());
        assert_eq!(record.estimate_evidence_class, EvidenceClass::Preliminary);
        // Privacy: a local_only policy excludes every external route; no
        // manual selection can revive one.
        let mut local_only = requirements();
        local_only.policy = ProjectPolicy::LocalOnly;
        let manual = ManualSelection {
            provider: ProviderKind::Anthropic,
            model: "model-b".into(),
            effort: None,
        };
        assert_eq!(
            preview(
                "task-1",
                &simple_workload(),
                &local_only,
                None,
                None,
                1_000,
                true,
                None,
                Some(&manual),
            ),
            Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
        );
    }

    #[test]
    fn no_candidate_recommendation_is_safe_and_bound_inputs_fail_closed() {
        let mut refused = simple_workload();
        for route in &mut refused {
            route.consented = false;
        }
        let record = preview(
            "task-1",
            &refused,
            &requirements(),
            None,
            None,
            1_000,
            true,
            None,
            None,
        )
        .expect("recommendation");
        assert_eq!(record.outcome, RankingOutcome::NoCandidate);
        assert!(record.recommended.is_none());
        assert!(record.alternates.is_empty());
        assert!(record.manual_selection.is_none());
        assert_eq!(record.selection_source, SelectionSource::None);
        assert_eq!(record.basis, RoutingBasis::RuleBased);
        assert_eq!(record.evidence_class, EvidenceClass::Unknown);
        assert_eq!(record.excluded.len(), 5);
        assert!(
            record
                .excluded
                .iter()
                .all(|route| !route.reasons.is_empty())
        );
        assert!(record.to_json_line().is_ok());
        // A manual selection on a no-candidate ranking is refused.
        let manual = ManualSelection {
            provider: ProviderKind::Anthropic,
            model: "model-b".into(),
            effort: None,
        };
        assert_eq!(
            preview(
                "task-1",
                &refused,
                &requirements(),
                None,
                None,
                1_000,
                true,
                None,
                Some(&manual),
            ),
            Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
        );
        // Invalid task id, negative clock and over-bound candidates fail closed.
        assert_eq!(
            preview(
                "bad task",
                &simple_workload(),
                &requirements(),
                None,
                None,
                1_000,
                true,
                None,
                None,
            ),
            Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
        );
        assert_eq!(
            preview(
                "task-1",
                &simple_workload(),
                &requirements(),
                None,
                None,
                -1,
                true,
                None,
                None,
            ),
            Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
        );
        let too_many: Vec<RouteCandidate> = (0..=64)
            .map(|index| candidate(ProviderKind::OpenAi, &format!("model-{index}")))
            .collect();
        assert_eq!(
            preview(
                "task-1",
                &too_many,
                &requirements(),
                None,
                None,
                1_000,
                true,
                None,
                None,
            ),
            Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
        );
    }

    fn product_candidate(
        provider: &str,
        model: &str,
        tier: u8,
        cost: u64,
        consented: bool,
    ) -> serde_json::Value {
        serde_json::json!({
            "provider": provider,
            "account_id": "acct-a",
            "model": model,
            "model_version": "v1",
            "effort": "medium",
            "route_class": "official",
            "experimental_opted_in": false,
            "external": true,
            "consented": consented,
            "manual_selected": false,
            "supports_tools": true,
            "supports_structured": true,
            "context_tokens": 200000,
            "quality_tier": tier,
            "subscription": false,
            "available": true,
            "breaker_open": false,
            "persistent_fault": false,
            "quota": {"label": "reported", "limit": 100, "used": 0, "reset_at": null},
            "cost_micros": cost,
            "fallback_billed": false,
            "disclosure_refused": false,
        })
    }

    fn product_request(
        manual_selection: Option<serde_json::Value>,
        estimate: Option<serde_json::Value>,
        all_unconsented: bool,
    ) -> ProductRecommendationPreviewRequest {
        use serde_json::json;
        let consented = |value: bool| value && !all_unconsented;
        let body = json!({
            "task_id": "task-1",
            "workload_class": null,
            "strategy_enabled": true,
            "candidates": [
                product_candidate("openai", "model-a", 4, 300, consented(true)),
                product_candidate("anthropic", "model-b", 5, 500, consented(true)),
                product_candidate("mistral", "model-c", 4, 200, consented(true)),
                product_candidate("deepseek", "model-d", 3, 100, consented(false)),
                product_candidate("kimi", "model-e", 3, 900, consented(true)),
            ],
            "requirements": {
                "route_mode": "automatic",
                "policy": "standard",
                "local_only": false,
                "allowed_providers": [],
                "pinned_provider": null,
                "pinned_model": null,
                "requires_tools": false,
                "requires_structured": false,
                "min_context_tokens": 0,
                "budget_remaining_micros": 600,
                "paid_fallback_authorized": false,
            },
            "estimate": estimate,
            "manual_selection": manual_selection,
        });
        serde_json::from_value(body).expect("preview request")
    }

    #[test]
    fn product_preview_builder_maps_request_manual_wins_and_unknown_estimate_stays_null() {
        use serde_json::json;
        let record = preview_product_recommendation(&product_request(None, None, false), 1_000)
            .expect("recommendation");
        assert_eq!(record.selection_source, SelectionSource::Recommendation);
        let pick = record.recommended.as_ref().expect("pick");
        assert_eq!(pick.model, "model-b");
        assert_eq!(pick.effort.as_deref(), Some("medium"));
        assert!(record.estimated_cost_micros.is_none());
        assert!(record.estimated_tokens.is_none());
        assert_eq!(record.estimate_evidence_class, EvidenceClass::Unknown);
        // Manual selection of an eligible alternate wins; the advisory pick stays.
        let manual = json!({"provider": "mistral", "model": "model-c", "effort": "high"});
        let overridden =
            preview_product_recommendation(&product_request(Some(manual), None, false), 1_000)
                .expect("manual override");
        assert_eq!(
            overridden.selection_source,
            SelectionSource::ManualSelection
        );
        assert_eq!(overridden.recommended, record.recommended);
        let echo = overridden.manual_selection.as_ref().expect("echo");
        assert_eq!(echo.model, "model-c");
        assert_eq!(echo.effort.as_deref(), Some("high"));
        // An excluded manual selection is refused, never reviving a hard exclusion.
        let excluded = json!({"provider": "deepseek", "model": "model-d", "effort": null});
        assert_eq!(
            preview_product_recommendation(&product_request(Some(excluded), None, false), 1_000),
            Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
        );
        // A provided estimate is carried; an all-excluded list is a safe no-candidate.
        let estimate = json!({
            "estimated_cost_micros": 450,
            "estimated_tokens": null,
            "evidence_class": "preliminary",
        });
        let none =
            preview_product_recommendation(&product_request(None, Some(estimate), true), 1_000)
                .expect("no candidate");
        assert_eq!(none.outcome, RankingOutcome::NoCandidate);
        assert!(none.recommended.is_none());
        assert!(none.alternates.is_empty());
        assert_eq!(none.selection_source, SelectionSource::None);
        assert_eq!(none.estimated_cost_micros, Some(450));
        assert!(none.estimated_tokens.is_none());
        assert_eq!(none.estimate_evidence_class, EvidenceClass::Preliminary);
    }

    #[test]
    fn product_preview_builder_refuses_unknown_labels_and_local_only_manual() {
        use serde_json::json;
        let mut request = product_request(None, None, false);
        request.candidates[0].provider = "nope".into();
        assert_eq!(
            preview_product_recommendation(&request, 1_000),
            Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
        );
        // A local-only policy excludes every external route; a manual selection
        // cannot revive one.
        let mut request = product_request(None, None, false);
        request.requirements.policy = "local_only".into();
        request.manual_selection = Some(
            serde_json::from_value(
                json!({"provider": "anthropic", "model": "model-b", "effort": null}),
            )
            .expect("manual"),
        );
        assert_eq!(
            preview_product_recommendation(&request, 1_000),
            Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
        );
    }
}
