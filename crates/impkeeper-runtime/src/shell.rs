//! Fixture-scoped shell tool dispatcher. A trusted caller supplies a typed
//! command and argument vector; only compiled allowlisted commands pass
//! validation, WP02 policy and exact approval revalidation before a sandboxed
//! `ProcessSpec` worker is supervised. No shell interpreter is ever started.

use impkeeper_security::approvals::{
    ApprovalError, ApprovalOutcome, ApprovalScope, ApprovalStatus, ApprovalStore,
};
use impkeeper_security::policy::{Decision, PolicyEngine, PolicyRequest, Profile, RiskTier};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::pool::{PoolJob, PoolOutcome, WorkerPool};
use crate::{
    ProcessSpec, RESOURCE_LIMIT_LABEL, WorkerOutcome, deadline_expired, policy_denial_reason,
    run_process_worker,
};

pub const SHELL_CONTRACT_VERSION: u32 = 5;
pub const SHELL_TOOL: &str = "run_shell_command";
pub const SHELL_ALLOWLIST: [&str; 6] = [
    "fixture-tests",
    "fixture-inspect",
    "fixture-status",
    "toolchain-run",
    "cargo-build",
    "cargo-test",
];
pub const MAX_SHELL_ARGS: usize = 8;
pub const MAX_SHELL_ARG_BYTES: usize = 64;
pub const MAX_INSPECT_BYTES: u64 = 8192;
/// Maximum sanitized printable-ASCII program output exported as evidence.
pub const MAX_TOOLCHAIN_OUTPUT_BYTES: usize = 256;
/// Maximum raw bytes the worker may report having captured: the output cap
/// plus one byte to detect truncation.
pub const MAX_TOOLCHAIN_CAPTURE_BYTES: u64 = MAX_TOOLCHAIN_OUTPUT_BYTES as u64 + 1;
/// Maximum bounded Cargo diagnostics excerpt exported as evidence (FT-04b).
pub const MAX_CARGO_DIAGNOSTICS_BYTES: usize = 2048;
/// Hard total output bound of one Cargo command; beyond it the worker refuses
/// `output_oversize` (FT-04b).
pub const MAX_CARGO_OUTPUT_HARD_BYTES: u64 = 262_144;
/// Fixed status labels of a completed Cargo command result (FT-04b).
pub const CARGO_STATUS_LABELS: [&str; 3] = ["passed", "compile_failed", "test_failed"];
/// Fixed worker refusal labels for the cargo commands (FT-04b).
pub const CARGO_REFUSAL_LABELS: [&str; 3] = [
    "toolchain_unavailable",
    "toolchain_timeout",
    "output_oversize",
];
/// Fixed worker refusal labels for the real host toolchain command.
pub const TOOLCHAIN_REFUSAL_LABELS: [&str; 4] = [
    "toolchain_unavailable",
    "compile_failed",
    "program_failed",
    "toolchain_timeout",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellOutcome {
    Completed,
    ToolDenied,
    Waiting,
    ToolTimeout,
    Cancelled,
    Failed,
}

pub struct ShellStep {
    pub operation: String,
    pub target_project: String,
    pub risk: RiskTier,
    pub command: String,
    pub args: Vec<String>,
    /// Approved one-time scope bound to the exact command and arguments.
    pub approval: Option<(String, ApprovalScope)>,
    pub job: ProcessSpec,
}

pub struct ShellConfig<'a> {
    /// Policy profile for unbound fixture calls. `Orchestrator::run_task_shell`
    /// ignores it and resolves the stored effective autonomy level instead.
    pub profile: Profile,
    pub project: String,
    pub isolation_required: bool,
    pub isolation_satisfied: bool,
    pub deadline: Option<i64>,
    pub clock: Option<&'a dyn Clock>,
    pub approvals: Option<&'a ApprovalStore>,
    pub pool: Option<&'a WorkerPool>,
}

use impkeeper_core::clock::Clock;

#[derive(Debug, Serialize)]
pub struct ShellReport {
    pub contract_version: u32,
    pub tool: &'static str,
    pub operation: String,
    pub command: String,
    pub args_count: usize,
    pub outcome: ShellOutcome,
    pub events: Vec<&'static str>,
    pub dispatched: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_started: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_stopped: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub denial_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Value>,
}

fn safe_relative_path(arg: &str) -> bool {
    let path = std::path::Path::new(arg);
    !arg.is_empty()
        && !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
}

/// Validate a command and its arguments against the compiled allowlist and
/// token rules. Returns the fixed denial label on refusal.
pub fn validate_command(command: &str, args: &[String]) -> Result<(), &'static str> {
    if !SHELL_ALLOWLIST.contains(&command) {
        return Err("command_denied");
    }
    if args.len() > MAX_SHELL_ARGS {
        return Err("argument_invalid");
    }
    for arg in args {
        if arg.is_empty()
            || arg.len() > MAX_SHELL_ARG_BYTES
            || arg.starts_with('-')
            || !arg
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_./=".contains(&byte))
        {
            return Err("argument_invalid");
        }
    }
    let arity_ok = match command {
        "fixture-tests" | "fixture-status" => args.is_empty(),
        "fixture-inspect" => args.len() == 1 && safe_relative_path(&args[0]),
        "toolchain-run" => {
            args.len() == 1 && safe_relative_path(&args[0]) && args[0].ends_with(".rs")
        }
        "cargo-build" | "cargo-test" => args.is_empty(),
        _ => false,
    };
    if arity_ok {
        Ok(())
    } else {
        Err("argument_invalid")
    }
}

