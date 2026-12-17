//! Source-labelled ETA host API over the storage boundary.

use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_storage::{EtaBoundDraft, EtaValue};

use crate::{Orchestrator, OrchestratorError};

impl Orchestrator {
    pub fn set_eta_bound(
        &mut self,
        draft: EtaBoundDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<EtaValue, OrchestratorError> {
        Ok(self.db.set_eta_bound(draft, clock, redactor)?)
    }

    pub fn task_eta(&self, project_id: &str, task_id: &str) -> Result<EtaValue, OrchestratorError> {
        Ok(self.db.task_eta(project_id, task_id)?)
    }

    pub fn attempt_eta(
        &self,
        project_id: &str,
        task_id: &str,
        attempt: u32,
    ) -> Result<EtaValue, OrchestratorError> {
        Ok(self.db.attempt_eta(project_id, task_id, attempt)?)
    }

    pub fn slot_eta(
        &self,
        project_id: &str,
        task_id: &str,
        slot: &str,
    ) -> Result<EtaValue, OrchestratorError> {
        Ok(self.db.slot_eta(project_id, task_id, slot)?)
    }

    pub fn list_eta_history(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<EtaValue>, OrchestratorError> {
        Ok(self.db.list_eta_history(project_id, task_id)?)
    }
}
