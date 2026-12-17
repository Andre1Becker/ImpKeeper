//! WP06 quota ledger, `waiting_for_quota` wait transition, failover decision
//! records and durable circuit-breaker wrappers over the storage boundary.

use synapbench_core::clock::Clock;
use synapbench_core::quota::{FailureClass, LimitScope, QuotaWindow};
use synapbench_core::redaction::PayloadRedactor;
use synapbench_storage::{
    BreakerState, CircuitBreakerRecord, FailoverDecision, FailoverDecisionDraft,
    QuotaReservationLine, QuotaReserveDraft, QuotaSnapshot, QuotaSnapshotDraft, QuotaWaitDraft,
    Task,
};

use crate::{Orchestrator, OrchestratorError};

impl Orchestrator {
    pub fn record_quota_snapshot(
        &mut self,
        draft: QuotaSnapshotDraft<'_>,
        clock: &dyn Clock,
    ) -> Result<QuotaSnapshot, OrchestratorError> {
        Ok(self.db.record_quota_snapshot(draft, clock)?)
    }

    pub fn latest_quota_snapshot(
        &self,
        project_id: &str,
        scope: LimitScope,
        scope_ref: &str,
        window: QuotaWindow,
    ) -> Result<Option<QuotaSnapshot>, OrchestratorError> {
        Ok(self
            .db
            .latest_quota_snapshot(project_id, scope, scope_ref, window)?)
    }

    pub fn reserve_quota(
        &mut self,
        draft: QuotaReserveDraft<'_>,
        clock: &dyn Clock,
    ) -> Result<Vec<QuotaReservationLine>, OrchestratorError> {
        Ok(self.db.reserve_quota(draft, clock)?)
    }

    pub fn settle_quota(
        &mut self,
        project_id: &str,
        reservation_id: &str,
        actuals: &[u64],
        clock: &dyn Clock,
    ) -> Result<Vec<QuotaReservationLine>, OrchestratorError> {
        Ok(self
            .db
            .settle_quota(project_id, reservation_id, actuals, clock)?)
    }

    pub fn release_quota(
        &mut self,
        project_id: &str,
        reservation_id: &str,
        clock: &dyn Clock,
    ) -> Result<Vec<QuotaReservationLine>, OrchestratorError> {
        Ok(self.db.release_quota(project_id, reservation_id, clock)?)
    }

    pub fn quota_reservation_lines(
        &self,
        project_id: &str,
        reservation_id: &str,
    ) -> Result<Vec<QuotaReservationLine>, OrchestratorError> {
        Ok(self
            .db
            .list_quota_reservation_lines(project_id, reservation_id)?)
    }

    pub fn wait_for_quota(
        &mut self,
        draft: QuotaWaitDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self.db.wait_for_quota(draft, clock, redactor)?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_failover_decision(
        &mut self,
        draft: FailoverDecisionDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<FailoverDecision, OrchestratorError> {
        Ok(self.db.record_failover_decision(draft, clock, redactor)?)
    }

    pub fn list_failover_decisions(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<FailoverDecision>, OrchestratorError> {
        Ok(self.db.list_failover_decisions(project_id, task_id)?)
    }

    pub fn breaker_state(
        &mut self,
        project_id: &str,
        breaker_key: &str,
        clock: &dyn Clock,
    ) -> Result<CircuitBreakerRecord, OrchestratorError> {
        Ok(self.db.breaker_state(project_id, breaker_key, clock)?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_breaker_failure(
        &mut self,
        project_id: &str,
        breaker_key: &str,
        failure_class: FailureClass,
        failure_threshold: u32,
        open_duration_s: i64,
        clock: &dyn Clock,
    ) -> Result<CircuitBreakerRecord, OrchestratorError> {
        Ok(self.db.record_breaker_failure(
            project_id,
            breaker_key,
            failure_class,
            failure_threshold,
            open_duration_s,
            clock,
        )?)
    }

    pub fn record_breaker_success(
        &mut self,
        project_id: &str,
        breaker_key: &str,
        clock: &dyn Clock,
    ) -> Result<CircuitBreakerRecord, OrchestratorError> {
        Ok(self
            .db
            .record_breaker_success(project_id, breaker_key, clock)?)
    }

    pub fn list_breaker_records(
        &self,
        project_id: &str,
    ) -> Result<Vec<CircuitBreakerRecord>, OrchestratorError> {
        Ok(self.db.list_breaker_records(project_id)?)
    }

    /// Read-only helper for callers that only hold a `BreakerState`.
    pub fn breaker_is_open(state: BreakerState) -> bool {
        state == BreakerState::Open
    }
}
