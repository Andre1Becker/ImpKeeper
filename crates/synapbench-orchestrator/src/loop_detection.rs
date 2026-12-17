//! Loop detection API over the storage boundary: host-recorded step outcomes,
//! bounded stop evidence and explicit strategy changes.

use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_storage::{
    LoopStop, StepOutcome, StepOutcomeInput, StepOutcomeResult, StrategyChange,
    StrategyChangeRequest,
};

use crate::{Orchestrator, OrchestratorError};

impl Orchestrator {
    pub fn record_step_outcome(
        &mut self,
        input: StepOutcomeInput<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<StepOutcomeResult, OrchestratorError> {
        Ok(self.db.record_step_outcome(input, clock, redactor)?)
    }

    pub fn list_step_outcomes(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<StepOutcome>, OrchestratorError> {
        Ok(self.db.list_step_outcomes(project_id, task_id)?)
    }

    pub fn list_loop_stops(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<LoopStop>, OrchestratorError> {
        Ok(self.db.list_loop_stops(project_id, task_id)?)
    }

    pub fn record_strategy_change(
        &mut self,
        request: StrategyChangeRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<StrategyChange, OrchestratorError> {
        Ok(self.db.record_strategy_change(request, clock, redactor)?)
    }
}
