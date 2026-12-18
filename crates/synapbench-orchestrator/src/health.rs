//! WP06 slice 4 orchestrator wrappers over durable persistent faults,
//! explicitly configured active health checks and the clock gates. Every call
//! is explicit trusted-host work; no provider, model, worker or network call
//! is made and no authority or spending is granted.

use synapbench_core::clock::Clock;
use synapbench_core::quota::{FailureClass, ResetWindow};
use synapbench_core::redaction::PayloadRedactor;
use synapbench_storage::{
    ActiveHealthConfig, ActiveHealthConfigDraft, ActiveHealthProbe, PersistentFaultRecord,
    ProbeOutcome,
};

use crate::{Orchestrator, OrchestratorError};

impl Orchestrator {
    pub fn record_persistent_fault(
        &mut self,
        project_id: &str,
        breaker_key: &str,
        failure_class: FailureClass,
        clock: &dyn Clock,
    ) -> Result<PersistentFaultRecord, OrchestratorError> {
        Ok(self
            .db
            .record_persistent_fault(project_id, breaker_key, failure_class, clock)?)
    }

    pub fn clear_persistent_fault(
        &mut self,
        project_id: &str,
        breaker_key: &str,
        note: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<PersistentFaultRecord, OrchestratorError> {
        Ok(self
            .db
            .clear_persistent_fault(project_id, breaker_key, note, clock, redactor)?)
    }

    pub fn persistent_fault(
        &self,
        project_id: &str,
        breaker_key: &str,
    ) -> Result<Option<PersistentFaultRecord>, OrchestratorError> {
        Ok(self.db.persistent_fault(project_id, breaker_key)?)
    }

    pub fn persistent_fault_open(
        &self,
        project_id: &str,
        breaker_key: &str,
    ) -> Result<bool, OrchestratorError> {
        Ok(self.db.persistent_fault_open(project_id, breaker_key)?)
    }

    pub fn list_persistent_faults(
        &self,
        project_id: &str,
    ) -> Result<Vec<PersistentFaultRecord>, OrchestratorError> {
        Ok(self.db.list_persistent_faults(project_id)?)
    }

    pub fn set_active_health_config(
        &mut self,
        draft: ActiveHealthConfigDraft<'_>,
        clock: &dyn Clock,
    ) -> Result<ActiveHealthConfig, OrchestratorError> {
        Ok(self.db.set_active_health_config(draft, clock)?)
    }

    pub fn active_health_config(
        &self,
        project_id: &str,
        breaker_key: &str,
    ) -> Result<Option<ActiveHealthConfig>, OrchestratorError> {
        Ok(self.db.active_health_config(project_id, breaker_key)?)
    }

    pub fn list_active_health_configs(
        &self,
        project_id: &str,
    ) -> Result<Vec<ActiveHealthConfig>, OrchestratorError> {
        Ok(self.db.list_active_health_configs(project_id)?)
    }

    pub fn reserve_active_health_probe(
        &mut self,
        project_id: &str,
        breaker_key: &str,
        clock: &dyn Clock,
    ) -> Result<ActiveHealthProbe, OrchestratorError> {
        Ok(self
            .db
            .reserve_active_health_probe(project_id, breaker_key, clock)?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn complete_active_health_probe(
        &mut self,
        project_id: &str,
        seq: i64,
        outcome: ProbeOutcome,
        failure_threshold: u32,
        open_duration_s: i64,
        clock: &dyn Clock,
    ) -> Result<ActiveHealthProbe, OrchestratorError> {
        Ok(self.db.complete_active_health_probe(
            project_id,
            seq,
            outcome,
            failure_threshold,
            open_duration_s,
            clock,
        )?)
    }

    pub fn list_active_health_probes(
        &self,
        project_id: &str,
        breaker_key: &str,
    ) -> Result<Vec<ActiveHealthProbe>, OrchestratorError> {
        Ok(self.db.list_active_health_probes(project_id, breaker_key)?)
    }

    pub fn clock_watermark(&self) -> Result<i64, OrchestratorError> {
        Ok(self.db.clock_watermark()?)
    }

    /// Effective monotonic time (`max(clock, durable high-water mark)`), used
    /// by the quota/failover gates so a backward wall-clock jump cannot expire
    /// or release state recorded at a later time.
    pub fn effective_now(&self, clock: &dyn Clock) -> Result<i64, OrchestratorError> {
        Ok(self.db.effective_now(clock)?)
    }

    /// Deterministic DST-aware next quota-window reset boundary in the
    /// configured IANA zone. No wall-clock read beyond the injected clock.
    pub fn next_window_reset(
        &self,
        window: ResetWindow,
        zone_name: &str,
        clock: &dyn Clock,
    ) -> Result<i64, OrchestratorError> {
        let now = self.db.effective_now(clock)?;
        synapbench_providers::quota_failover::next_window_reset(window, now, zone_name)
            .map_err(OrchestratorError::Failover)
    }
}
