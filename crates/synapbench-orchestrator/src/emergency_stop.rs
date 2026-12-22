//! Persistent emergency-stop host API: activation, selective owner release,
//! read-only reporting and WP02 temporary-grant invalidation.

use synapbench_core::clock::Clock;
use synapbench_security::broker::Broker;
use synapbench_storage::{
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
            let grants = broker
                .list_grants()
                .map_err(|_| OrchestratorError::Authority("emergency_stop_grant_revoke_failed"))?;
            for grant in grants {
                if grant.revoked || grant.consumed {
                    continue;
                }
                if grant.one_time || grant.expires_at.is_some() {
                    broker.revoke_grant(&grant.id).map_err(|_| {
                        OrchestratorError::Authority("emergency_stop_grant_revoke_failed")
                    })?;
                }
            }
        }
        Ok(report)
    }

    /// Explicit owner release with a selective task list; release never
    /// resumes work, schedules, triggers, approvals or grants.
    pub fn release_emergency_stop(
        &mut self,
        actor: &str,
        expected_version: u32,
        selected: &[EmergencyTaskRef],
        clock: &dyn Clock,
    ) -> Result<EmergencyStopReport, OrchestratorError> {
        Ok(self
            .db
            .release_emergency_stop(actor, expected_version, selected, clock)?)
    }
}
