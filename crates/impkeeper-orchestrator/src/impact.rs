//! Per-task impact-budget admission wrapper over the storage boundary and the
//! canonical WP02 approval scope for over-budget actions (Round 22 Q279,
//! orchestrator contract 40, schema 37, ADR 0151).

use impkeeper_core::clock::Clock;
use impkeeper_core::impact::{
    ImpactBound, ImpactBudget, ImpactDeclaration, ImpactEvaluation, is_valid_action_id,
};
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_security::approvals::ApprovalScope;
use impkeeper_security::policy::{Decision, PolicyEngine, PolicyRequest, Profile, RiskTier};
use impkeeper_storage::{
    IMPACT_APPROVAL_OPERATION, IMPACT_APPROVAL_RISK, IMPACT_APPROVAL_TOOL, ImpactAdmissionOutcome,
    ImpactAdmitRequest, ImpactLedgerRow, LeaseProof, PendingImpactApproval, StorageError,
};

use crate::{Orchestrator, OrchestratorError};

/// Trusted-host draft for one guarded action's impact admission. The effective
/// budget is never supplied by the caller: it is resolved from the WP02
/// project policy inside the boundary, so a caller cannot widen or bypass a
/// configured override.
#[derive(Debug, Clone)]
pub struct ImpactActionDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub action_id: &'a str,
    /// Operation label of the guarded action, evaluated against the WP02
    /// project policy (`denied_operations`) before any budget work.
    pub operation: &'a str,
    pub declaration: &'a ImpactDeclaration,
    /// Existing approval id to consume for this over-budget action.
    pub approval_id: Option<&'a str>,
    /// Optional absolute expiry for a newly created pending approval.
    pub approval_expires_at: Option<i64>,
}

/// Canonical WP02 approval scope bound to the exact over-budget action:
/// project, task, tool `impact_budget`, operation `impact_budget_exceeded`,
/// target `action_id`, the canonical declaration, effective budget and the
/// exceeded bound labels, with risk `R2Modify` and no credential scope.
pub fn impact_budget_approval_scope(
    project_id: &str,
    task_id: &str,
    action_id: &str,
    declaration: &ImpactDeclaration,
    budget: &ImpactBudget,
    exceeded: &[ImpactBound],
) -> ApprovalScope {
    let parameters = impkeeper_storage::Database::impact_scope_parameters(
        action_id,
        declaration,
        budget,
        exceeded,
    );
    ApprovalScope {
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        tool: IMPACT_APPROVAL_TOOL.to_string(),
        operation: IMPACT_APPROVAL_OPERATION.to_string(),
        target: action_id.to_string(),
        parameters,
        credential_scope: Vec::new(),
        risk: RiskTier::R2Modify,
    }
}

/// Maps a policy denial reason to a fixed label; unknown reasons stay
/// fail-closed behind a fixed label instead of leaking free text.
fn policy_denial_label(reason: &str) -> &'static str {
    match reason {
        "cross_project_denied" => "cross_project_denied",
        "isolation_unavailable" => "isolation_unavailable",
        "budget_exhausted" => "budget_exhausted",
        "denied_by_project_policy" => "denied_by_project_policy",
        "observer_is_read_only" => "observer_is_read_only",
        "custom_not_configured" => "custom_not_configured",
        _ => "denied_by_policy",
    }
}

/// Evaluates the guarded action's declared operation against the WP02 policy
/// for the same project. The most permissive profile/risk combination is
/// used (`Profile::Autonomous`, `RiskTier::R2Modify`) so only an explicit
/// project-policy denial (or a cross-project, isolation or budget denial)
/// refuses here; profile narrowing stays with the existing policy boundary.
fn policy_denial(policy: &PolicyEngine, project_id: &str, operation: &str) -> Option<&'static str> {
    let request = PolicyRequest {
        profile: Profile::Autonomous,
        risk: RiskTier::R2Modify,
        operation: operation.to_string(),
        caller_project: project_id.to_string(),
        target_project: project_id.to_string(),
        isolation_required: false,
        isolation_satisfied: true,
        budget_exhausted: false,
        untrusted_context: None,
    };
    match policy.evaluate(&request) {
        Decision::Deny { reason } => Some(policy_denial_label(&reason)),
        Decision::Allow { .. } | Decision::Ask { .. } => None,
    }
}

