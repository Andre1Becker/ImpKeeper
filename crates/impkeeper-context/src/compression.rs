//! Deterministic compression-candidate evaluation (Round 6 Q80). The
//! evaluator compares the five candidates (extractive, dedicated local, local
//! language, inexpensive authorized cloud and current task model) against
//! sensitivity, density, reuse, latency, cost and loss risk. It is pure: no
//! provider, model, embedding, ranking or network call is made and
//! `external_requests_issued` is always zero.

use serde::{Deserialize, Serialize};

use crate::ContextError;
use crate::pressure::{ExternalProcessingKind, authorize_compression_external};

pub const MIN_COMPRESSION_DENSITY_PERCENT: u8 = 40;
pub const MAX_COMPRESSION_LOSS_RISK_PERCENT: u8 = 30;
pub const HIGH_REUSE_PERCENT: u8 = 70;
pub const HIGH_REUSE_MAX_LOSS_RISK_PERCENT: u8 = 10;
pub const MAX_COMPRESSION_BUDGET: u64 = 1_000_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompressionCandidateKind {
    Extractive,
    DedicatedLocal,
    LocalLanguage,
    InexpensiveAuthorizedCloud,
    CurrentTaskModel,
}

pub const COMPRESSION_CANDIDATE_ORDER: [CompressionCandidateKind; 5] = [
    CompressionCandidateKind::Extractive,
    CompressionCandidateKind::DedicatedLocal,
    CompressionCandidateKind::LocalLanguage,
    CompressionCandidateKind::InexpensiveAuthorizedCloud,
    CompressionCandidateKind::CurrentTaskModel,
];