/// Validate the bounded worker payload and build a fresh allowlisted evidence
/// object from verified fields. Never returns raw payload bytes.
pub fn validated_evidence(command: &str, args: &[String], bytes: &[u8]) -> Option<Value> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let object = value.as_object()?;
    if object.get("ok").and_then(Value::as_bool) != Some(true)
        || object.get("action").and_then(Value::as_str) != Some(SHELL_TOOL)
        || object.get("command").and_then(Value::as_str) != Some(command)
        || object.get("args_count").and_then(Value::as_u64) != Some(args.len() as u64)
    {
        return None;
    }
    for key in ["outside_denied", "network_denied", "env_isolated"] {
        if object.get(key).and_then(Value::as_bool) != Some(true) {
            return None;
        }
    }
    let mut evidence = Map::new();
    evidence.insert("command".into(), Value::String(command.to_string()));
    evidence.insert("args_count".into(), json!(args.len()));
    evidence.insert("outside_denied".into(), json!(true));
    evidence.insert("network_denied".into(), json!(true));
    evidence.insert("env_isolated".into(), json!(true));
    match command {
        "fixture-tests" => {
            let passed = object.get("passed")?.as_bool()?;
            let checks = object.get("checks")?.as_u64()?;
            let failures = object.get("failures")?.as_u64()?;
            if checks != 2 || failures > checks || passed != (failures == 0) {
                return None;
            }
            evidence.insert("passed".into(), json!(passed));
            evidence.insert("checks".into(), json!(checks));
            evidence.insert("failures".into(), json!(failures));
        }
        "fixture-inspect" => {
            let file = object.get("file")?.as_str()?;
            if file != args.first()?.as_str() {
                return None;
            }
            let lines = object.get("lines")?.as_u64()?;
            let bytes = object.get("bytes")?.as_u64()?;
            if bytes > MAX_INSPECT_BYTES {
                return None;
            }
            evidence.insert("file".into(), json!(file));
            evidence.insert("lines".into(), json!(lines));
            evidence.insert("bytes".into(), json!(bytes));
        }
        "fixture-status" => {
            if object.get("status").and_then(Value::as_str) != Some("ready") {
                return None;
            }
            evidence.insert("status".into(), json!("ready"));
        }
        "toolchain-run" => {
            if object.get("toolchain").and_then(Value::as_str) != Some("rustc")
                || object.get("compiled").and_then(Value::as_bool) != Some(true)
                || object.get("exit_code").and_then(Value::as_u64) != Some(0)
            {
                return None;
            }
            let source = object.get("source")?.as_str()?;
            if source != args.first()?.as_str() {
                return None;
            }
            let output = object.get("output")?.as_str()?;
            if output.len() > MAX_TOOLCHAIN_OUTPUT_BYTES
                || !output.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
            {
                return None;
            }
            let output_bytes = object.get("output_bytes")?.as_u64()?;
            let output_truncated = object.get("output_truncated")?.as_bool()?;
            // Bound and cross-check the raw byte claim against the exported
            // excerpt: at most cap+1 bytes captured, the excerpt length is
            // min(captured, cap), and truncation is claimed exactly when more
            // than the output cap was captured.
            let expected_len = output_bytes.min(MAX_TOOLCHAIN_OUTPUT_BYTES as u64);
            if output_bytes > MAX_TOOLCHAIN_CAPTURE_BYTES
                || output.len() as u64 != expected_len
                || output_truncated != (output_bytes > MAX_TOOLCHAIN_OUTPUT_BYTES as u64)
            {
                return None;
            }
            evidence.insert("toolchain".into(), json!("rustc"));
            evidence.insert("source".into(), json!(source));
            evidence.insert("compiled".into(), json!(true));
            evidence.insert("exit_code".into(), json!(0));
            evidence.insert("output".into(), json!(output));
            evidence.insert("output_bytes".into(), json!(output_bytes));
            evidence.insert("output_truncated".into(), json!(output_truncated));
        }
        "cargo-build" | "cargo-test" => {
            if object.get("toolchain").and_then(Value::as_str) != Some("cargo") {
                return None;
            }
            let status = object.get("status")?.as_str()?;
            if !CARGO_STATUS_LABELS.contains(&status) {
                return None;
            }
            if command == "cargo-build" && status == "test_failed" {
                return None;
            }
            let compiled = object.get("compiled")?.as_bool()?;
            let passed = object.get("passed")?.as_bool()?;
            let exit_code = object.get("exit_code")?.as_i64()?;
            let consistent = match status {
                "passed" => compiled && passed && exit_code == 0,
                "compile_failed" => !compiled && !passed && exit_code != 0,
                "test_failed" => compiled && !passed && exit_code != 0,
                _ => false,
            };
            if !consistent {
                return None;
            }
            let diagnostics = object.get("diagnostics")?.as_str()?;
            if diagnostics.len() > MAX_CARGO_DIAGNOSTICS_BYTES
                || !diagnostics
                    .bytes()
                    .all(|byte| (0x20..=0x7e).contains(&byte) || byte == b'\n' || byte == b'\t')
            {
                return None;
            }
            let diagnostics_bytes = object.get("diagnostics_bytes")?.as_u64()?;
            let diagnostics_truncated = object.get("diagnostics_truncated")?.as_bool()?;
            if diagnostics_bytes > MAX_CARGO_OUTPUT_HARD_BYTES
                || diagnostics.len() as u64 > diagnostics_bytes
                || diagnostics_truncated != ((diagnostics.len() as u64) < diagnostics_bytes)
            {
                return None;
            }
            evidence.insert("toolchain".into(), json!("cargo"));
            evidence.insert("compiled".into(), json!(compiled));
            evidence.insert("passed".into(), json!(passed));
            evidence.insert("status".into(), json!(status));
            evidence.insert("exit_code".into(), json!(exit_code));
            evidence.insert("diagnostics".into(), json!(diagnostics));
            evidence.insert("diagnostics_bytes".into(), json!(diagnostics_bytes));
            evidence.insert("diagnostics_truncated".into(), json!(diagnostics_truncated));
        }
        _ => return None,
    }
    Some(Value::Object(evidence))
}

/// Parse a fixed worker refusal payload for the toolchain commands. Only the
/// allowlisted refusal labels of the command are accepted; anything else
/// stays a generic failure.
fn toolchain_refusal_label(command: &str, bytes: &[u8]) -> Option<&'static str> {
    let labels: &[&'static str] = match command {
        "toolchain-run" => &TOOLCHAIN_REFUSAL_LABELS,
        "cargo-build" | "cargo-test" => &CARGO_REFUSAL_LABELS,
        _ => return None,
    };
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let object = value.as_object()?;
    if object.get("ok").and_then(Value::as_bool) != Some(false)
        || object.get("action").and_then(Value::as_str) != Some(SHELL_TOOL)
        || object.get("command").and_then(Value::as_str) != Some(command)
    {
        return None;
    }
    let error = object.get("error")?.as_str()?;
    labels.iter().find(|label| **label == error).copied()
}

/// Bind an approval scope to the exact project, tool, operation, command,
/// argument vector, risk and empty credential scope before revalidation. A
/// matching hash alone is not enough: the scope must describe the action
/// actually being dispatched.
fn scope_matches(
    scope: &ApprovalScope,
    project: &str,
    risk: RiskTier,
    command: &str,
    args: &[String],
) -> bool {
    scope.project_id == project
        && scope.tool == SHELL_TOOL
        && scope.operation == SHELL_TOOL
        && scope.target == command
        && scope.parameters == json!({"command": command, "args": args})
        && scope.risk == risk
        && scope.credential_scope.is_empty()
}

fn denied(mut report: ShellReport, reason: &str) -> ShellReport {
    report.events.push("command_denied");
    report.outcome = ShellOutcome::ToolDenied;
    report.denial_reason = Some(reason.to_string());
    report
}

fn terminal_event(outcome: ShellOutcome) -> &'static str {
    match outcome {
        ShellOutcome::Completed => "completed",
        ShellOutcome::ToolDenied => "tool_denied",
        ShellOutcome::Waiting => "waiting",
        ShellOutcome::ToolTimeout => "tool_timeout",
        ShellOutcome::Cancelled => "cancelled",
        ShellOutcome::Failed => "failed",
    }
}

pub fn run_shell(
    step: ShellStep,
    policy: &PolicyEngine,
    config: &ShellConfig<'_>,
    cancelled: &(impl Fn() -> bool + Sync),
) -> ShellReport {
    run_shell_gated(step, policy, config, cancelled, || Ok(()))
}

