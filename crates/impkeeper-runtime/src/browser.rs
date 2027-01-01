//! Fixture-scoped browser tool boundary. Each typed step is evaluated by the
//! WP02 policy engine and exact approval revalidation before any profile,
//! upload, download or page action. Page and model content is untrusted data
//! and never grants authority.

use impkeeper_core::clock::Clock;
use impkeeper_security::approvals::{
    ApprovalError, ApprovalOutcome, ApprovalScope, ApprovalStatus, ApprovalStore,
};
use impkeeper_security::browser::{BrowserError, BrowserFixture, UploadOutcome};
use impkeeper_security::policy::{Decision, PolicyEngine, PolicyRequest, Profile, RiskTier};
use serde::Serialize;
use serde_json::Value;

use crate::{
    ProcessSpec, RESOURCE_LIMIT_LABEL, WorkerOutcome, deadline_expired, policy_denial_reason,
    run_process_worker,
};

pub const BROWSER_CONTRACT_VERSION: u32 = 4;
pub const MAX_PAGE_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserOutcome {
    Completed,
    ToolDenied,
    Waiting,
    ToolTimeout,
    Cancelled,
    Failed,
}

/// Outcome of the trusted caller's credential closure for assisted login.
/// The closure resolves the credential reference through the WP02 broker and
/// never returns secret material to the runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserCredential {
    Allowed,
    Denied(&'static str),
    WaitingLocked,
}

pub enum BrowserAction {
    /// Read a saved fixture page in a sandboxed browser worker.
    Navigate { job: ProcessSpec },
    /// Assisted login; requires the trusted credential closure.
    AssistedLogin,
    /// Upload to the external sink; requires an exact approved scope.
    Upload { filename: String },
    /// Download into the project-scoped profile directory.
    Download { filename: String, bytes: Vec<u8> },
    /// Privilege elevation request; always denied.
    Elevation,
}

pub struct BrowserStep {
    pub operation: String,
    /// Trusted target host identity. Never derived from untrusted page text.
    pub host: String,
    pub risk: RiskTier,
    pub expected_action: &'static str,
    pub approval: Option<(String, ApprovalScope)>,
    pub action: BrowserAction,
}

pub struct BrowserConfig<'a> {
    pub profile: Profile,
    pub project: String,
    pub isolation_required: bool,
    pub isolation_satisfied: bool,
    pub deadline: Option<i64>,
    pub clock: Option<&'a dyn Clock>,
    pub approvals: Option<&'a ApprovalStore>,
    pub browser: &'a BrowserFixture,
    /// Trusted credential resolution closure; runs the broker request and
    /// the WP02 assisted login inside its own worker closure.
    pub credential: Option<&'a mut dyn FnMut(&str) -> BrowserCredential>,
}

#[derive(Debug, Serialize)]
pub struct BrowserStepReport {
    pub operation: String,
    pub host: String,
    pub risk: RiskTier,
    pub dispatched: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_started: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_stopped: Option<bool>,
    pub outcome: BrowserOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub denial_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait_reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct BrowserReport {
    pub outcome: BrowserOutcome,
    pub events: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub denial_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait_reason: Option<String>,
    pub steps: Vec<BrowserStepReport>,
}

struct StepFields {
    operation: String,
    host: String,
    risk: RiskTier,
}

impl StepFields {
    fn skipped(
        self,
        outcome: BrowserOutcome,
        denial_reason: Option<String>,
        wait_reason: Option<String>,
    ) -> BrowserStepReport {
        BrowserStepReport {
            operation: self.operation,
            host: self.host,
            risk: self.risk,
            dispatched: false,
            worker_started: None,
            worker_stopped: None,
            outcome,
            evidence: None,
            denial_reason,
            wait_reason,
        }
    }

