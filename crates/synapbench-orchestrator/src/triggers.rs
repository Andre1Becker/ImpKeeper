//! Trigger and scheduling API over the storage boundary: explicit activation,
//! deterministic host ticks, dry runs and bounded history.

use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_storage::{
    TriggerControl, TriggerDefinition, TriggerDraft, TriggerFiring, TriggerPlan,
    TriggerUpdateRequest,
};

use crate::{Orchestrator, OrchestratorError};

impl Orchestrator {
    pub fn create_trigger(
        &mut self,
        project_id: &str,
        draft: &TriggerDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<TriggerDefinition, OrchestratorError> {
        Ok(self.db.create_trigger(project_id, draft, clock, redactor)?)
    }

    pub fn update_trigger(
        &mut self,
        request: TriggerUpdateRequest<'_>,
        draft: &TriggerDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<TriggerDefinition, OrchestratorError> {
        Ok(self.db.update_trigger(request, draft, clock, redactor)?)
    }

    pub fn activate_trigger(
        &mut self,
        control: TriggerControl<'_>,
        clock: &dyn Clock,
    ) -> Result<TriggerDefinition, OrchestratorError> {
        Ok(self.db.activate_trigger(control, clock)?)
    }

    pub fn pause_trigger(
        &mut self,
        control: TriggerControl<'_>,
        clock: &dyn Clock,
    ) -> Result<TriggerDefinition, OrchestratorError> {
        Ok(self.db.pause_trigger(control, clock)?)
    }

    pub fn cancel_trigger(
        &mut self,
        control: TriggerControl<'_>,
        clock: &dyn Clock,
    ) -> Result<TriggerDefinition, OrchestratorError> {
        Ok(self.db.cancel_trigger(control, clock)?)
    }

    pub fn get_trigger(
        &self,
        project_id: &str,
        trigger_id: &str,
    ) -> Result<TriggerDefinition, OrchestratorError> {
        Ok(self.db.get_trigger(project_id, trigger_id)?)
    }

    pub fn list_triggers(
        &self,
        project_id: &str,
    ) -> Result<Vec<TriggerDefinition>, OrchestratorError> {
        Ok(self.db.list_triggers(project_id)?)
    }

    pub fn evaluate_due_triggers(
        &mut self,
        project_id: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Vec<TriggerFiring>, OrchestratorError> {
        Ok(self.db.evaluate_due_triggers(project_id, clock, redactor)?)
    }

    pub fn dry_run_triggers(
        &self,
        project_id: &str,
        now: i64,
    ) -> Result<Vec<TriggerPlan>, OrchestratorError> {
        Ok(self.db.dry_run_triggers(project_id, now)?)
    }

    pub fn list_trigger_firings(
        &self,
        project_id: &str,
        trigger_id: &str,
    ) -> Result<Vec<TriggerFiring>, OrchestratorError> {
        Ok(self.db.list_trigger_firings(project_id, trigger_id)?)
    }
}
