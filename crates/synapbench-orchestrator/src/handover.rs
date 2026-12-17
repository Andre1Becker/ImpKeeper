//! Session rotation and provider-change handover host API: canonical
//! provider-neutral context snapshots, versioned handover records and the
//! handover attempt transition over the storage boundary.

use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_storage::{
    ContextSnapshotDraft, HandoverDraft, HandoverOutcome, TaskContextSnapshot, TaskHandover,
};

use crate::{Orchestrator, OrchestratorError};

impl Orchestrator {
    pub fn record_context_snapshot(
        &mut self,
        draft: ContextSnapshotDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<TaskContextSnapshot, OrchestratorError> {
        Ok(self.db.record_context_snapshot(draft, clock, redactor)?)
    }

    pub fn context_snapshot(
        &self,
        project_id: &str,
        task_id: &str,
        version: u32,
    ) -> Result<Option<TaskContextSnapshot>, OrchestratorError> {
        Ok(self.db.context_snapshot(project_id, task_id, version)?)
    }

    pub fn handover_task(
        &mut self,
        draft: HandoverDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<HandoverOutcome, OrchestratorError> {
        Ok(self.db.handover_task(draft, clock, redactor)?)
    }

    pub fn list_handovers(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<TaskHandover>, OrchestratorError> {
        Ok(self.db.list_handovers(project_id, task_id)?)
    }
}
