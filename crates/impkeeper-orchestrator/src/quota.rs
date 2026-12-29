//! WP06 quota ledger, `waiting_for_quota` wait transition, failover decision
//! records and durable circuit-breaker wrappers over the storage boundary.

use impkeeper_core::clock::Clock;
use impkeeper_core::live::LiveRouteKey;
use impkeeper_core::quota::{
    FailureClass, LimitScope, PlanQuotaReadingClass, QuotaLabel, QuotaWindow,
};
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_providers::quota_probe::PlanQuotaReading;
use impkeeper_storage::{
    BreakerState, CircuitBreakerRecord, FailoverDecision, FailoverDecisionDraft,
    QuotaReservationLine, QuotaReserveDraft, QuotaSnapshot, QuotaSnapshotDraft, QuotaWaitDraft,
    StorageError, Task,
};

use crate::{Orchestrator, OrchestratorError};

/// Result of recording one classified plan-quota probe reading at the account
/// scope: the fixed classification label and the snapshots appended through
/// the unchanged `record_quota_snapshot` API (empty for `unsupported` and
/// `stale`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanQuotaRecord {
    pub class: PlanQuotaReadingClass,
    pub snapshots: Vec<QuotaSnapshot>,
}

impl Orchestrator {
    /// Record one classified plan-quota probe reading at the account scope
    /// `provider:account_id` through the unchanged `record_quota_snapshot` API
    /// (beta C4, ADR 0199). The reading is re-classified at `clock` before any
    /// write: a `reported` reading whose recorded age exceeds
    /// `PLAN_QUOTA_READING_STALE_AFTER_SECONDS` or whose provider reset has
    /// passed records nothing and returns class `stale`. `reported`
    /// observations keep their provider `window_label` and reset; `unknown`
    /// records one session and one weekly `label = unknown` row with null
    /// limit, used, reset and window label (never zero, no invented reset);
    /// `unsupported` and `stale` record nothing. A reading that does not
    /// belong to `route` fails closed with `invalid_input` and writes nothing.
    pub fn record_plan_quota_reading(
        &mut self,
        project_id: &str,
        route: &LiveRouteKey,
        reading: &PlanQuotaReading,
        clock: &dyn Clock,
    ) -> Result<PlanQuotaRecord, OrchestratorError> {
        if !reading.matches_route(route) {
            return Err(StorageError::InvalidInput("plan_quota_route".to_string()).into());
        }
        let scope_ref = format!("{}:{}", route.provider, route.account_id);
        let class = reading.classify_at(clock.now_unix_seconds());
        match reading {
            PlanQuotaReading::Reported { observations, .. } => {
                if class == PlanQuotaReadingClass::Stale {
                    return Ok(PlanQuotaRecord {
                        class: PlanQuotaReadingClass::Stale,
                        snapshots: Vec::new(),
                    });
                }
                let mut snapshots = Vec::with_capacity(observations.len());
                for observation in observations {
                    snapshots.push(self.record_quota_snapshot(
                        QuotaSnapshotDraft {
                            project_id,
                            scope: LimitScope::Account,
                            scope_ref: &scope_ref,
                            window: observation.window,
                            label: observation.label,
                            limit_value: Some(observation.limit_value),
                            used_value: Some(observation.used_value),
                            reset_at: observation.reset_at,
                            window_label: Some(observation.window_label),
                        },
                        clock,
                    )?);
                }
                Ok(PlanQuotaRecord {
                    class: PlanQuotaReadingClass::Reported,
                    snapshots,
                })
            }
            PlanQuotaReading::Unknown { .. } => {
                let mut snapshots = Vec::with_capacity(2);
                for window in [QuotaWindow::Session, QuotaWindow::Weekly] {
                    snapshots.push(self.record_quota_snapshot(
                        QuotaSnapshotDraft {
                            project_id,
                            scope: LimitScope::Account,
                            scope_ref: &scope_ref,
                            window,
                            label: QuotaLabel::Unknown,
                            limit_value: None,
                            used_value: None,
                            reset_at: None,
                            window_label: None,
                        },
                        clock,
                    )?);
                }
                Ok(PlanQuotaRecord {
                    class: PlanQuotaReadingClass::Unknown,
                    snapshots,
                })
            }
            PlanQuotaReading::Unsupported { .. } => Ok(PlanQuotaRecord {
                class: PlanQuotaReadingClass::Unsupported,
                snapshots: Vec::new(),
            }),
            PlanQuotaReading::Stale { .. } => Ok(PlanQuotaRecord {
                class: PlanQuotaReadingClass::Stale,
                snapshots: Vec::new(),
            }),
        }
    }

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
