//! Fixture-scoped dry-run dispatcher. Each typed step is evaluated by the WP02
//! policy engine (and optional approval revalidation) before a sandboxed
//! `ProcessSpec` worker is started; failures stop the remaining plan.

use impkeeper_core::clock::Clock;
use impkeeper_security::approvals::{ApprovalError, ApprovalOutcome, ApprovalScope, ApprovalStore};
use impkeeper_security::policy::{Decision, PolicyEngine, PolicyRequest, Profile, RiskTier};
use serde::Serialize;
use serde_json::Value;

use crate::{
    ProcessSpec, RESOURCE_LIMIT_LABEL, WorkerOutcome, deadline_expired, policy_denial_reason,
    run_process_worker,
};

pub const DRYRUN_CONTRACT_VERSION: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DryRunOutcome {
    Completed,
    ToolDenied,
    Waiting,
    ToolTimeout,
    Cancelled,
    Failed,
}

pub struct DryRunStep {
    pub tool: String,
    pub operation: String,
    pub target_project: String,
    pub risk: RiskTier,
    pub expected_action: &'static str,
    pub approval: Option<(String, ApprovalScope)>,
    pub job: ProcessSpec,
}

pub struct DryRunConfig<'a> {
    pub profile: Profile,
    pub project: String,
    pub isolation_required: bool,
    pub isolation_satisfied: bool,
    pub deadline: Option<i64>,
    pub clock: Option<&'a dyn Clock>,
    pub approvals: Option<&'a ApprovalStore>,
}

#[derive(Debug, Serialize)]
pub struct StepReport {
    pub tool: String,
    pub operation: String,
    pub risk: RiskTier,
    pub dispatched: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_started: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_stopped: Option<bool>,
    pub outcome: DryRunOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub denial_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait_reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DryRunReport {
    pub outcome: DryRunOutcome,
    pub events: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub denial_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait_reason: Option<String>,
    pub steps: Vec<StepReport>,
}

struct StepFields {
    tool: String,
    operation: String,
    risk: RiskTier,
}

fn skipped(fields: StepFields, outcome: DryRunOutcome) -> StepReport {
    StepReport {
        tool: fields.tool,
        operation: fields.operation,
        risk: fields.risk,
        dispatched: false,
        worker_started: None,
        worker_stopped: None,
        outcome,
        action: None,
        evidence: None,
        denial_reason: None,
        wait_reason: None,
    }
}

fn dispatched(
    fields: StepFields,
    outcome: DryRunOutcome,
    started: bool,
    stopped: bool,
    action: Option<String>,
    evidence: Option<Value>,
) -> StepReport {
    StepReport {
        tool: fields.tool,
        operation: fields.operation,
        risk: fields.risk,
        dispatched: true,
        worker_started: Some(started),
        worker_stopped: Some(stopped),
        outcome,
        action,
        evidence,
        denial_reason: None,
        wait_reason: None,
    }
}

/// The step facts a fail-closed host gate may inspect before a dry-run step
/// acts.
pub struct DryRunGateStep<'a> {
    pub operation: &'a str,
    pub tool: &'a str,
    pub approval: Option<&'a (String, ApprovalScope)>,
}

pub fn run_dry_run(
    plan: Vec<DryRunStep>,
    policy: &PolicyEngine,
    config: &DryRunConfig<'_>,
    cancelled: &impl Fn() -> bool,
) -> DryRunReport {
    run_dry_run_gated(plan, policy, config, cancelled, |_| Ok(()))
}