impl CompressionCandidateKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Extractive => "extractive",
            Self::DedicatedLocal => "dedicated_local",
            Self::LocalLanguage => "local_language",
            Self::InexpensiveAuthorizedCloud => "inexpensive_authorized_cloud",
            Self::CurrentTaskModel => "current_task_model",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        COMPRESSION_CANDIDATE_ORDER
            .into_iter()
            .find(|kind| kind.as_str() == value)
    }

    pub fn is_external(self) -> bool {
        matches!(
            self,
            Self::InexpensiveAuthorizedCloud | Self::CurrentTaskModel
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompressionSensitivity {
    Public,
    Internal,
    Confidential,
}

impl CompressionSensitivity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
            Self::Confidential => "confidential",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "public" => Self::Public,
            "internal" => Self::Internal,
            "confidential" => Self::Confidential,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompressionCandidate {
    pub kind: CompressionCandidateKind,
    pub latency_ms: u64,
    pub cost_micros: u64,
    pub loss_risk_percent: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressionEvaluationInput {
    pub local_only_project: bool,
    pub profile_allow_external_processing: bool,
    pub cloud_route_authorized: bool,
    pub sensitivity: CompressionSensitivity,
    pub density_percent: u8,
    pub reuse_percent: u8,
    pub latency_budget_ms: u64,
    pub cost_budget_micros: u64,
    pub candidates: Vec<CompressionCandidate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompressionOutcome {
    Apply,
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompressionAssessment {
    pub kind: CompressionCandidateKind,
    pub external: bool,
    pub outcome: CompressionOutcome,
    pub skip_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompressionEvaluation {
    pub assessments: Vec<CompressionAssessment>,
    pub applied_count: u64,
    pub skipped_count: u64,
    pub external_requests_issued: u64,
}

fn validate(input: &CompressionEvaluationInput) -> Result<(), ContextError> {
    if input.density_percent > 100 || input.reuse_percent > 100 {
        return Err(ContextError::Rule("context_compression_input"));
    }
    if input.latency_budget_ms > MAX_COMPRESSION_BUDGET
        || input.cost_budget_micros > MAX_COMPRESSION_BUDGET
    {
        return Err(ContextError::Rule("context_compression_input"));
    }
    if input.candidates.len() != COMPRESSION_CANDIDATE_ORDER.len() {
        return Err(ContextError::Rule("context_compression_input"));
    }
    for (candidate, expected) in input.candidates.iter().zip(COMPRESSION_CANDIDATE_ORDER) {
        if candidate.kind != expected
            || candidate.loss_risk_percent > 100
            || candidate.latency_ms > MAX_COMPRESSION_BUDGET
            || candidate.cost_micros > MAX_COMPRESSION_BUDGET
        {
            return Err(ContextError::Rule("context_compression_input"));
        }
    }
    Ok(())
}

fn skip_reason(
    input: &CompressionEvaluationInput,
    candidate: &CompressionCandidate,
) -> Option<&'static str> {
    let external = candidate.kind.is_external();
    if candidate.kind == CompressionCandidateKind::InexpensiveAuthorizedCloud
        && !input.cloud_route_authorized
    {
        return Some("compression_route_unauthorized");
    }
    if external && input.sensitivity == CompressionSensitivity::Confidential {
        return Some("compression_sensitivity_blocked");
    }
    if input.density_percent < MIN_COMPRESSION_DENSITY_PERCENT {
        return Some("compression_insufficient_benefit");
    }
    if candidate.latency_ms > input.latency_budget_ms {
        return Some("compression_latency_exceeded");
    }
    if candidate.cost_micros > input.cost_budget_micros {
        return Some("compression_cost_exceeded");
    }
    let max_loss_risk = if input.reuse_percent >= HIGH_REUSE_PERCENT {
        HIGH_REUSE_MAX_LOSS_RISK_PERCENT
    } else {
        MAX_COMPRESSION_LOSS_RISK_PERCENT
    };
    if candidate.loss_risk_percent > max_loss_risk {
        return Some("compression_loss_risk_too_high");
    }
    None
}

/// Evaluates every compression candidate in the fixed Round 6 order and
/// returns a deterministic apply/skip decision with the first failing rule's
/// fixed label. No external request is made or counted.
pub fn evaluate_compression(
    input: &CompressionEvaluationInput,
) -> Result<CompressionEvaluation, ContextError> {
    validate(input)?;
    let mut assessments = Vec::with_capacity(COMPRESSION_CANDIDATE_ORDER.len());
    let mut applied_count = 0u64;
    let mut skipped_count = 0u64;
    for candidate in &input.candidates {
        let external = candidate.kind.is_external();
        // External candidates are refused before any request is considered;
        // a local-only project or a profile without external permission blocks
        // them with the fixed gate label.
        let gate_reason = if external {
            match authorize_compression_external(
                input.local_only_project,
                input.profile_allow_external_processing,
                ExternalProcessingKind::Compression,
            ) {
                Ok(()) => None,
                Err(error) => Some(error.label()),
            }
        } else {
            None
        };
        let reason = match gate_reason {
            Some(label) => Some(label),
            None => skip_reason(input, candidate),
        };
        let (outcome, skip_reason) = match reason {
            Some(label) => {
                skipped_count += 1;
                (CompressionOutcome::Skip, Some(label.to_string()))
            }
            None => {
                applied_count += 1;
                (CompressionOutcome::Apply, None)
            }
        };
        assessments.push(CompressionAssessment {
            kind: candidate.kind,
            external,
            outcome,
            skip_reason,
        });
    }
    Ok(CompressionEvaluation {
        assessments,
        applied_count,
        skipped_count,
        external_requests_issued: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidates(latency: u64, cost: u64, loss: u8) -> Vec<CompressionCandidate> {
        COMPRESSION_CANDIDATE_ORDER
            .into_iter()
            .map(|kind| CompressionCandidate {
                kind,
                latency_ms: latency,
                cost_micros: cost,
                loss_risk_percent: loss,
            })
            .collect()
    }

    fn base_input() -> CompressionEvaluationInput {
        CompressionEvaluationInput {
            local_only_project: false,
            profile_allow_external_processing: true,
            cloud_route_authorized: true,
            sensitivity: CompressionSensitivity::Internal,
            density_percent: 80,
            reuse_percent: 10,
            latency_budget_ms: 1_000,
            cost_budget_micros: 1_000,
            candidates: candidates(10, 5, 5),
        }
    }

    fn reason_for(
        evaluation: &CompressionEvaluation,
        kind: CompressionCandidateKind,
    ) -> Option<&str> {
        evaluation
            .assessments
            .iter()
            .find(|assessment| assessment.kind == kind)
            .and_then(|assessment| assessment.skip_reason.as_deref())
    }

    #[test]
    fn evaluates_all_five_candidates_in_fixed_order_and_applies_justified() {
        let evaluation = evaluate_compression(&base_input()).expect("evaluate");
        let kinds: Vec<CompressionCandidateKind> = evaluation
            .assessments
            .iter()
            .map(|assessment| assessment.kind)
            .collect();
        assert_eq!(kinds, COMPRESSION_CANDIDATE_ORDER);
        assert_eq!(evaluation.applied_count, 5);
        assert_eq!(evaluation.skipped_count, 0);
        assert_eq!(evaluation.external_requests_issued, 0);
        assert!(
            evaluation
                .assessments
                .iter()
                .all(|assessment| assessment.outcome == CompressionOutcome::Apply)
        );
        let again = evaluate_compression(&base_input()).expect("evaluate");
        assert_eq!(evaluation, again);
    }

    #[test]
    fn skips_when_benefit_is_insufficient() {
        let mut input = base_input();
        input.density_percent = MIN_COMPRESSION_DENSITY_PERCENT - 1;
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert_eq!(evaluation.applied_count, 0);
        assert_eq!(evaluation.skipped_count, 5);
        for assessment in &evaluation.assessments {
            assert_eq!(
                assessment.skip_reason.as_deref(),
                Some("compression_insufficient_benefit")
            );
        }
        input.density_percent = MIN_COMPRESSION_DENSITY_PERCENT;
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert_eq!(evaluation.applied_count, 5);
    }

    #[test]
    fn local_only_and_profile_gates_block_external_candidates_only() {
        let mut input = base_input();
        input.local_only_project = true;
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert_eq!(evaluation.applied_count, 3);
        assert_eq!(evaluation.skipped_count, 2);
        assert_eq!(evaluation.external_requests_issued, 0);
        assert_eq!(
            reason_for(&evaluation, CompressionCandidateKind::Extractive),
            None
        );
        assert_eq!(
            reason_for(
                &evaluation,
                CompressionCandidateKind::InexpensiveAuthorizedCloud
            ),
            Some("local_only_external_blocked")
        );
        assert_eq!(
            reason_for(&evaluation, CompressionCandidateKind::CurrentTaskModel),
            Some("local_only_external_blocked")
        );

        let mut input = base_input();
        input.profile_allow_external_processing = false;
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert_eq!(evaluation.applied_count, 3);
        assert_eq!(
            reason_for(&evaluation, CompressionCandidateKind::CurrentTaskModel),
            Some("profile_external_processing_blocked")
        );
        assert_eq!(
            reason_for(
                &evaluation,
                CompressionCandidateKind::InexpensiveAuthorizedCloud
            ),
            Some("profile_external_processing_blocked")
        );
        assert_eq!(evaluation.external_requests_issued, 0);
    }

    #[test]
    fn route_and_sensitivity_rules_refuse_external_candidates() {
        let mut input = base_input();
        input.cloud_route_authorized = false;
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert_eq!(
            reason_for(
                &evaluation,
                CompressionCandidateKind::InexpensiveAuthorizedCloud
            ),
            Some("compression_route_unauthorized")
        );
        assert_eq!(
            reason_for(&evaluation, CompressionCandidateKind::CurrentTaskModel),
            None
        );

        let mut input = base_input();
        input.sensitivity = CompressionSensitivity::Confidential;
        input.cloud_route_authorized = true;
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert_eq!(evaluation.applied_count, 3);
        assert_eq!(
            reason_for(
                &evaluation,
                CompressionCandidateKind::InexpensiveAuthorizedCloud
            ),
            Some("compression_sensitivity_blocked")
        );
        assert_eq!(
            reason_for(&evaluation, CompressionCandidateKind::CurrentTaskModel),
            Some("compression_sensitivity_blocked")
        );
    }

    #[test]
    fn latency_cost_and_loss_risk_are_evaluated_with_reuse_threshold() {
        let mut input = base_input();
        input.latency_budget_ms = 5;
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert!(
            evaluation
                .assessments
                .iter()
                .all(|assessment| assessment.skip_reason.as_deref()
                    == Some("compression_latency_exceeded"))
        );

        let mut input = base_input();
        input.cost_budget_micros = 4;
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert!(evaluation.assessments.iter().all(
            |assessment| assessment.skip_reason.as_deref() == Some("compression_cost_exceeded")
        ));

        let mut input = base_input();
        input.candidates = candidates(10, 5, MAX_COMPRESSION_LOSS_RISK_PERCENT + 1);
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert!(evaluation.assessments.iter().all(|assessment| {
            assessment.skip_reason.as_deref() == Some("compression_loss_risk_too_high")
        }));

        let mut input = base_input();
        input.reuse_percent = HIGH_REUSE_PERCENT;
        input.candidates = candidates(10, 5, HIGH_REUSE_MAX_LOSS_RISK_PERCENT + 1);
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert!(evaluation.assessments.iter().all(|assessment| {
            assessment.skip_reason.as_deref() == Some("compression_loss_risk_too_high")
        }));

        input.candidates = candidates(10, 5, HIGH_REUSE_MAX_LOSS_RISK_PERCENT);
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert_eq!(evaluation.applied_count, 5);
    }

    #[test]
    fn invalid_inputs_fail_closed() {
        let mut input = base_input();
        input.density_percent = 101;
        assert_eq!(
            evaluate_compression(&input).expect_err("density").label(),
            "context_compression_input"
        );
        let mut input = base_input();
        input.reuse_percent = 101;
        assert_eq!(
            evaluate_compression(&input).expect_err("reuse").label(),
            "context_compression_input"
        );
        let mut input = base_input();
        input.latency_budget_ms = MAX_COMPRESSION_BUDGET + 1;
        assert_eq!(
            evaluate_compression(&input)
                .expect_err("latency budget")
                .label(),
            "context_compression_input"
        );
        let mut input = base_input();
        input.candidates.pop();
        assert_eq!(
            evaluate_compression(&input)
                .expect_err("candidate count")
                .label(),
            "context_compression_input"
        );
        let mut input = base_input();
        input.candidates.swap(0, 1);
        assert_eq!(
            evaluate_compression(&input)
                .expect_err("candidate order")
                .label(),
            "context_compression_input"
        );
        let mut input = base_input();
        input.candidates[0].loss_risk_percent = 101;
        assert_eq!(
            evaluate_compression(&input).expect_err("loss risk").label(),
            "context_compression_input"
        );
        let mut input = base_input();
        input.cost_budget_micros = MAX_COMPRESSION_BUDGET + 1;
        assert_eq!(
            evaluate_compression(&input)
                .expect_err("cost budget")
                .label(),
            "context_compression_input"
        );
        let mut input = base_input();
        input.candidates[0].latency_ms = MAX_COMPRESSION_BUDGET + 1;
        assert_eq!(
            evaluate_compression(&input)
                .expect_err("candidate latency")
                .label(),
            "context_compression_input"
        );
        let mut input = base_input();
        input.candidates[0].cost_micros = MAX_COMPRESSION_BUDGET + 1;
        assert_eq!(
            evaluate_compression(&input)
                .expect_err("candidate cost")
                .label(),
            "context_compression_input"
        );
    }

    #[test]
    fn overlapping_skip_conditions_follow_the_recorded_order() {
        // Local-only wins over the profile gate for external candidates.
        let mut input = base_input();
        input.local_only_project = true;
        input.profile_allow_external_processing = false;
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert_eq!(
            reason_for(&evaluation, CompressionCandidateKind::CurrentTaskModel),
            Some("local_only_external_blocked")
        );

        // Route authorization wins over confidentiality for the cloud
        // candidate, while the current-task model reaches confidentiality.
        let mut input = base_input();
        input.cloud_route_authorized = false;
        input.sensitivity = CompressionSensitivity::Confidential;
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert_eq!(
            reason_for(
                &evaluation,
                CompressionCandidateKind::InexpensiveAuthorizedCloud
            ),
            Some("compression_route_unauthorized")
        );
        assert_eq!(
            reason_for(&evaluation, CompressionCandidateKind::CurrentTaskModel),
            Some("compression_sensitivity_blocked")
        );

        // Insufficient density wins over over-budget latency.
        let mut input = base_input();
        input.density_percent = MIN_COMPRESSION_DENSITY_PERCENT - 1;
        input.latency_budget_ms = 1;
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert!(evaluation.assessments.iter().all(|assessment| {
            assessment.skip_reason.as_deref() == Some("compression_insufficient_benefit")
        }));

        // Latency wins over cost, and cost wins over loss risk.
        let mut input = base_input();
        input.latency_budget_ms = 1;
        input.cost_budget_micros = 1;
        input.candidates = candidates(10, 10, 99);
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert!(evaluation.assessments.iter().all(|assessment| {
            assessment.skip_reason.as_deref() == Some("compression_latency_exceeded")
        }));

        let mut input = base_input();
        input.cost_budget_micros = 1;
        input.candidates = candidates(10, 10, 99);
        let evaluation = evaluate_compression(&input).expect("evaluate");
        assert!(evaluation.assessments.iter().all(|assessment| {
            assessment.skip_reason.as_deref() == Some("compression_cost_exceeded")
        }));
    }
}
