//! Gate for tool dispatches that run for a task outside the runner (beta B3,
//! ADR 0198): emergency stop, lease proof, steering invalidation and impact
//! budget, in this order. The shell dispatch also resolves the project's
//! stored effective autonomy level instead of a caller-declared profile
//! (ADR 0223).

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use impkeeper_core::clock::Clock;
use impkeeper_core::impact::ImpactDeclaration;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_runtime::shell::{
    SHELL_CONTRACT_VERSION, SHELL_TOOL, ShellConfig, ShellOutcome, ShellReport, ShellStep,
    run_shell_gated,
};
use impkeeper_security::approvals::ApprovalStatus;
use impkeeper_security::policy::{PolicyEngine, Profile};
use impkeeper_storage::{ImpactAdmissionOutcome, LeaseProof, StorageError};

use crate::{ImpactActionDraft, Orchestrator, OrchestratorError};

/// Host-supplied binding of one tool dispatch to a claimed task. Model or tool
/// text never supplies any of these fields.
#[derive(Debug, Clone, Copy)]
pub struct TaskDispatch<'a> {
    pub task_id: &'a str,
    pub proof: LeaseProof<'a>,
    /// Checkpoint steps the action depends on; steering that invalidates one
    /// of them refuses the dispatch. Must not be empty.
    pub steps: &'a [i64],
    /// Names this one effect. With a configured impact budget an admitted id is
    /// not dispatched again; without one nothing records it.
    pub action_id: &'a str,
}

/// Maps a stored autonomy level to the WP02 profile preset; an unknown level
/// fails closed.
fn profile_for_level(level: &str) -> Option<Profile> {
    match level {
        "observer" => Some(Profile::Observer),
        "assistant" => Some(Profile::Assistant),
        "developer" => Some(Profile::Developer),
        "operator" => Some(Profile::Operator),
        "autonomous" => Some(Profile::Autonomous),
        _ => None,
    }
}

/// A shell report for an unreadable or unknown effective autonomy level: no
/// policy evaluation, no admission and no spawn.
fn autonomy_unavailable_report(step: &ShellStep) -> ShellReport {
    ShellReport {
        contract_version: SHELL_CONTRACT_VERSION,
        tool: SHELL_TOOL,
        operation: step.operation.clone(),
        command: step.command.clone(),
        args_count: step.args.len(),
        outcome: ShellOutcome::ToolDenied,
        events: vec!["command_denied", "tool_denied"],
        dispatched: false,
        worker_started: None,
        worker_stopped: None,
        denial_reason: Some("autonomy_unavailable".to_string()),
        wait_reason: None,
        evidence: None,
    }
}

impl Orchestrator {
    /// Lease expiry for a mid-run watch, read after the dispatch gate. A
    /// missing, foreign or stale lease returns the current clock value so the
    /// watch fails closed (expired immediately).
    pub(crate) fn task_lease_watch_expiry(
        &self,
        project_id: &str,
        task: &TaskDispatch<'_>,
        clock: &dyn Clock,
    ) -> i64 {
        match self.db.get_lease(project_id, task.task_id) {
            Ok(Some(lease))
                if lease.owner == task.proof.owner
                    && lease.lease_epoch == task.proof.lease_epoch =>
            {
                lease.expires_at
            }
            _ => clock.now_unix_seconds(),
        }
    }

    /// Read-only part of the gate, repeated immediately before an effect that
    /// follows earlier I/O.
    pub(crate) fn check_task_dispatch(
        &self,
        project_id: &str,
        task: &TaskDispatch<'_>,
        approval_id: Option<&str>,
        clock: &dyn Clock,
    ) -> Result<(), OrchestratorError> {
        if let Some(label) = self.db.emergency_start_block(project_id, task.task_id)? {
            return Err(StorageError::Emergency(label).into());
        }
        let task_id = || task.task_id.to_string();
        let Some(lease) = self.db.get_lease(project_id, task.task_id)? else {
            return Err(StorageError::LeaseNotFound { task_id: task_id() }.into());
        };
        if lease.owner != task.proof.owner || lease.lease_epoch != task.proof.lease_epoch {
            return Err(StorageError::StaleLease { task_id: task_id() }.into());
        }
        if clock.now_unix_seconds() >= lease.expires_at {
            return Err(StorageError::LeaseExpired { task_id: task_id() }.into());
        }
        if task.steps.is_empty() {
            return Err(OrchestratorError::Authority("task_dispatch_invalid"));
        }
        let records = self.db.list_steering(project_id, task.task_id)?;
        if approval_id.is_some_and(|approval_id| {
            records.iter().any(|record| {
                record
                    .invalidated_approvals
                    .iter()
                    .any(|id| id == approval_id)
            })
        }) {
            return Err(OrchestratorError::Authority("approval_invalidated"));
        }
        if records.iter().any(|record| {
            record
                .invalidated_steps
                .iter()
                .any(|step| task.steps.contains(step))
        }) {
            return Err(OrchestratorError::Authority("steering_invalidated"));
        }
        Ok(())
    }

    /// Non-empty checkpoint steps and stored steering step invalidation check
    /// shared by the task dispatch gate and the workflow wait/steering gate.
    pub(crate) fn check_task_steering_steps(
        &self,
        project_id: &str,
        task_id: &str,
        steps: &[i64],
    ) -> Result<(), OrchestratorError> {
        if steps.is_empty() {
            return Err(OrchestratorError::Authority("task_dispatch_invalid"));
        }
        let records = self.db.list_steering(project_id, task_id)?;
        if records.iter().any(|record| {
            record
                .invalidated_steps
                .iter()
                .any(|step| steps.contains(step))
        }) {
            return Err(OrchestratorError::Authority("steering_invalidated"));
        }
        Ok(())
    }

