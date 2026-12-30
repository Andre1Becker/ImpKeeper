//! WP06 slice 5 orchestrator wrappers over labelled quota and cost telemetry
//! evidence. Every call is explicit trusted-host work; no provider, model,
//! worker or network call is made and no authority or spending is granted.

use impkeeper_core::clock::Clock;
use impkeeper_core::performance_registry::{PerformanceRegistry, PerformanceRegistryRequest};
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_core::telemetry::{
    AnalyticsReadModel, AnalyticsRequest, TaskTrace, TelemetryExport, UsageReport,
};
use impkeeper_storage::{CostEvidenceDraft, CostEvidenceRecord, CostEvidenceSummary};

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

    /// Read-only WP10 derived task trace. Writes nothing, invokes no provider
    /// and changes no authority.
    pub fn task_trace(
        &self,
        project_id: &str,
        task_id: &str,
        limit: u32,
    ) -> Result<TaskTrace, OrchestratorError> {
        Ok(self.db.task_trace(project_id, task_id, limit)?)
    }

    /// Read-only WP10 labelled usage report over the retained rows of one task.
    pub fn task_usage_report(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<UsageReport, OrchestratorError> {
        Ok(self.db.task_usage_report(project_id, task_id)?)
    }

    /// Read-only WP10 project analytics read model over retained rows.
    pub fn project_analytics_read_model(
        &self,
        request: &AnalyticsRequest,
    ) -> Result<AnalyticsReadModel, OrchestratorError> {
        Ok(self.db.project_analytics_read_model(request)?)
    }

    /// Read-only WP10 redacted single-line JSON export of trace and report.
    pub fn export_task_telemetry(
        &self,
        project_id: &str,
        task_id: &str,
        limit: u32,
        redactor: &dyn PayloadRedactor,
    ) -> Result<TelemetryExport, OrchestratorError> {
        Ok(self
            .db
            .export_task_telemetry(project_id, task_id, limit, redactor)?)
    }

    /// Read-only WP10 project Model Performance Registry over retained rows.
    pub fn performance_registry(
        &self,
        request: &PerformanceRegistryRequest,
    ) -> Result<PerformanceRegistry, OrchestratorError> {
        Ok(self.db.performance_registry(request)?)
    }
}
