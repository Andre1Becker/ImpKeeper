//! Checkpoint drift and stagnation detection over the storage boundary:
//! versioned goal contracts, fenced progress reports and bounded stop records.

use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_storage::{
    GoalContract, GoalContractDraft, ProgressReport, ProgressReportInput, ProgressReportResult,
    StagnationStop,
};

use crate::{Orchestrator, OrchestratorError};

impl Orchestrator {
    pub fn record_goal_contract(
        &mut self,
        draft: GoalContractDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<GoalContract, OrchestratorError> {
        Ok(self.db.record_goal_contract(draft, clock, redactor)?)
    }

    pub fn record_checkpoint_progress(
        &mut self,
        input: ProgressReportInput<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ProgressReportResult, OrchestratorError> {
        Ok(self.db.record_checkpoint_progress(input, clock, redactor)?)
    }

    pub fn list_goal_contracts(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<GoalContract>, OrchestratorError> {
        Ok(self.db.list_goal_contracts(project_id, task_id)?)
    }

    pub fn list_progress_reports(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<ProgressReport>, OrchestratorError> {
        Ok(self.db.list_progress_reports(project_id, task_id)?)
    }

    pub fn list_stagnation_stops(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<StagnationStop>, OrchestratorError> {
        Ok(self.db.list_stagnation_stops(project_id, task_id)?)
    }
}
