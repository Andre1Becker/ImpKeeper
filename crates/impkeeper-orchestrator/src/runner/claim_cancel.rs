//! Cancellation of an in-flight provider call of one claim (ADR 0168), read
//! from durable state on the runner's connection. A failed read cancels
//! nothing: the safe points still apply.

use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_storage::ClaimedTask;

use super::{RunnerError, RunnerOutcome, RunnerRequest, journal_state, released_outcome};
use crate::Orchestrator;

/// Shortest interval between two durable reads of [`ClaimCancel`].
const CANCEL_CHECK_INTERVAL: Duration = Duration::from_millis(100);

/// Why an in-flight provider call of a claim was cancelled.
#[derive(Clone, Copy)]
pub(super) enum ClaimStop {
    /// A pause, stop or cancel released the claim.
    Released,
    /// The emergency stop blocks the task; holds its safe-point label.
    Emergency(&'static str),
}

/// Cancellation signal of the provider calls of one claim (ADR 0168), read from
/// durable state on the runner's connection. A failed read cancels nothing: the
/// safe points still apply.
#[derive(Default)]
pub(super) struct ClaimCancel {
    stop: Cell<Option<ClaimStop>>,
    checked: Cell<Option<Instant>>,
}

impl ClaimCancel {
    pub(super) fn poll(
        &self,
        orch: &Orchestrator,
        request: &RunnerRequest<'_>,
        lease_epoch: u32,
    ) -> bool {
        if self.stop.get().is_some() {
            return true;
        }
        if self
            .checked
            .get()
            .is_some_and(|at| at.elapsed() < CANCEL_CHECK_INTERVAL)
        {
            return false;
        }
        self.checked.set(Some(Instant::now()));
        let database = orch.database();
        let released = database
            .get_lease(request.project_id, request.task_id)
            .is_ok_and(|lease| lease.is_none_or(|lease| lease.lease_epoch != lease_epoch));
        self.stop.set(if released {
            Some(ClaimStop::Released)
        } else {
            database
                .emergency_start_block(request.project_id, request.task_id)
                .ok()
                .flatten()
                .map(ClaimStop::Emergency)
        });
        self.stop.get().is_some()
    }

    /// The latched stop, if a poll cancelled the call.
    pub(super) fn stop(&self) -> Option<ClaimStop> {
        self.stop.get()
    }
}

/// Ends an invocation whose provider call was cancelled. It is no provider
/// failure: the owner's status stays, and only the emergency stop blocks. A
/// control that released the claim after the signal wins over that block.
#[allow(clippy::too_many_arguments)]
pub(super) fn finish_cancelled(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    stop: ClaimStop,
    claimed: &ClaimedTask,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    idem_key: &str,
    mut out: RunnerOutcome,
) -> Result<RunnerOutcome, RunnerError> {
    let ClaimStop::Emergency(label) = stop else {
        return released_outcome(orch, request, out, idem_key);
    };
    let Some(blocked) = orch.database_mut().block_claimed_task(
        request.project_id,
        request.task_id,
        claimed.lease.lease_epoch,
        label,
        clock.as_ref(),
        redactor,
    )?
    else {
        return released_outcome(orch, request, out, idem_key);
    };
    out.outcome = "failed";
    out.reason = Some(label.to_string());
    out.status = Some(blocked.status.as_str().to_string());
    out.task_version = Some(blocked.version);
    out.journal_state = journal_state(orch, request.project_id, request.task_id, idem_key);
    Ok(out)
}