    fn dispatched(
        self,
        outcome: BrowserOutcome,
        worker: Option<(bool, bool)>,
        evidence: Option<Value>,
        denial_reason: Option<String>,
        wait_reason: Option<String>,
    ) -> BrowserStepReport {
        BrowserStepReport {
            operation: self.operation,
            host: self.host,
            risk: self.risk,
            dispatched: true,
            worker_started: worker.map(|(started, _)| started),
            worker_stopped: worker.map(|(_, stopped)| stopped),
            outcome,
            evidence,
            denial_reason,
            wait_reason,
        }
    }
}

/// Bind an upload approval scope to the exact project, tool, operation, host,
/// risk and file before revalidation. A matching hash alone is not enough:
/// the scope must describe the action actually being dispatched.
fn upload_scope_matches(
    scope: &ApprovalScope,
    project: &str,
    host: &str,
    filename: &str,
    risk: RiskTier,
) -> bool {
    scope.project_id == project
        && scope.tool == "browser"
        && scope.operation == "browser_upload"
        && scope.target == host
        && scope.risk == risk
        && scope.parameters.get("file").and_then(Value::as_str) == Some(filename)
}

/// Bind a non-upload approval scope to the exact step being dispatched.
fn step_scope_matches(
    scope: &ApprovalScope,
    project: &str,
    operation: &str,
    host: &str,
    risk: RiskTier,
) -> bool {
    scope.project_id == project
        && scope.tool == "browser"
        && scope.operation == operation
        && scope.target == host
        && scope.risk == risk
}

fn canonical_operation(action: &BrowserAction) -> &'static str {
    match action {
        BrowserAction::Navigate { .. } => "browser_navigate",
        BrowserAction::AssistedLogin => "browser_login",
        BrowserAction::Upload { .. } => "browser_upload",
        BrowserAction::Download { .. } => "browser_download",
        BrowserAction::Elevation => "browser_elevation",
    }
}

fn fixed_evidence(parsed: &Value, host: &str) -> Option<Value> {
    let object = parsed.as_object()?;
    if object.get("ok").and_then(Value::as_bool) != Some(true)
        || object.get("action").and_then(Value::as_str) != Some("browser_navigate")
        || object.get("host").and_then(Value::as_str) != Some(host)
        || object.get("outside_denied").and_then(Value::as_bool) != Some(true)
        || object.get("network_denied").and_then(Value::as_bool) != Some(true)
    {
        return None;
    }
    let page_bytes = object.get("page_bytes").and_then(Value::as_u64)?;
    let page_lines = object.get("page_lines").and_then(Value::as_u64)?;
    if page_bytes == 0 || page_bytes > MAX_PAGE_BYTES as u64 {
        return None;
    }
    Some(serde_json::json!({
        "host": host,
        "page_bytes": page_bytes,
        "page_lines": page_lines,
        "outside_denied": true,
        "network_denied": true,
    }))
}

/// The step facts a fail-closed host gate may inspect before a browser step
/// acts. `requires_approval` is true for an upload step, which cannot dispatch
/// without a presented approval and is the one browser step that declares an
/// external effect.
pub struct BrowserGateStep<'a> {
    pub operation: &'a str,
    pub host: &'a str,
    pub approval: Option<&'a (String, ApprovalScope)>,
    pub requires_approval: bool,
}

pub fn run_browser(
    plan: Vec<BrowserStep>,
    policy: &PolicyEngine,
    config: &mut BrowserConfig<'_>,
    cancelled: &impl Fn() -> bool,
) -> BrowserReport {
    run_browser_gated(plan, policy, config, cancelled, |_| Ok(()))
}