    /// Full gate. Admission against a configured impact budget writes the
    /// ledger, so it runs last and only after the request itself was accepted.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn admit_task_dispatch(
        &mut self,
        project_id: &str,
        task: &TaskDispatch<'_>,
        approval_id: Option<&str>,
        operation: &str,
        declaration: &ImpactDeclaration,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(), OrchestratorError> {
        self.check_task_dispatch(project_id, task, approval_id, clock)?;
        let admission = self.admit_host_action(
            &ImpactActionDraft {
                project_id,
                task_id: task.task_id,
                action_id: &format!("{operation}:{}", task.action_id),
                operation,
                declaration,
                approval_id: None,
                approval_expires_at: None,
            },
            task.proof,
            clock,
            redactor,
        )?;
        match admission {
            Some(ImpactAdmissionOutcome::WaitingApproval { .. }) => {
                Err(OrchestratorError::Authority("task_dispatch_impact_wait"))
            }
            Some(ImpactAdmissionOutcome::Admitted {
                already_recorded: true,
                ..
            }) => Err(OrchestratorError::Authority("task_dispatch_replayed")),
            _ => Ok(()),
        }
    }

    /// The allowlisted shell tool for a claimed task. A pooled configuration
    /// is refused: a queued job would start after the gate. The WP02 policy is
    /// evaluated with the project's stored effective autonomy level, read at
    /// each call (ADR 0223); `config.profile` is ignored, so a caller cannot
    /// widen it.
    #[allow(clippy::too_many_arguments)]
    pub fn run_task_shell(
        &mut self,
        task: &TaskDispatch<'_>,
        step: ShellStep,
        policy: &PolicyEngine,
        config: &ShellConfig<'_>,
        cancelled: &(impl Fn() -> bool + Sync),
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> ShellReport {
        let profile = match self
            .db
            .effective_autonomy(&config.project)
            .ok()
            .and_then(|effective| profile_for_level(effective.level))
        {
            Some(profile) => profile,
            None => return autonomy_unavailable_report(&step),
        };
        let resolved = ShellConfig {
            profile,
            project: config.project.clone(),
            isolation_required: config.isolation_required,
            isolation_satisfied: config.isolation_satisfied,
            deadline: config.deadline,
            clock: config.clock,
            approvals: config.approvals,
            pool: config.pool,
        };
        let approval = step.approval.clone();
        let declaration = ImpactDeclaration {
            targets: vec![format!("{SHELL_TOOL}:{}", step.command)],
            ..ImpactDeclaration::default()
        };
        let pooled = config.pool.is_some();
        // Captured after admission so a lease renewed between the gate read
        // and the gate itself is not treated as already expired. Until it is
        // set the watch fails closed at the current clock value.
        let lease_expiry = AtomicI64::new(i64::MIN);
        let lease_expired = AtomicBool::new(false);
        let gate_passed = AtomicBool::new(false);
        let watched_cancelled = || {
            if cancelled() {
                return true;
            }
            if gate_passed.load(Ordering::SeqCst) {
                let expiry = lease_expiry.load(Ordering::SeqCst);
                let expiry = if expiry == i64::MIN {
                    clock.now_unix_seconds()
                } else {
                    expiry
                };
                if clock.now_unix_seconds() >= expiry {
                    lease_expired.store(true, Ordering::SeqCst);
                    return true;
                }
            }
            false
        };
        let mut report = run_shell_gated(step, policy, &resolved, &watched_cancelled, || {
            if pooled {
                return Err("task_dispatch_pool");
            }
            let approval_id = approval.as_ref().map(|(id, _)| id.as_str());
            if let Some((id, scope)) = &approval {
                if scope.task_id != task.task_id {
                    return Err("task_dispatch_scope");
                }
                // An approval that cannot grant must not use up the action id
                // or an impact approval. Stop, lease and steering come first so
                // that they keep their own labels.
                self.check_task_dispatch(&config.project, task, approval_id, clock)
                    .map_err(|error| error.label())?;
                let Some(record) = config.approvals.and_then(|store| store.get(id)) else {
                    return Err("approval_invalid");
                };
                if record
                    .expires_at
                    .is_some_and(|expires_at| clock.now_unix_seconds() >= expires_at)
                {
                    return Err("approval_invalid");
                }
                match record.status {
                    ApprovalStatus::Approved { .. } => {}
                    ApprovalStatus::Pending => return Err("approval_required"),
                    ApprovalStatus::Consumed { .. } => return Err("approval_consumed"),
                    _ => return Err("approval_invalid"),
                }
            }
            self.admit_task_dispatch(
                &config.project,
                task,
                approval_id,
                SHELL_TOOL,
                &declaration,
                clock,
                redactor,
            )
            .map_err(|error| error.label())?;
            let expiry = self.task_lease_watch_expiry(&config.project, task, clock);
            lease_expiry.store(expiry, Ordering::SeqCst);
            gate_passed.store(true, Ordering::SeqCst);
            Ok(())
        });
        if lease_expired.load(Ordering::SeqCst) {
            report.denial_reason = Some("lease_expired".to_string());
        }
        report
    }
}
