//! WP06 slice 5 orchestrator wrappers over labelled quota and cost telemetry
//! evidence. Every call is explicit trusted-host work; no provider, model,
//! worker or network call is made and no authority or spending is granted.

use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_storage::{CostEvidenceDraft, CostEvidenceRecord, CostEvidenceSummary};

use crate::{Orchestrator, OrchestratorError};

impl Orchestrator {
    pub fn record_cost_evidence(
        &mut self,
        draft: CostEvidenceDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CostEvidenceRecord, OrchestratorError> {
        Ok(self.db.record_cost_evidence(draft, clock, redactor)?)
    }

    pub fn list_cost_evidence(
        &self,
        project_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<CostEvidenceRecord>, OrchestratorError> {
        Ok(self.db.list_cost_evidence(project_id, after_seq, limit)?)
    }

    pub fn cost_evidence_summary(
        &self,
        project_id: &str,
    ) -> Result<CostEvidenceSummary, OrchestratorError> {
        Ok(self.db.cost_evidence_summary(project_id)?)
    }
}