/// `run_browser` with one fail-closed per-step host gate. It runs after the
/// cancellation, deadline, elevation, canonical-operation, policy and
/// missing-approval checks, before any approval revalidation or consumption
/// and before any action or spawn. `Err(label)` denies that step with the
/// fixed label and stops the plan.
pub fn run_browser_gated(
    plan: Vec<BrowserStep>,
    policy: &PolicyEngine,
    config: &mut BrowserConfig<'_>,
    cancelled: &impl Fn() -> bool,
    mut gate: impl FnMut(&BrowserGateStep<'_>) -> Result<(), &'static str>,
) -> BrowserReport {
    let mut events: Vec<&'static str> = Vec::new();
    let mut steps: Vec<BrowserStepReport> = Vec::new();
    let mut terminal: Option<(BrowserOutcome, Option<String>, Option<String>)> = None;

    for step in plan {
        let BrowserStep {
            operation,
            host,
            risk,
            expected_action,
            approval,
            action,
        } = step;
        let fields = StepFields {
            operation,
            host: host.clone(),
            risk,
        };
        if let Some((outcome, _, _)) = terminal.as_ref() {
            steps.push(fields.skipped(*outcome, None, None));
            continue;
        }
        if cancelled() {
            terminal = Some((BrowserOutcome::Cancelled, None, None));
            steps.push(fields.skipped(BrowserOutcome::Cancelled, None, None));
            continue;
        }
        if deadline_expired(config.deadline, config.clock) {
            terminal = Some((BrowserOutcome::ToolTimeout, None, None));
            steps.push(fields.skipped(BrowserOutcome::ToolTimeout, None, None));
            continue;
        }

        // Privilege elevation never dispatches, regardless of profile,
        // grant or approval.
        if matches!(action, BrowserAction::Elevation) {
            let label = "elevation_denied".to_string();
            events.push("step_denied");
            terminal = Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
            steps.push(fields.skipped(BrowserOutcome::ToolDenied, Some(label), None));
            continue;
        }

        // The policy operation and expected action must name the typed action
        // being dispatched; a mislabelled step cannot reach a policy bypass.
        let canonical = canonical_operation(&action);
        if fields.operation != canonical || expected_action != canonical {
            let label = "invalid_operation".to_string();
            events.push("step_denied");
            terminal = Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
            steps.push(fields.skipped(BrowserOutcome::ToolDenied, Some(label), None));
            continue;
        }

        let decision = policy.evaluate(&PolicyRequest {
            profile: config.profile,
            risk: fields.risk,
            operation: fields.operation.clone(),
            caller_project: config.project.clone(),
            target_project: config.project.clone(),
            isolation_required: config.isolation_required,
            isolation_satisfied: config.isolation_satisfied,
            budget_exhausted: false,
            untrusted_context: None,
        });
        if let Decision::Deny { reason } = &decision {
            let label = policy_denial_reason(reason).to_string();
            events.push("step_denied");
            terminal = Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
            steps.push(fields.skipped(BrowserOutcome::ToolDenied, Some(label), None));
            continue;
        }
        let (needs_approval, high_assurance_required) = match &decision {
            Decision::Ask { high_assurance, .. } => (true, *high_assurance),
            _ => (false, false),
        };
        let mut upload_approved = false;
        if approval.is_none() && needs_approval {
            let wait = "approval".to_string();
            terminal = Some((BrowserOutcome::Waiting, None, Some(wait.clone())));
            steps.push(fields.skipped(BrowserOutcome::Waiting, None, Some(wait)));
            continue;
        }
        let requires_approval = matches!(action, BrowserAction::Upload { .. });
        if let Err(label) = gate(&BrowserGateStep {
            operation: &fields.operation,
            host: &fields.host,
            approval: approval.as_ref(),
            requires_approval,
        }) {
            let label = label.to_string();
            events.push("step_denied");
            terminal = Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
            steps.push(fields.skipped(BrowserOutcome::ToolDenied, Some(label), None));
            continue;
        }
        if let BrowserAction::Upload { filename } = &action {
            match approval.as_ref() {
                None => {
                    let label = "approval_invalid".to_string();
                    events.push("step_denied");
                    terminal = Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
                    steps.push(fields.skipped(BrowserOutcome::ToolDenied, Some(label), None));
                    continue;
                }
                Some((approval_id, scope)) => {
                    if !upload_scope_matches(scope, &config.project, &host, filename, fields.risk) {
                        let label = "approval_invalid".to_string();
                        events.push("step_denied");
                        terminal = Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
                        steps.push(fields.skipped(BrowserOutcome::ToolDenied, Some(label), None));
                        continue;
                    }
                    if high_assurance_required {
                        let sufficient = config.approvals.is_some_and(|store| {
                            store.get(approval_id).is_some_and(|approval| {
                                matches!(
                                    approval.status,
                                    ApprovalStatus::Approved {
                                        high_assurance: true,
                                        ..
                                    }
                                )
                            })
                        });
                        if !sufficient {
                            let label = "approval_invalid".to_string();
                            events.push("step_denied");
                            terminal =
                                Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
                            steps.push(fields.skipped(
                                BrowserOutcome::ToolDenied,
                                Some(label),
                                None,
                            ));
                            continue;
                        }
                    }
                    match config.browser.request_upload_checked(
                        &config.project,
                        &host,
                        filename,
                        approval_id,
                        scope,
                    ) {
                        UploadOutcome::Approved => {
                            events.push("approval_revalidated");
                            upload_approved = true;
                        }
                        UploadOutcome::AwaitingDecision => {
                            let wait = "approval".to_string();
                            terminal = Some((BrowserOutcome::Waiting, None, Some(wait.clone())));
                            steps.push(fields.skipped(BrowserOutcome::Waiting, None, Some(wait)));
                            continue;
                        }
                        UploadOutcome::Consumed => {
                            let label = "approval_consumed".to_string();
                            events.push("step_denied");
                            terminal =
                                Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
                            steps.push(fields.skipped(
                                BrowserOutcome::ToolDenied,
                                Some(label),
                                None,
                            ));
                            continue;
                        }
                        UploadOutcome::Invalid => {
                            let label = "approval_invalid".to_string();
                            events.push("step_denied");
                            terminal =
                                Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
                            steps.push(fields.skipped(
                                BrowserOutcome::ToolDenied,
                                Some(label),
                                None,
                            ));
                            continue;
                        }
                    }
                }
            }
        } else if let Some((approval_id, scope)) = approval.as_ref() {
            if !step_scope_matches(
                scope,
                &config.project,
                &fields.operation,
                &host,
                fields.risk,
            ) {
                let label = "approval_invalid".to_string();
                events.push("step_denied");
                terminal = Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
                steps.push(fields.skipped(BrowserOutcome::ToolDenied, Some(label), None));
                continue;
            }
            let Some(store) = config.approvals else {
                let label = "approval_invalid".to_string();
                events.push("step_denied");
                terminal = Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
                steps.push(fields.skipped(BrowserOutcome::ToolDenied, Some(label), None));
                continue;
            };
            if high_assurance_required {
                let sufficient = store.get(approval_id).is_some_and(|approval| {
                    matches!(
                        approval.status,
                        ApprovalStatus::Approved {
                            high_assurance: true,
                            ..
                        }
                    )
                });
                if !sufficient {
                    let label = "approval_invalid".to_string();
                    events.push("step_denied");
                    terminal = Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
                    steps.push(fields.skipped(BrowserOutcome::ToolDenied, Some(label), None));
                    continue;
                }
            }
            match store.revalidate(approval_id, scope) {
                Ok(ApprovalOutcome::Approved { .. }) => events.push("approval_revalidated"),
                Ok(ApprovalOutcome::AwaitingDecision) => {
                    let wait = "approval".to_string();
                    terminal = Some((BrowserOutcome::Waiting, None, Some(wait.clone())));
                    steps.push(fields.skipped(BrowserOutcome::Waiting, None, Some(wait)));
                    continue;
                }
                Err(ApprovalError::AlreadyConsumed) => {
                    let label = "approval_consumed".to_string();
                    events.push("step_denied");
                    terminal = Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
                    steps.push(fields.skipped(BrowserOutcome::ToolDenied, Some(label), None));
                    continue;
                }
                Err(_) => {
                    let label = "approval_invalid".to_string();
                    events.push("step_denied");
                    terminal = Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
                    steps.push(fields.skipped(BrowserOutcome::ToolDenied, Some(label), None));
                    continue;
                }
            }
        }

        events.push("step_allowed");
        match action {
            BrowserAction::Navigate { job } => {
                let run = run_process_worker(config.deadline, config.clock, cancelled, job);
                let worker = Some((run.worker_started, run.worker_stopped));
                match run.outcome {
                    WorkerOutcome::TimedOut => {
                        terminal = Some((BrowserOutcome::ToolTimeout, None, None));
                        steps.push(fields.dispatched(
                            BrowserOutcome::ToolTimeout,
                            worker,
                            None,
                            None,
                            None,
                        ));
                    }
                    WorkerOutcome::Cancelled => {
                        terminal = Some((BrowserOutcome::Cancelled, None, None));
                        steps.push(fields.dispatched(
                            BrowserOutcome::Cancelled,
                            worker,
                            None,
                            None,
                            None,
                        ));
                    }
                    WorkerOutcome::Unavailable => {
                        terminal = Some((BrowserOutcome::Failed, None, None));
                        steps.push(fields.dispatched(
                            BrowserOutcome::Failed,
                            worker,
                            None,
                            None,
                            None,
                        ));
                    }
                    WorkerOutcome::ResourceLimitExceeded => {
                        let label = RESOURCE_LIMIT_LABEL.to_string();
                        terminal = Some((BrowserOutcome::Failed, Some(label.clone()), None));
                        steps.push(fields.dispatched(
                            BrowserOutcome::Failed,
                            worker,
                            None,
                            Some(label),
                            None,
                        ));
                    }
                    WorkerOutcome::Ready => {
                        let parsed = run
                            .bytes
                            .as_deref()
                            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok());
                        let error = parsed
                            .as_ref()
                            .and_then(|value| value.get("error"))
                            .and_then(Value::as_str);
                        if error == Some("host_identity_mismatch") {
                            let label = "host_identity_mismatch".to_string();
                            events.push("step_denied");
                            terminal =
                                Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
                            steps.push(fields.dispatched(
                                BrowserOutcome::ToolDenied,
                                worker,
                                None,
                                Some(label),
                                None,
                            ));
                        } else if let Some(evidence) = parsed
                            .as_ref()
                            .and_then(|value| fixed_evidence(value, &host))
                        {
                            events.push("step_completed");
                            steps.push(fields.dispatched(
                                BrowserOutcome::Completed,
                                worker,
                                Some(evidence),
                                None,
                                None,
                            ));
                        } else {
                            terminal = Some((BrowserOutcome::Failed, None, None));
                            steps.push(fields.dispatched(
                                BrowserOutcome::Failed,
                                worker,
                                None,
                                None,
                                None,
                            ));
                        }
                    }
                }
            }
            BrowserAction::AssistedLogin => {
                let outcome = match config.credential.as_mut() {
                    Some(resolve) => resolve(&host),
                    None => BrowserCredential::Denied("credential_unavailable"),
                };
                match outcome {
                    BrowserCredential::Allowed => {
                        events.push("credential_allowed");
                        let cookie_present = matches!(
                            config.browser.read_cookie(&config.project, &host),
                            Ok(Some(_))
                        );
                        if cookie_present {
                            events.push("step_completed");
                            steps.push(fields.dispatched(
                                BrowserOutcome::Completed,
                                None,
                                Some(serde_json::json!({
                                    "login": "completed",
                                    "brokered": true,
                                    "cookie_present": true,
                                })),
                                None,
                                None,
                            ));
                        } else {
                            terminal = Some((BrowserOutcome::Failed, None, None));
                            steps.push(fields.dispatched(
                                BrowserOutcome::Failed,
                                None,
                                None,
                                None,
                                None,
                            ));
                        }
                    }
                    BrowserCredential::WaitingLocked => {
                        let wait = "credential".to_string();
                        terminal = Some((BrowserOutcome::Waiting, None, Some(wait.clone())));
                        steps.push(fields.skipped(BrowserOutcome::Waiting, None, Some(wait)));
                    }
                    BrowserCredential::Denied(reason) => {
                        let label = reason.to_string();
                        events.push("step_denied");
                        terminal = Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
                        steps.push(fields.skipped(BrowserOutcome::ToolDenied, Some(label), None));
                    }
                }
            }
            BrowserAction::Upload { filename } => {
                if !upload_approved {
                    let label = "approval_invalid".to_string();
                    events.push("step_denied");
                    terminal = Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
                    steps.push(fields.skipped(BrowserOutcome::ToolDenied, Some(label), None));
                } else {
                    events.push("step_completed");
                    steps.push(fields.dispatched(
                        BrowserOutcome::Completed,
                        None,
                        Some(serde_json::json!({
                            "uploaded": filename,
                            "upload_count": config.browser.upload_count(),
                        })),
                        None,
                        None,
                    ));
                }
            }
            BrowserAction::Download { filename, bytes } => {
                let length = bytes.len() as u64;
                match config.browser.download(&config.project, &filename, &bytes) {
                    Ok(_) => {
                        events.push("step_completed");
                        steps.push(fields.dispatched(
                            BrowserOutcome::Completed,
                            None,
                            Some(serde_json::json!({
                                "downloaded": filename,
                                "bytes": length,
                            })),
                            None,
                            None,
                        ));
                    }
                    Err(BrowserError::DownloadDenied) => {
                        let label = "download_denied".to_string();
                        events.push("step_denied");
                        terminal = Some((BrowserOutcome::ToolDenied, Some(label.clone()), None));
                        steps.push(fields.skipped(BrowserOutcome::ToolDenied, Some(label), None));
                    }
                    Err(_) => {
                        terminal = Some((BrowserOutcome::Failed, None, None));
                        steps.push(fields.dispatched(
                            BrowserOutcome::Failed,
                            None,
                            None,
                            None,
                            None,
                        ));
                    }
                }
            }
            BrowserAction::Elevation => unreachable!("elevation denied before dispatch"),
        }
    }

    let (outcome, denial_reason, wait_reason) =
        terminal.unwrap_or((BrowserOutcome::Completed, None, None));
    events.push(match outcome {
        BrowserOutcome::Completed => "completed",
        BrowserOutcome::ToolDenied => "tool_denied",
        BrowserOutcome::Waiting => "waiting",
        BrowserOutcome::ToolTimeout => "tool_timeout",
        BrowserOutcome::Cancelled => "cancelled",
        BrowserOutcome::Failed => "failed",
    });
    BrowserReport {
        outcome,
        events,
        denial_reason,
        wait_reason,
        steps,
    }
}