/// `run_dry_run` with one fail-closed per-step host gate. It runs after the
/// cancellation, deadline, policy and missing-approval checks, before any
/// approval revalidation or consumption and before any spawn. `Err(label)`
/// denies that step with the fixed label and stops the plan.
pub fn run_dry_run_gated(
    plan: Vec<DryRunStep>,
    policy: &PolicyEngine,
    config: &DryRunConfig<'_>,
    cancelled: &impl Fn() -> bool,
    mut gate: impl FnMut(&DryRunGateStep<'_>) -> Result<(), &'static str>,
) -> DryRunReport {
    let mut events: Vec<&'static str> = Vec::new();
    let mut steps: Vec<StepReport> = Vec::new();
    let mut terminal: Option<(DryRunOutcome, Option<String>, Option<String>)> = None;
    for step in plan {
        let DryRunStep {
            tool,
            operation,
            target_project,
            risk,
            expected_action,
            approval,
            job,
        } = step;
        let fields = StepFields {
            tool,
            operation,
            risk,
        };
        if let Some((outcome, denial, wait)) = terminal.as_ref() {
            let mut report = skipped(fields, *outcome);
            report.denial_reason = denial.clone();
            report.wait_reason = wait.clone();
            steps.push(report);
            continue;
        }
        if cancelled() {
            terminal = Some((DryRunOutcome::Cancelled, None, None));
            steps.push(skipped(fields, DryRunOutcome::Cancelled));
            continue;
        }
        if deadline_expired(config.deadline, config.clock) {
            terminal = Some((DryRunOutcome::ToolTimeout, None, None));
            steps.push(skipped(fields, DryRunOutcome::ToolTimeout));
            continue;
        }
        let decision = policy.evaluate(&PolicyRequest {
            profile: config.profile,
            risk: fields.risk,
            operation: fields.operation.clone(),
            caller_project: config.project.clone(),
            target_project,
            isolation_required: config.isolation_required,
            isolation_satisfied: config.isolation_satisfied,
            budget_exhausted: false,
            untrusted_context: None,
        });
        if let Decision::Deny { reason } = decision {
            let label = policy_denial_reason(&reason).to_string();
            events.push("step_denied");
            terminal = Some((DryRunOutcome::ToolDenied, Some(label.clone()), None));
            let mut report = skipped(fields, DryRunOutcome::ToolDenied);
            report.denial_reason = Some(label);
            steps.push(report);
            continue;
        }
        let needs_approval = matches!(decision, Decision::Ask { .. });
        if approval.is_none() && needs_approval {
            terminal = Some((DryRunOutcome::Waiting, None, Some("approval".into())));
            let mut report = skipped(fields, DryRunOutcome::Waiting);
            report.wait_reason = Some("approval".into());
            steps.push(report);
            continue;
        }
        if let Err(label) = gate(&DryRunGateStep {
            operation: &fields.operation,
            tool: &fields.tool,
            approval: approval.as_ref(),
        }) {
            let label = label.to_string();
            events.push("step_denied");
            terminal = Some((DryRunOutcome::ToolDenied, Some(label.clone()), None));
            let mut report = skipped(fields, DryRunOutcome::ToolDenied);
            report.denial_reason = Some(label);
            steps.push(report);
            continue;
        }
        if let Some((approval_id, scope)) = approval.as_ref() {
            let Some(store) = config.approvals else {
                events.push("step_denied");
                terminal = Some((
                    DryRunOutcome::ToolDenied,
                    Some("approval_invalid".into()),
                    None,
                ));
                let mut report = skipped(fields, DryRunOutcome::ToolDenied);
                report.denial_reason = Some("approval_invalid".into());
                steps.push(report);
                continue;
            };
            match store.revalidate(approval_id, scope) {
                Ok(ApprovalOutcome::Approved { .. }) => events.push("approval_revalidated"),
                Ok(ApprovalOutcome::AwaitingDecision) => {
                    terminal = Some((DryRunOutcome::Waiting, None, Some("approval".into())));
                    let mut report = skipped(fields, DryRunOutcome::Waiting);
                    report.wait_reason = Some("approval".into());
                    steps.push(report);
                    continue;
                }
                Err(ApprovalError::AlreadyConsumed) => {
                    events.push("step_denied");
                    terminal = Some((
                        DryRunOutcome::ToolDenied,
                        Some("approval_consumed".into()),
                        None,
                    ));
                    let mut report = skipped(fields, DryRunOutcome::ToolDenied);
                    report.denial_reason = Some("approval_consumed".into());
                    steps.push(report);
                    continue;
                }
                Err(_) => {
                    events.push("step_denied");
                    terminal = Some((
                        DryRunOutcome::ToolDenied,
                        Some("approval_invalid".into()),
                        None,
                    ));
                    let mut report = skipped(fields, DryRunOutcome::ToolDenied);
                    report.denial_reason = Some("approval_invalid".into());
                    steps.push(report);
                    continue;
                }
            }
        }
        events.push("step_allowed");
        let run = run_process_worker(config.deadline, config.clock, cancelled, job);
        match run.outcome {
            WorkerOutcome::TimedOut => {
                terminal = Some((DryRunOutcome::ToolTimeout, None, None));
                steps.push(dispatched(
                    fields,
                    DryRunOutcome::ToolTimeout,
                    run.worker_started,
                    run.worker_stopped,
                    None,
                    None,
                ));
            }
            WorkerOutcome::Cancelled => {
                terminal = Some((DryRunOutcome::Cancelled, None, None));
                steps.push(dispatched(
                    fields,
                    DryRunOutcome::Cancelled,
                    run.worker_started,
                    run.worker_stopped,
                    None,
                    None,
                ));
            }
            WorkerOutcome::Unavailable => {
                terminal = Some((DryRunOutcome::Failed, None, None));
                steps.push(dispatched(
                    fields,
                    DryRunOutcome::Failed,
                    run.worker_started,
                    run.worker_stopped,
                    None,
                    None,
                ));
            }
            WorkerOutcome::ResourceLimitExceeded => {
                let label = RESOURCE_LIMIT_LABEL.to_string();
                terminal = Some((DryRunOutcome::Failed, Some(label.clone()), None));
                let mut report = dispatched(
                    fields,
                    DryRunOutcome::Failed,
                    run.worker_started,
                    run.worker_stopped,
                    None,
                    None,
                );
                report.denial_reason = Some(label);
                steps.push(report);
            }
            WorkerOutcome::Ready => {
                let parsed = run
                    .bytes
                    .as_deref()
                    .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok());
                let valid = parsed
                    .as_ref()
                    .and_then(Value::as_object)
                    .is_some_and(|object| {
                        object.get("ok").and_then(Value::as_bool) == Some(true)
                            && object.get("action").and_then(Value::as_str) == Some(expected_action)
                    });
                if valid {
                    let action = parsed
                        .as_ref()
                        .and_then(|value| value.get("action"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    events.push("step_completed");
                    steps.push(dispatched(
                        fields,
                        DryRunOutcome::Completed,
                        run.worker_started,
                        run.worker_stopped,
                        action,
                        parsed,
                    ));
                } else {
                    terminal = Some((DryRunOutcome::Failed, None, None));
                    steps.push(dispatched(
                        fields,
                        DryRunOutcome::Failed,
                        run.worker_started,
                        run.worker_stopped,
                        None,
                        parsed,
                    ));
                }
            }
        }
    }
    let (outcome, denial_reason, wait_reason) =
        terminal.unwrap_or((DryRunOutcome::Completed, None, None));
    events.push(match outcome {
        DryRunOutcome::Completed => "completed",
        DryRunOutcome::ToolDenied => "tool_denied",
        DryRunOutcome::Waiting => "waiting",
        DryRunOutcome::ToolTimeout => "tool_timeout",
        DryRunOutcome::Cancelled => "cancelled",
        DryRunOutcome::Failed => "failed",
    });
    DryRunReport {
        outcome,
        events,
        denial_reason,
        wait_reason,
        steps,
    }
}
