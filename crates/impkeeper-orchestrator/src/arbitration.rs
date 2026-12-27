//! Explicit selection among conflicting non-write agent results (ADR 0180).

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_security::approvals::{ApprovalScope, ApprovalStatus};
use impkeeper_security::policy::RiskTier;
use impkeeper_storage::{
    ResultCandidateInput, ResultConflict, ResultSelection, ResultSelectionRequest, StorageError,
};
use serde_json::json;

use crate::conflicts::{CONFLICT_TOOL, ConflictPromotionAuthority, check_exact_approval};
use crate::{Orchestrator, OrchestratorError};

pub const RESULT_SELECTION_OPERATION: &str = "select_result";

/// Canonical approval scope for an owner choosing one result from the exact
/// candidate set identified by `expected_candidates`.
pub fn result_selection_approval_scope(
    request: &ResultSelectionRequest<'_>,
    candidate: &str,
    result_digest: &str,
) -> ApprovalScope {
    ApprovalScope {
        project_id: request.project_id.to_string(),
        task_id: request.task_id.to_string(),
        tool: CONFLICT_TOOL.to_string(),
        operation: RESULT_SELECTION_OPERATION.to_string(),
        target: request.subject.to_string(),
        parameters: json!({
            "attempt": request.attempt,
            "expected_candidates": request.expected_candidates,
            "candidate": candidate,
            "result_digest": result_digest,
        }),
        credential_scope: Vec::new(),
        risk: RiskTier::R2Modify,
    }
}

impl Orchestrator {
    pub fn register_result_candidate(
        &mut self,
        input: ResultCandidateInput<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(), OrchestratorError> {
        Ok(self.db.register_result_candidate(input, clock, redactor)?)
    }

    pub fn list_result_conflicts(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<ResultConflict>, OrchestratorError> {
        Ok(self.db.list_result_conflicts(project_id, task_id)?)
    }

    /// Evidence comparison, or independent review. Owner decisions go through
    /// [`Self::select_result_as_owner`].
    pub fn select_result(
        &mut self,
        request: ResultSelectionRequest<'_>,
        selection: ResultSelection<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ResultConflict, OrchestratorError> {
        if matches!(selection, ResultSelection::Owner { .. }) {
            return Err(OrchestratorError::Authority("approval_missing"));
        }
        Ok(self
            .db
            .resolve_result_conflict(request, selection, clock, redactor)?)
    }

    /// The recorded decider is the approver of the matching approval, never a
    /// caller-supplied name.
    pub fn select_result_as_owner(
        &mut self,
        request: ResultSelectionRequest<'_>,
        candidate: &str,
        authority: &ConflictPromotionAuthority<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ResultConflict, OrchestratorError> {
        let digest = self
            .db
            .list_result_conflicts(request.project_id, request.task_id)?
            .into_iter()
            .find(|c| c.attempt == request.attempt && c.subject == request.subject)
            .ok_or(StorageError::Conflict("result_conflict_not_found"))?
            .candidates
            .into_iter()
            .find(|c| c.candidate == candidate)
            .ok_or(StorageError::Conflict("result_candidate_missing"))?
            .result_digest;
        check_exact_approval(
            &self.db,
            request.project_id,
            request.task_id,
            authority,
            &result_selection_approval_scope(&request, candidate, &digest),
            clock,
        )?;
        let actor = approver(authority)?;
        Ok(self.db.resolve_result_conflict(
            request,
            ResultSelection::Owner {
                actor: &actor,
                candidate,
            },
            clock,
            redactor,
        )?)
    }
}

/// The one approver behind every listed approval.
fn approver(authority: &ConflictPromotionAuthority<'_>) -> Result<String, OrchestratorError> {
    let denied = || OrchestratorError::Authority("approval_denied");
    let stores = authority.stores.as_ref().ok_or_else(denied)?;
    let mut approver: Option<String> = None;
    for approval_id in &authority.refs.approval_ids {
        let Some(ApprovalStatus::Approved { decided_by, .. }) =
            stores.approvals.get(approval_id).map(|a| a.status)
        else {
            return Err(denied());
        };
        if approver.as_ref().is_some_and(|known| *known != decided_by) {
            return Err(denied());
        }
        approver = Some(decided_by);
    }
    approver.ok_or_else(denied)
}