/// `run_shell` with one fail-closed host gate. It runs after command, policy
/// and missing-approval checks, before an approval is consumed and before any
/// spawn or pool admission. `Err(label)` denies with that fixed label.
pub fn run_shell_gated(
    step: ShellStep,
    policy: &PolicyEngine,
    config: &ShellConfig<'_>,
    cancelled: &(impl Fn() -> bool + Sync),
    gate: impl FnOnce() -> Result<(), &'static str>,
) -> ShellReport {
    let ShellStep {
        operation,
        target_project,
        risk,
        command,
        args,
        approval,
        job,
    } = step;
    let mut report = ShellReport {
        contract_version: SHELL_CONTRACT_VERSION,
        tool: SHELL_TOOL,
        operation: operation.clone(),
        command: command.clone(),
        args_count: args.len(),
        outcome: ShellOutcome::Completed,
        events: Vec::new(),
        dispatched: false,
        worker_started: None,
        worker_stopped: None,
        denial_reason: None,
        wait_reason: None,
        evidence: None,
    };
    if cancelled() {
        report.outcome = ShellOutcome::Cancelled;
        report.events.push("cancelled");
        return report;
    }
    if deadline_expired(config.deadline, config.clock) {
        report.outcome = ShellOutcome::ToolTimeout;
        report.events.push("tool_timeout");
        return report;
    }
    if let Err(label) = validate_command(&command, &args) {
        report = denied(report, label);
        report.events.push("tool_denied");
        return report;
    }
    // The policy operation must name the tool actually dispatched; a
    // mislabelled step cannot bypass project denials.
    if operation != SHELL_TOOL {
        report = denied(report, "invalid_operation");
        report.events.push("tool_denied");
        return report;
    }
    let decision = policy.evaluate(&PolicyRequest {
        profile: config.profile,
        risk,
        operation: operation.clone(),
        caller_project: config.project.clone(),
        target_project,
        isolation_required: config.isolation_required,
        isolation_satisfied: config.isolation_satisfied,
        budget_exhausted: false,
        untrusted_context: None,
    });
    if let Decision::Deny { reason } = &decision {
        report = denied(report, policy_denial_reason(reason));
        report.events.push("tool_denied");
        return report;
    }
    let (needs_approval, high_assurance_required) = match &decision {
        Decision::Ask { high_assurance, .. } => (true, *high_assurance),
        _ => (false, false),
    };
    if approval.is_none() && needs_approval {
        report.outcome = ShellOutcome::Waiting;
        report.wait_reason = Some("approval".to_string());
        report.events.push("waiting");
        return report;
    }
    let mut presented = None;
    if let Some((approval_id, scope)) = approval.as_ref() {
        if !scope_matches(scope, &config.project, risk, &command, &args) {
            report = denied(report, "approval_invalid");
            report.events.push("tool_denied");
            return report;
        }
        let Some(store) = config.approvals else {
            report = denied(report, "approval_invalid");
            report.events.push("tool_denied");
            return report;
        };
        if high_assurance_required {
            let insufficient = matches!(
                store.get(approval_id).map(|approval| approval.status),
                Some(ApprovalStatus::Approved {
                    high_assurance: false,
                    ..
                })
            );
            if insufficient {
                report = denied(report, "approval_invalid");
                report.events.push("tool_denied");
                return report;
            }
        }
        presented = Some((store, approval_id, scope));
    }
    if let Err(label) = gate() {
        report = denied(report, label);
        report.events.push("tool_denied");
        return report;
    }
    if let Some((store, approval_id, scope)) = presented {
        match store.revalidate(approval_id, scope) {
            Ok(ApprovalOutcome::Approved { .. }) => report.events.push("approval_revalidated"),
            Ok(ApprovalOutcome::AwaitingDecision) => {
                report.outcome = ShellOutcome::Waiting;
                report.wait_reason = Some("approval".to_string());
                report.events.push("waiting");
                return report;
            }
            Err(ApprovalError::AlreadyConsumed) => {
                report = denied(report, "approval_consumed");
                report.events.push("tool_denied");
                return report;
            }
            Err(_) => {
                report = denied(report, "approval_invalid");
                report.events.push("tool_denied");
                return report;
            }
        }
    }
    report.events.push("command_allowed");

    let mut resource_limit = false;
    let (outcome, bytes) = match config.pool {
        Some(pool) => {
            let job =
                PoolJob::new(SHELL_TOOL, job, config.clock, config.deadline).with_cancel(cancelled);
            let run = pool.run(job);
            report.dispatched = run.spawned;
            if run.spawned {
                report.worker_started = Some(run.worker_started);
                report.worker_stopped = Some(run.worker_stopped);
            }
            let outcome = match run.outcome {
                PoolOutcome::Ready => ShellOutcome::Completed,
                PoolOutcome::TimedOut | PoolOutcome::QueueTimeout => ShellOutcome::ToolTimeout,
                PoolOutcome::Cancelled | PoolOutcome::QueueCancelled => ShellOutcome::Cancelled,
                PoolOutcome::ResourceLimitExceeded => {
                    resource_limit = true;
                    ShellOutcome::Failed
                }
                PoolOutcome::Unavailable
                | PoolOutcome::Saturated
                | PoolOutcome::Closed
                | PoolOutcome::InvalidJob => ShellOutcome::Failed,
            };
            (outcome, run.bytes)
        }
        None => {
            let run = run_process_worker(config.deadline, config.clock, cancelled, job);
            report.dispatched = true;
            report.worker_started = Some(run.worker_started);
            report.worker_stopped = Some(run.worker_stopped);
            let outcome = match run.outcome {
                WorkerOutcome::Ready => ShellOutcome::Completed,
                WorkerOutcome::TimedOut => ShellOutcome::ToolTimeout,
                WorkerOutcome::Cancelled => ShellOutcome::Cancelled,
                WorkerOutcome::ResourceLimitExceeded => {
                    resource_limit = true;
                    ShellOutcome::Failed
                }
                WorkerOutcome::Unavailable => ShellOutcome::Failed,
            };
            (outcome, run.bytes)
        }
    };
    if resource_limit {
        report.denial_reason = Some(RESOURCE_LIMIT_LABEL.to_string());
    }
    match outcome {
        ShellOutcome::Completed => {
            if let Some(label) = bytes
                .as_deref()
                .and_then(|bytes| toolchain_refusal_label(&command, bytes))
            {
                report.outcome = ShellOutcome::Failed;
                report.denial_reason = Some(label.to_string());
            } else {
                let evidence = bytes
                    .as_deref()
                    .and_then(|bytes| validated_evidence(&command, &args, bytes));
                match evidence {
                    Some(evidence) => {
                        report.events.push("command_completed");
                        report.evidence = Some(evidence);
                    }
                    None => report.outcome = ShellOutcome::Failed,
                }
            }
        }
        other => report.outcome = other,
    }
    report.events.push(terminal_event(report.outcome));
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use impkeeper_core::clock::FixedClock;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn spec() -> ProcessSpec {
        ProcessSpec {
            limits: None,
            program: PathBuf::from("/nonexistent/impkeeper-shell-worker"),
            args: Vec::new(),
            current_dir: None,
            on_spawned: None,
            on_started: None,
        }
    }

    fn step(command: &str, args: &[&str]) -> ShellStep {
        ShellStep {
            operation: SHELL_TOOL.into(),
            target_project: "project-a".into(),
            risk: RiskTier::R1Low,
            command: command.into(),
            args: args.iter().map(|value| value.to_string()).collect(),
            approval: None,
            job: spec(),
        }
    }

    fn config<'a>(clock: &'a FixedClock) -> ShellConfig<'a> {
        ShellConfig {
            profile: Profile::Developer,
            project: "project-a".into(),
            isolation_required: true,
            isolation_satisfied: true,
            deadline: None,
            clock: Some(clock),
            approvals: None,
            pool: None,
        }
    }

    #[test]
    fn allowlist_rejects_unlisted_commands_and_metacharacters() {
        assert_eq!(validate_command("fixture-tests", &[]), Ok(()));
        assert_eq!(validate_command("fixture-status", &[]), Ok(()));
        assert_eq!(
            validate_command("fixture-inspect", &["src/lib.rs".into()]),
            Ok(())
        );
        assert_eq!(validate_command("rm", &[]), Err("command_denied"));
        assert_eq!(
            validate_command("fixture-tests", &["x".into()]),
            Err("argument_invalid")
        );
        assert_eq!(
            validate_command("fixture-inspect", &["../outside.txt".into()]),
            Err("argument_invalid")
        );
        assert_eq!(
            validate_command("fixture-inspect", &["src/lib.rs;rm".into()]),
            Err("argument_invalid")
        );
        assert_eq!(
            validate_command("fixture-inspect", &["--force".into()]),
            Err("argument_invalid")
        );
        assert_eq!(
            validate_command("fixture-inspect", &["$(whoami)".into()]),
            Err("argument_invalid")
        );
        let too_many: Vec<String> = (0..9).map(|_| "a".to_string()).collect();
        assert_eq!(
            validate_command("fixture-tests", &too_many),
            Err("argument_invalid")
        );
        let too_long = "a".repeat(MAX_SHELL_ARG_BYTES + 1);
        assert_eq!(
            validate_command("fixture-inspect", &[too_long]),
            Err("argument_invalid")
        );
        assert_eq!(
            validate_command("fixture-inspect", &["a".into(), "b".into()]),
            Err("argument_invalid")
        );
        let exactly_max = "a".repeat(MAX_SHELL_ARG_BYTES);
        assert!(validate_command("fixture-inspect", &[exactly_max]).is_ok());
        assert_eq!(
            validate_command("toolchain-run", &["src/main.rs".into()]),
            Ok(())
        );
        assert_eq!(
            validate_command("sh", &["-c".into()]),
            Err("command_denied")
        );
        assert_eq!(
            validate_command("toolchain-run", &["../main.rs".into()]),
            Err("argument_invalid")
        );
        assert_eq!(
            validate_command("toolchain-run", &["/etc/passwd.rs".into()]),
            Err("argument_invalid")
        );
        assert_eq!(
            validate_command("toolchain-run", &["src/main.rs;rm".into()]),
            Err("argument_invalid")
        );
        assert_eq!(
            validate_command("toolchain-run", &["src/main.txt".into()]),
            Err("argument_invalid")
        );
        assert_eq!(
            validate_command("toolchain-run", &["src/main.rs".into(), "extra".into()]),
            Err("argument_invalid")
        );
        assert_eq!(validate_command("cargo-build", &[]), Ok(()));
        assert_eq!(validate_command("cargo-test", &[]), Ok(()));
        assert_eq!(
            validate_command("cargo-build", &["src/main.rs".into()]),
            Err("argument_invalid")
        );
        assert_eq!(
            validate_command("cargo-test", &["--release".into()]),
            Err("argument_invalid")
        );
    }

    #[test]
    fn cargo_evidence_and_refusal_labels_are_fixed() {
        for (command, status, compiled, passed, exit_code) in [
            ("cargo-build", "passed", true, true, 0),
            ("cargo-build", "compile_failed", false, false, 101),
            ("cargo-test", "passed", true, true, 0),
            ("cargo-test", "compile_failed", false, false, 101),
            ("cargo-test", "test_failed", true, false, 101),
        ] {
            let good = json!({
                "ok": true, "action": SHELL_TOOL, "command": command, "args_count": 0,
                "outside_denied": true, "network_denied": true, "env_isolated": true,
                "toolchain": "cargo", "compiled": compiled, "passed": passed,
                "status": status, "exit_code": exit_code,
                "diagnostics": "error: missing value\n", "diagnostics_bytes": 21,
                "diagnostics_truncated": false, "extra": "must not be exported"
            });
            let evidence = validated_evidence(command, &[], &serde_json::to_vec(&good).unwrap())
                .expect("valid cargo evidence");
            assert_eq!(evidence["toolchain"], "cargo");
            assert_eq!(evidence["status"], status);
            assert_eq!(evidence["compiled"], compiled);
            assert_eq!(evidence["passed"], passed);
            assert_eq!(evidence["exit_code"], exit_code);
            assert_eq!(evidence["diagnostics"], "error: missing value\n");
            assert_eq!(evidence["diagnostics_bytes"], 21);
            assert_eq!(evidence["diagnostics_truncated"], false);
            assert!(evidence.get("extra").is_none());
        }

        // A genuinely truncated capture is accepted with an honest flag.
        let long = "a".repeat(MAX_CARGO_DIAGNOSTICS_BYTES);
        let mut truncated = json!({
            "ok": true, "action": SHELL_TOOL, "command": "cargo-build", "args_count": 0,
            "outside_denied": true, "network_denied": true, "env_isolated": true,
            "toolchain": "cargo", "compiled": true, "passed": true, "status": "passed",
            "exit_code": 0, "diagnostics": long, "diagnostics_bytes": MAX_CARGO_DIAGNOSTICS_BYTES + 500,
            "diagnostics_truncated": true
        });
        let evidence =
            validated_evidence("cargo-build", &[], &serde_json::to_vec(&truncated).unwrap())
                .expect("valid truncated cargo evidence");
        assert_eq!(evidence["diagnostics_truncated"], true);
        truncated["diagnostics_truncated"] = json!(false);
        assert!(
            validated_evidence("cargo-build", &[], &serde_json::to_vec(&truncated).unwrap())
                .is_none()
        );

        let good = json!({
            "ok": true, "action": SHELL_TOOL, "command": "cargo-test", "args_count": 0,
            "outside_denied": true, "network_denied": true, "env_isolated": true,
            "toolchain": "cargo", "compiled": true, "passed": false, "status": "test_failed",
            "exit_code": 101, "diagnostics": "test failed\n", "diagnostics_bytes": 12,
            "diagnostics_truncated": false
        });
        for mutate in [
            ("toolchain", json!("rustc")),
            ("status", json!("unknown")),
            ("status", json!("passed")),
            ("compiled", json!(false)),
            ("passed", json!(true)),
            ("exit_code", json!(0)),
            ("exit_code", json!("101")),
            ("diagnostics", json!("bad\u{7f}control")),
            (
                "diagnostics",
                json!("a".repeat(MAX_CARGO_DIAGNOSTICS_BYTES + 1)),
            ),
            ("diagnostics_bytes", json!(11)),
            ("diagnostics_bytes", json!(MAX_CARGO_OUTPUT_HARD_BYTES + 1)),
            ("diagnostics_bytes", json!(u64::MAX)),
            ("diagnostics_truncated", json!(true)),
            ("diagnostics_truncated", json!(null)),
        ] {
            let mut bad = good.clone();
            bad[mutate.0] = mutate.1;
            assert!(
                validated_evidence("cargo-test", &[], &serde_json::to_vec(&bad).unwrap()).is_none(),
                "mutation {} must fail",
                mutate.0
            );
        }
        // cargo-build cannot claim a test failure.
        let mut build_test_failed = good.clone();
        build_test_failed["command"] = json!("cargo-build");
        assert!(
            validated_evidence(
                "cargo-build",
                &[],
                &serde_json::to_vec(&build_test_failed).unwrap()
            )
            .is_none()
        );
        for (error, expected) in [
            ("toolchain_unavailable", "toolchain_unavailable"),
            ("toolchain_timeout", "toolchain_timeout"),
            ("output_oversize", "output_oversize"),
        ] {
            let refusal = json!({
                "ok": false, "action": SHELL_TOOL, "command": "cargo-build", "error": error
            });
            assert_eq!(
                toolchain_refusal_label("cargo-build", &serde_json::to_vec(&refusal).unwrap()),
                Some(expected)
            );
            assert_eq!(
                toolchain_refusal_label("toolchain-run", &serde_json::to_vec(&refusal).unwrap()),
                None
            );
        }
    }

    #[test]
    fn toolchain_evidence_and_refusal_labels_are_fixed() {
        let good = json!({
            "ok": true, "action": SHELL_TOOL, "command": "toolchain-run", "args_count": 1,
            "outside_denied": true, "network_denied": true, "env_isolated": true,
            "toolchain": "rustc", "source": "src/main.rs", "compiled": true, "exit_code": 0,
            "output": "toolchain-ok", "output_bytes": 12, "output_truncated": false,
            "extra": "must not be exported"
        });
        let args = ["src/main.rs".to_string()];
        let evidence =
            validated_evidence("toolchain-run", &args, &serde_json::to_vec(&good).unwrap())
                .expect("valid toolchain evidence");
        assert_eq!(evidence["toolchain"], "rustc");
        assert_eq!(evidence["source"], "src/main.rs");
        assert_eq!(evidence["compiled"], true);
        assert_eq!(evidence["exit_code"], 0);
        assert_eq!(evidence["output"], "toolchain-ok");
        assert_eq!(evidence["output_bytes"], 12);
        assert_eq!(evidence["output_truncated"], false);
        assert!(evidence.get("extra").is_none());

        // A genuinely truncated capture is accepted with a bounded excerpt.
        let capped = "a".repeat(MAX_TOOLCHAIN_OUTPUT_BYTES);
        let mut truncated = good.clone();
        truncated["output"] = json!(capped);
        truncated["output_bytes"] = json!(MAX_TOOLCHAIN_CAPTURE_BYTES);
        truncated["output_truncated"] = json!(true);
        let evidence = validated_evidence(
            "toolchain-run",
            &args,
            &serde_json::to_vec(&truncated).unwrap(),
        )
        .expect("valid truncated toolchain evidence");
        assert_eq!(evidence["output_truncated"], true);
        assert_eq!(evidence["output_bytes"], MAX_TOOLCHAIN_CAPTURE_BYTES);

        for mutate in [
            ("toolchain", json!("gcc")),
            ("source", json!("src/other.rs")),
            ("compiled", json!(false)),
            ("exit_code", json!(1)),
            ("output", json!("bad\u{7f}control")),
            ("output", json!("a".repeat(MAX_TOOLCHAIN_OUTPUT_BYTES + 1))),
            ("output_bytes", json!("12")),
            ("output_bytes", json!(11)),
            ("output_bytes", json!(13)),
            ("output_bytes", json!(MAX_TOOLCHAIN_CAPTURE_BYTES + 1)),
            ("output_bytes", json!(u64::MAX)),
            ("output_truncated", json!(true)),
            ("output_truncated", json!(null)),
        ] {
            let mut bad = good.clone();
            bad[mutate.0] = mutate.1;
            assert!(
                validated_evidence("toolchain-run", &args, &serde_json::to_vec(&bad).unwrap())
                    .is_none(),
                "mutation {} must fail",
                mutate.0
            );
        }
        for (error, expected) in [
            ("toolchain_unavailable", "toolchain_unavailable"),
            ("compile_failed", "compile_failed"),
            ("program_failed", "program_failed"),
            ("toolchain_timeout", "toolchain_timeout"),
        ] {
            let refusal = json!({
                "ok": false, "action": SHELL_TOOL, "command": "toolchain-run", "error": error
            });
            assert_eq!(
                toolchain_refusal_label("toolchain-run", &serde_json::to_vec(&refusal).unwrap()),
                Some(expected)
            );
        }
        let unlisted = json!({
            "ok": false, "action": SHELL_TOOL, "command": "toolchain-run", "error": "something_else"
        });
        assert_eq!(
            toolchain_refusal_label("toolchain-run", &serde_json::to_vec(&unlisted).unwrap()),
            None
        );
        let wrong_command = json!({
            "ok": false, "action": SHELL_TOOL, "command": "fixture-tests", "error": "compile_failed"
        });
        assert_eq!(
            toolchain_refusal_label(
                "toolchain-run",
                &serde_json::to_vec(&wrong_command).unwrap()
            ),
            None
        );
    }

    #[test]
    fn evidence_requires_matching_flags_and_internally_consistent_claims() {
        let good = json!({
            "ok": true, "action": SHELL_TOOL, "command": "fixture-tests", "args_count": 0,
            "outside_denied": true, "network_denied": true, "env_isolated": true,
            "passed": false, "checks": 2, "failures": 2,
            "extra": "must not be exported"
        });
        let evidence =
            validated_evidence("fixture-tests", &[], &serde_json::to_vec(&good).unwrap())
                .expect("valid evidence");
        assert_eq!(evidence["passed"], false);
        assert_eq!(evidence["checks"], 2);
        assert_eq!(evidence["failures"], 2);
        assert!(evidence.get("extra").is_none());

        for mutate in [
            ("ok", json!(false)),
            ("action", json!("other")),
            ("command", json!("fixture-status")),
            ("args_count", json!(1)),
            ("outside_denied", json!(false)),
            ("network_denied", json!(false)),
            ("env_isolated", json!(false)),
            ("passed", json!(true)),
            ("checks", json!(3)),
            ("failures", json!(3)),
        ] {
            let mut bad = good.clone();
            bad[mutate.0] = mutate.1;
            assert!(
                validated_evidence("fixture-tests", &[], &serde_json::to_vec(&bad).unwrap())
                    .is_none(),
                "mutation {} must fail",
                mutate.0
            );
        }
        let missing = json!({
            "ok": true, "action": SHELL_TOOL, "command": "fixture-tests", "args_count": 0,
            "outside_denied": true, "network_denied": true, "env_isolated": true,
            "passed": true, "checks": 2
        });
        assert!(
            validated_evidence("fixture-tests", &[], &serde_json::to_vec(&missing).unwrap())
                .is_none()
        );
        let inspect = json!({
            "ok": true, "action": SHELL_TOOL, "command": "fixture-inspect", "args_count": 1,
            "outside_denied": true, "network_denied": true, "env_isolated": true,
            "file": "notes.txt", "lines": 1, "bytes": 7
        });
        assert!(
            validated_evidence(
                "fixture-inspect",
                &["notes.txt".into()],
                &serde_json::to_vec(&inspect).unwrap()
            )
            .is_some()
        );
        assert!(
            validated_evidence(
                "fixture-inspect",
                &["src/lib.rs".into()],
                &serde_json::to_vec(&inspect).unwrap()
            )
            .is_none()
        );
        let status = json!({
            "ok": true, "action": SHELL_TOOL, "command": "fixture-status", "args_count": 0,
            "outside_denied": true, "network_denied": true, "env_isolated": true,
            "status": "ready"
        });
        assert!(
            validated_evidence("fixture-status", &[], &serde_json::to_vec(&status).unwrap())
                .is_some()
        );
    }

    #[test]
    fn gate_failures_never_spawn_the_worker() {
        let clock = FixedClock::new(1000);
        let policy = PolicyEngine::new();
        let cancelled = || false;
        let mut cfg = config(&clock);

        let unlisted = run_shell(step("rm", &[]), &policy, &cfg, &cancelled);
        assert_eq!(unlisted.outcome, ShellOutcome::ToolDenied);
        assert_eq!(unlisted.denial_reason.as_deref(), Some("command_denied"));
        assert!(!unlisted.dispatched);
        assert_eq!(unlisted.events, vec!["command_denied", "tool_denied"]);

        let injection = run_shell(
            step("fixture-inspect", &["src/lib.rs;id"]),
            &policy,
            &cfg,
            &cancelled,
        );
        assert_eq!(injection.denial_reason.as_deref(), Some("argument_invalid"));
        assert!(!injection.dispatched);

        cfg.isolation_satisfied = false;
        let no_isolation = run_shell(step("fixture-tests", &[]), &policy, &cfg, &cancelled);
        assert_eq!(
            no_isolation.denial_reason.as_deref(),
            Some("isolation_unavailable")
        );
        assert!(no_isolation.worker_started.is_none());

        cfg.isolation_satisfied = true;
        cfg.deadline = Some(1000);
        let expired = run_shell(step("fixture-tests", &[]), &policy, &cfg, &cancelled);
        assert_eq!(expired.outcome, ShellOutcome::ToolTimeout);
        assert_eq!(expired.events, vec!["tool_timeout"]);

        cfg.deadline = Some(2000);
        cfg.clock = None;
        let no_clock = run_shell(step("fixture-tests", &[]), &policy, &cfg, &cancelled);
        assert_eq!(no_clock.outcome, ShellOutcome::ToolTimeout);
        assert!(!no_clock.dispatched);
    }

    #[test]
    fn ask_without_binding_waits_and_cancellation_precedes_dispatch() {
        let clock = FixedClock::new(1000);
        let policy = PolicyEngine::new();
        let cfg = ShellConfig {
            profile: Profile::Assistant,
            project: "project-a".into(),
            isolation_required: true,
            isolation_satisfied: true,
            deadline: None,
            clock: Some(&clock),
            approvals: None,
            pool: None,
        };
        let mut ask = step("fixture-inspect", &["notes.txt"]);
        ask.risk = RiskTier::R2Modify;
        let not_cancelled = || false;
        let waiting = run_shell(ask, &policy, &cfg, &not_cancelled);
        assert_eq!(waiting.outcome, ShellOutcome::Waiting);
        assert_eq!(waiting.wait_reason.as_deref(), Some("approval"));
        assert!(!waiting.dispatched);
        assert_eq!(waiting.events, vec!["waiting"]);

        let cancelled = AtomicBool::new(true);
        let report = run_shell(
            step("fixture-tests", &[]),
            &policy,
            &config(&clock),
            &|| cancelled.load(Ordering::SeqCst),
        );
        assert_eq!(report.outcome, ShellOutcome::Cancelled);
        assert!(!report.dispatched);
        assert_eq!(report.events, vec!["cancelled"]);
    }

    #[test]
    fn pool_rejection_maps_to_fixed_outcomes_without_dispatch() {
        let clock = FixedClock::new(1000);
        let policy = PolicyEngine::new();
        let pool = WorkerPool::new(crate::pool::PoolLimits {
            max_workers: 1,
            max_queue: 0,
        })
        .expect("pool");
        pool.close();
        let cfg = ShellConfig {
            profile: Profile::Developer,
            project: "project-a".into(),
            isolation_required: true,
            isolation_satisfied: true,
            deadline: None,
            clock: Some(&clock),
            approvals: None,
            pool: Some(&pool),
        };
        let report = run_shell(step("fixture-tests", &[]), &policy, &cfg, &|| false);
        assert_eq!(report.outcome, ShellOutcome::Failed);
        assert!(!report.dispatched);
        assert!(report.worker_started.is_none());
        assert_eq!(report.events, vec!["command_allowed", "failed"]);
        assert_eq!(pool.snapshot().closed_rejected, 1);
    }

    fn shell_scope(command: &str, args: &[&str], risk: RiskTier) -> ApprovalScope {
        ApprovalScope {
            project_id: "project-a".into(),
            task_id: "task-1".into(),
            tool: SHELL_TOOL.into(),
            operation: SHELL_TOOL.into(),
            target: command.into(),
            parameters: json!({"command": command, "args": args}),
            credential_scope: vec![],
            risk,
        }
    }

    fn approved_store(scope: &ApprovalScope, with_proof: bool) -> (ApprovalStore, String) {
        let store = ApprovalStore::new(Box::new(FixedClock::new(1000)));
        let id = store.submit(scope.clone(), None, true).expect("submit");
        let principal =
            impkeeper_security::approvals::reject_model_authority("owner").expect("owner");
        let proof = impkeeper_security::approvals::OwnerProof::from_authenticated_session(
            &principal, "session", 1000,
        );
        store
            .approve(&id, scope, "owner", with_proof.then_some(&proof))
            .expect("approve");
        (store, id)
    }

    #[test]
    fn approval_scope_must_match_dispatched_step() {
        let clock = FixedClock::new(1000);
        let policy = PolicyEngine::new();
        let stored = shell_scope("fixture-inspect", &["notes.txt"], RiskTier::R2Modify);
        let (store, id) = approved_store(&stored, false);
        let cfg = ShellConfig {
            profile: Profile::Assistant,
            project: "project-a".into(),
            isolation_required: true,
            isolation_satisfied: true,
            deadline: None,
            clock: Some(&clock),
            approvals: Some(&store),
            pool: None,
        };
        // The exact approved action still works and consumes the one-time
        // approval (the dummy worker binary is intentionally absent).
        let mut exact = step("fixture-inspect", &["notes.txt"]);
        exact.risk = RiskTier::R2Modify;
        exact.approval = Some((id.clone(), stored.clone()));
        let report = run_shell(exact, &policy, &cfg, &|| false);
        assert_eq!(report.outcome, ShellOutcome::Failed);
        assert!(report.dispatched);
        assert_eq!(
            report.events,
            vec!["approval_revalidated", "command_allowed", "failed"]
        );
        assert!(matches!(
            store.get(&id).map(|approval| approval.status),
            Some(ApprovalStatus::Consumed { .. })
        ));

        // A different command/argument set presenting the old approved scope
        // must be denied without consuming or invalidating the approval.
        let (store2, id2) = approved_store(&stored, false);
        let cfg2 = ShellConfig {
            approvals: Some(&store2),
            ..cfg
        };
        let mut attack = step("fixture-tests", &[]);
        attack.risk = RiskTier::R2Modify;
        attack.approval = Some((id2.clone(), stored.clone()));
        let report = run_shell(attack, &policy, &cfg2, &|| false);
        assert_eq!(report.outcome, ShellOutcome::ToolDenied);
        assert_eq!(report.denial_reason.as_deref(), Some("approval_invalid"));
        assert!(!report.dispatched);
        assert_eq!(report.events, vec!["command_denied", "tool_denied"]);
        assert!(
            matches!(
                store2.get(&id2).map(|approval| approval.status),
                Some(ApprovalStatus::Approved { .. })
            ),
            "approval must stay approved and unconsumed after a mismatched step"
        );

        assert!(scope_matches(
            &stored,
            "project-a",
            RiskTier::R2Modify,
            "fixture-inspect",
            &["notes.txt".into()]
        ));
        for mutate in [(0, "project-b"), (1, "other")] {
            let mut bad = stored.clone();
            match mutate.0 {
                0 => bad.project_id = mutate.1.into(),
                _ => bad.tool = mutate.1.into(),
            }
            assert!(!scope_matches(
                &bad,
                "project-a",
                RiskTier::R2Modify,
                "fixture-inspect",
                &["notes.txt".into()]
            ));
        }
        let mut bad = stored.clone();
        bad.operation = "other".into();
        assert!(!scope_matches(
            &bad,
            "project-a",
            RiskTier::R2Modify,
            "fixture-inspect",
            &["notes.txt".into()]
        ));
        let mut bad = stored.clone();
        bad.credential_scope = vec!["reference".into()];
        assert!(!scope_matches(
            &bad,
            "project-a",
            RiskTier::R2Modify,
            "fixture-inspect",
            &["notes.txt".into()]
        ));
        let mut bad = stored.clone();
        bad.parameters = json!({"command": "fixture-inspect", "args": ["src/lib.rs"]});
        assert!(!scope_matches(
            &bad,
            "project-a",
            RiskTier::R2Modify,
            "fixture-inspect",
            &["notes.txt".into()]
        ));
        assert!(!scope_matches(
            &stored,
            "project-a",
            RiskTier::R1Low,
            "fixture-inspect",
            &["notes.txt".into()]
        ));
        assert!(!scope_matches(
            &stored,
            "project-a",
            RiskTier::R2Modify,
            "fixture-tests",
            &[]
        ));
    }

    #[test]
    fn high_assurance_ask_waits_when_pending_and_rejects_low_assurance_scope() {
        let clock = FixedClock::new(1000);
        let policy = PolicyEngine::new();
        let scope = shell_scope("fixture-tests", &[], RiskTier::R3Sensitive);
        let store = ApprovalStore::new(Box::new(FixedClock::new(1000)));
        let id = store.submit(scope.clone(), None, true).expect("submit");
        let cfg = ShellConfig {
            profile: Profile::Assistant,
            project: "project-a".into(),
            isolation_required: true,
            isolation_satisfied: true,
            deadline: None,
            clock: Some(&clock),
            approvals: Some(&store),
            pool: None,
        };
        let mut high = step("fixture-tests", &[]);
        high.risk = RiskTier::R3Sensitive;
        high.approval = Some((id.clone(), scope.clone()));
        let waiting = run_shell(high, &policy, &cfg, &|| false);
        assert_eq!(waiting.outcome, ShellOutcome::Waiting);
        assert_eq!(waiting.wait_reason.as_deref(), Some("approval"));
        assert_eq!(waiting.events, vec!["waiting"]);
        assert!(matches!(
            store.get(&id).map(|approval| approval.status),
            Some(ApprovalStatus::Pending)
        ));

        // A low-assurance approved scope cannot satisfy an R3 step even when
        // presented verbatim.
        let low_scope = shell_scope("fixture-tests", &[], RiskTier::R2Modify);
        let (low_store, low_id) = approved_store(&low_scope, false);
        let low_cfg = ShellConfig {
            profile: Profile::Assistant,
            project: "project-a".into(),
            isolation_required: true,
            isolation_satisfied: true,
            deadline: None,
            clock: Some(&clock),
            approvals: Some(&low_store),
            pool: None,
        };
        let mut mismatch = step("fixture-tests", &[]);
        mismatch.risk = RiskTier::R3Sensitive;
        mismatch.approval = Some((low_id.clone(), low_scope));
        let denied = run_shell(mismatch, &policy, &low_cfg, &|| false);
        assert_eq!(denied.outcome, ShellOutcome::ToolDenied);
        assert_eq!(denied.denial_reason.as_deref(), Some("approval_invalid"));
        assert!(!denied.dispatched);
        assert!(matches!(
            low_store.get(&low_id).map(|approval| approval.status),
            Some(ApprovalStatus::Approved {
                high_assurance: false,
                ..
            })
        ));

        // Pairing the same low-assurance approval record with a present scope
        // that matches the R3 step reaches the high-assurance pre-check
        // directly and denies without consuming the stored record.
        let mut low_id_step = step("fixture-tests", &[]);
        low_id_step.risk = RiskTier::R3Sensitive;
        low_id_step.approval = Some((low_id.clone(), scope.clone()));
        let denied = run_shell(low_id_step, &policy, &low_cfg, &|| false);
        assert_eq!(denied.outcome, ShellOutcome::ToolDenied);
        assert_eq!(denied.denial_reason.as_deref(), Some("approval_invalid"));
        assert!(!denied.dispatched);
        assert_eq!(denied.events, vec!["command_denied", "tool_denied"]);
        assert!(matches!(
            low_store.get(&low_id).map(|approval| approval.status),
            Some(ApprovalStatus::Approved {
                high_assurance: false,
                ..
            })
        ));

        // High-assurance approval (owner proof) passes the
        // gate and reaches dispatch.
        let principal =
            impkeeper_security::approvals::reject_model_authority("owner").expect("owner");
        let proof = impkeeper_security::approvals::OwnerProof::from_authenticated_session(
            &principal, "session", 1000,
        );
        store
            .approve(&id, &scope, "owner", Some(&proof))
            .expect("approve high assurance");
        let mut approved_step = step("fixture-tests", &[]);
        approved_step.risk = RiskTier::R3Sensitive;
        approved_step.approval = Some((id.clone(), scope.clone()));
        let report = run_shell(approved_step, &policy, &cfg, &|| false);
        assert_eq!(report.outcome, ShellOutcome::Failed);
        assert!(report.dispatched);
        assert_eq!(
            report.events,
            vec!["approval_revalidated", "command_allowed", "failed"]
        );
        assert!(matches!(
            store.get(&id).map(|approval| approval.status),
            Some(ApprovalStatus::Consumed { .. })
        ));

        // A consumed high-assurance approval reports approval_consumed.
        let mut consumed_step = step("fixture-tests", &[]);
        consumed_step.risk = RiskTier::R3Sensitive;
        consumed_step.approval = Some((id, scope));
        let denied = run_shell(consumed_step, &policy, &cfg, &|| false);
        assert_eq!(denied.outcome, ShellOutcome::ToolDenied);
        assert_eq!(denied.denial_reason.as_deref(), Some("approval_consumed"));
        assert!(!denied.dispatched);
    }

    #[test]
    fn allow_with_binding_revalidates_and_gate_ordering_holds() {
        let clock = FixedClock::new(1000);
        let policy = PolicyEngine::new();
        let scope = shell_scope("fixture-tests", &[], RiskTier::R1Low);
        let store = ApprovalStore::new(Box::new(FixedClock::new(1000)));
        let id = store.submit(scope.clone(), None, true).expect("submit");
        let cfg = ShellConfig {
            profile: Profile::Developer,
            project: "project-a".into(),
            isolation_required: true,
            isolation_satisfied: true,
            deadline: None,
            clock: Some(&clock),
            approvals: Some(&store),
            pool: None,
        };
        let mut bound = step("fixture-tests", &[]);
        bound.approval = Some((id.clone(), scope.clone()));
        let waiting = run_shell(bound, &policy, &cfg, &|| false);
        assert_eq!(waiting.outcome, ShellOutcome::Waiting);
        assert_eq!(waiting.events, vec!["waiting"]);

        store
            .approve(
                &id,
                &shell_scope("fixture-tests", &[], RiskTier::R1Low),
                "owner",
                None,
            )
            .expect("approve");
        let mut bound = step("fixture-tests", &[]);
        bound.approval = Some((id.clone(), scope));
        let report = run_shell(bound, &policy, &cfg, &|| false);
        assert_eq!(report.outcome, ShellOutcome::Failed);
        assert_eq!(
            report.events,
            vec!["approval_revalidated", "command_allowed", "failed"]
        );
        assert!(matches!(
            store.get(&id).map(|approval| approval.status),
            Some(ApprovalStatus::Consumed { .. })
        ));

        // A mislabelled operation is rejected before policy and dispatch.
        let mut mislabelled = step("fixture-tests", &[]);
        mislabelled.operation = "other_operation".into();
        let report = run_shell(mislabelled, &policy, &cfg, &|| false);
        assert_eq!(report.outcome, ShellOutcome::ToolDenied);
        assert_eq!(report.denial_reason.as_deref(), Some("invalid_operation"));
        assert!(!report.dispatched);
        assert_eq!(report.events, vec!["command_denied", "tool_denied"]);

        // Cancellation and deadline checks precede command validation.
        let cancelled_report = run_shell(step("rm", &[]), &policy, &config(&clock), &|| true);
        assert_eq!(cancelled_report.outcome, ShellOutcome::Cancelled);
        assert_eq!(cancelled_report.events, vec!["cancelled"]);
        let mut expired_cfg = config(&clock);
        expired_cfg.deadline = Some(1000);
        let expired_report = run_shell(step("rm", &[]), &policy, &expired_cfg, &|| false);
        assert_eq!(expired_report.outcome, ShellOutcome::ToolTimeout);
        assert_eq!(expired_report.events, vec!["tool_timeout"]);

        // Command validation precedes policy evaluation.
        let mut policy = PolicyEngine::new();
        policy.set_project_policy(
            "project-a",
            impkeeper_security::policy::ProjectPolicy {
                denied_operations: vec![SHELL_TOOL.into()],
                ..Default::default()
            },
        );
        let report = run_shell(step("rm", &[]), &policy, &config(&clock), &|| false);
        assert_eq!(report.denial_reason.as_deref(), Some("command_denied"));
        let policy_report = run_shell(
            step("fixture-tests", &[]),
            &policy,
            &config(&clock),
            &|| false,
        );
        assert_eq!(
            policy_report.denial_reason.as_deref(),
            Some("project_policy_denied")
        );
    }

    struct SequenceClock(std::sync::atomic::AtomicUsize);

    impl Clock for SequenceClock {
        fn now_unix_seconds(&self) -> i64 {
            if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
                1000
            } else {
                1006
            }
        }
    }

    #[test]
    fn pool_queue_timeout_and_cancellation_map_without_dispatch() {
        let policy = PolicyEngine::new();
        let pool = WorkerPool::new(crate::pool::PoolLimits {
            max_workers: 1,
            max_queue: 1,
        })
        .expect("pool");
        let sequence = SequenceClock(std::sync::atomic::AtomicUsize::new(0));
        let cfg = ShellConfig {
            profile: Profile::Developer,
            project: "project-a".into(),
            isolation_required: true,
            isolation_satisfied: true,
            deadline: Some(1005),
            clock: Some(&sequence),
            approvals: None,
            pool: Some(&pool),
        };
        let report = run_shell(step("fixture-tests", &[]), &policy, &cfg, &|| false);
        assert_eq!(report.outcome, ShellOutcome::ToolTimeout);
        assert!(!report.dispatched);
        assert!(report.worker_started.is_none());
        assert_eq!(report.events, vec!["command_allowed", "tool_timeout"]);
        assert_eq!(pool.snapshot().queue_timeout, 1);

        let calls = std::sync::atomic::AtomicUsize::new(0);
        let clock = FixedClock::new(1000);
        let cancelled = || calls.fetch_add(1, Ordering::SeqCst) >= 1;
        let cfg = ShellConfig {
            profile: Profile::Developer,
            project: "project-a".into(),
            isolation_required: true,
            isolation_satisfied: true,
            deadline: None,
            clock: Some(&clock),
            approvals: None,
            pool: Some(&pool),
        };
        let report = run_shell(step("fixture-tests", &[]), &policy, &cfg, &cancelled);
        assert_eq!(report.outcome, ShellOutcome::Cancelled);
        assert!(!report.dispatched);
        assert!(report.worker_started.is_none());
        assert_eq!(report.events, vec!["command_allowed", "cancelled"]);
        assert_eq!(pool.snapshot().queue_cancelled, 1);
    }
}