impl Orchestrator {
    /// Admission of the runner's own tool against the host policy. `None` when
    /// no budget is configured for the project. Over budget, the decided
    /// (approved or denied) approval of exactly this action's canonical scope
    /// is presented; `approval_id` of the draft is ignored.
    pub(crate) fn admit_host_action(
        &mut self,
        draft: &ImpactActionDraft<'_>,
        proof: LeaseProof<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Option<ImpactAdmissionOutcome>, OrchestratorError> {
        let policy = self.host_policy.clone();
        let Some(budget) = policy.impact_budget_for(draft.project_id) else {
            return Ok(None);
        };
        let evaluation = self.db.evaluate_impact_budget(
            draft.project_id,
            draft.task_id,
            draft.action_id,
            draft.declaration,
            &budget,
        )?;
        let approval_id = if evaluation.within_budget() {
            None
        } else {
            let scope = impact_budget_approval_scope(
                draft.project_id,
                draft.task_id,
                draft.action_id,
                draft.declaration,
                &budget,
                &evaluation.exceeded,
            );
            self.db.decided_impact_approval(&scope.request_hash())?
        };
        let draft = ImpactActionDraft {
            approval_id: approval_id.as_deref(),
            ..draft.clone()
        };
        self.admit_impact_action(&draft, &policy, proof, clock, redactor)
            .map(Some)
    }

    /// Effective budget precedence resolved inside the boundary: the project
    /// policy override from the WP02 `PolicyEngine` when present, otherwise
    /// the named defaults (`ImpactBudget::defaults()`). An invalid configured
    /// value fails closed at the enforcement boundary before any write.
    pub fn resolved_impact_budget(&self, policy: &PolicyEngine, project_id: &str) -> ImpactBudget {
        policy.impact_budget_for(project_id).unwrap_or_default()
    }

    /// Read-only prospective evaluation without any write or approval
    /// consumption. Resolves the budget and the policy denial from the WP02
    /// policy engine for the project.
    pub fn evaluate_impact_budget(
        &self,
        project_id: &str,
        task_id: &str,
        action_id: &str,
        operation: &str,
        declaration: &ImpactDeclaration,
        policy: &PolicyEngine,
    ) -> Result<ImpactEvaluation, OrchestratorError> {
        if !is_valid_action_id(operation) {
            return Err(StorageError::Impact("impact_operation").into());
        }
        if let Some(label) = policy_denial(policy, project_id, operation) {
            return Err(OrchestratorError::Authority(label));
        }
        let effective = self.resolved_impact_budget(policy, project_id);
        Ok(self.db.evaluate_impact_budget(
            project_id,
            task_id,
            action_id,
            declaration,
            &effective,
        )?)
    }

    /// Read-only retained impact ledger rows of one task in insertion order.
    pub fn list_impact_ledger(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<ImpactLedgerRow>, OrchestratorError> {
        Ok(self.db.list_impact_ledger(project_id, task_id)?)
    }

    /// Runtime enforcement boundary for one guarded action. Policy denial for
    /// the declared operation refuses with its existing label before any
    /// budget work; the effective budget is resolved from the WP02 project
    /// policy inside the boundary and revalidated. Within budget the action
    /// proceeds exactly as before; over budget the task is parked in the
    /// visible `budget` wait (`waitingForBudget`) with one pending WP02
    /// approval bound to the exact action, or an approved one-time approval is
    /// consumed atomically with the committed ledger rows and the
    /// `approved_dispatch` event.
    pub fn admit_impact_action(
        &mut self,
        draft: &ImpactActionDraft<'_>,
        policy: &PolicyEngine,
        proof: LeaseProof<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ImpactAdmissionOutcome, OrchestratorError> {
        if !is_valid_action_id(draft.operation) {
            return Err(StorageError::Impact("impact_operation").into());
        }
        if let Some(label) = policy_denial(policy, draft.project_id, draft.operation) {
            return Err(OrchestratorError::Authority(label));
        }
        let effective = self.resolved_impact_budget(policy, draft.project_id);
        effective
            .validate()
            .map_err(|error| StorageError::Impact(error.label()))?;
        draft
            .declaration
            .validate()
            .map_err(|error| StorageError::Impact(error.label()))?;
        let evaluation = self.db.evaluate_impact_budget(
            draft.project_id,
            draft.task_id,
            draft.action_id,
            draft.declaration,
            &effective,
        )?;
        let scope = impact_budget_approval_scope(
            draft.project_id,
            draft.task_id,
            draft.action_id,
            draft.declaration,
            &effective,
            &evaluation.exceeded,
        );
        let scope_hash = scope.request_hash();
        let parameters = scope.parameters.clone();
        let credential_scope: Vec<String> = Vec::new();
        let pending = PendingImpactApproval {
            tool: IMPACT_APPROVAL_TOOL,
            operation: IMPACT_APPROVAL_OPERATION,
            target: draft.action_id,
            parameters: &parameters,
            credential_scope: &credential_scope,
            risk: IMPACT_APPROVAL_RISK,
            scope_hash: &scope_hash,
            one_time: true,
        };
        let supply_pending = draft.approval_id.is_none() && !evaluation.within_budget();
        let supply_hash = draft.approval_id.is_some();
        let request = ImpactAdmitRequest {
            project_id: draft.project_id,
            task_id: draft.task_id,
            action_id: draft.action_id,
            declaration: draft.declaration,
            budget: &effective,
            approval_id: draft.approval_id,
            approval_scope_hash: supply_hash.then_some(scope_hash.as_str()),
            pending_approval: supply_pending.then_some(&pending),
            approval_expires_at: draft.approval_expires_at,
        };
        Ok(self
            .db
            .admit_impact_action(&request, proof, clock, redactor)?)
    }
}
