//! Orchestrator operation for the checkpoint fork (Q275, ADR 0179).

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_storage::{ForkRequest, TaskFork};

use crate::{
    AuthorityStores, Orchestrator, OrchestratorError, TaskAuthorityRefs, TaskRevalidation,
    evaluate_authority,
};

impl Orchestrator {
    /// Forks a task from a recorded checkpoint. Trusted facts and, when
    /// supplied, authority references are re-checked against the new task ID
    /// before any write; nothing is inherited from the origin.
    pub fn fork_task(
        &mut self,
        request: &ForkRequest<'_>,
        facts: &TaskRevalidation,
        authority: Option<(&AuthorityStores<'_>, &TaskAuthorityRefs)>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<TaskFork, OrchestratorError> {
        let now = clock.now_unix_seconds();
        if let Some(label) = facts.block_reason(now) {
            return Err(OrchestratorError::Authority(label));
        }
        if let Some((stores, refs)) = authority
            && let Some(label) = evaluate_authority(
                &self.db,
                stores,
                request.project_id,
                request.new_task_id,
                refs,
                now,
            )?
        {
            return Err(OrchestratorError::Authority(label));
        }
        Ok(self.db.fork_task(request, clock, redactor)?)
    }
}
