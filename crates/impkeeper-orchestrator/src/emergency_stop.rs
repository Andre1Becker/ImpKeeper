//! Persistent emergency-stop host API: activation, selective owner release,
//! read-only reporting and WP02 temporary-grant invalidation.

use impkeeper_core::clock::Clock;
use impkeeper_security::broker::Broker;
use impkeeper_storage::{
    EmergencyStopHistoryEntry, EmergencyStopReport, EmergencyStopState, EmergencyTaskRef,
};

use crate::{Orchestrator, OrchestratorError};

impl Orchestrator {
    pub fn emergency_stop_state(&self) -> Result<EmergencyStopState, OrchestratorError> {
        Ok(self.db.emergency_stop_state()?)
    }

    pub fn emergency_stop_report(&self) -> Result<EmergencyStopReport, OrchestratorError> {
        Ok(self.db.emergency_stop_report()?)
    }

    pub fn emergency_stop_history(
        &self,
    ) -> Result<Vec<EmergencyStopHistoryEntry>, OrchestratorError> {
        Ok(self.db.emergency_stop_history()?)
    }

    /// Read-only per-task gate: `None` means clear, otherwise the fixed label
    /// (`emergency_stop_active` or `emergency_stop_not_released`).
    pub fn emergency_stop_task_gate(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Option<&'static str>, OrchestratorError> {
        Ok(self.db.emergency_stop_task_gate(project_id, task_id)?)
    }

    /// Activate the durable stop as a trusted host action. When a WP02 broker
    /// is supplied, every active temporary grant (expiring or one-time) is
    /// revoked there as well; the durable stop state is committed first, so a
    /// revocation failure returns a fixed authority label while containment
    /// remains active. No model, provider or worker call is made.
    pub fn activate_emergency_stop(
        &mut self,
        actor: &str,
        broker: Option<&Broker>,
        clock: &dyn Clock,
    ) -> Result<EmergencyStopReport, OrchestratorError> {
        let report = self.db.activate_emergency_stop(actor, clock)?;
        if let Some(broker) = broker {
            broker
                .revoke_temporary_grants()
                .map_err(|_| OrchestratorError::Authority("emergency_stop_grant_revoke_failed"))?;
        }
        Ok(report)
    }

    /// Explicit owner release with a selective task list; release never
    /// resumes work, schedules, triggers, approvals or grants. Supply the
    /// broker for the deployment's grant store; `None` is for brokerless hosts.
    /// A failed revocation leaves the durable stop active (ADR 0166).
    pub fn release_emergency_stop(
        &mut self,
        actor: &str,
        expected_version: u32,
        selected: &[EmergencyTaskRef],
        broker: Option<&Broker>,
        clock: &dyn Clock,
    ) -> Result<EmergencyStopReport, OrchestratorError> {
        if let Some(broker) = broker {
            let state = self.db.emergency_stop_state()?;
            // Refuse here rather than letting a later transaction accept a
            // version we never checked if another connection activates a stop.
            if !state.active {
                return Err(impkeeper_storage::StorageError::Emergency(
                    "emergency_stop_not_active",
                )
                .into());
            }
            if state.version != expected_version {
                return Err(impkeeper_storage::StorageError::Emergency(
                    "emergency_stop_version_conflict",
                )
                .into());
            }
            broker
                .revoke_temporary_grants_for_release(
                    state.activated_at.unwrap_or(i64::MAX),
                    clock.now_unix_seconds(),
                )
                .map_err(|_| OrchestratorError::Authority("emergency_stop_grant_revoke_failed"))?;
        }
        Ok(self
            .db
            .release_emergency_stop(actor, expected_version, selected, clock)?)
    }
}
