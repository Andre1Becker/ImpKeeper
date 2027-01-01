//! Headless `task-dispatch`: the production caller for the task-bound tool
//! dispatch gate (beta B3, ADR 0198, ADR 0224).
//!
//! The trusted host supplies the task scope, the lease proof it holds while
//! the task is active, the checkpoint steps, the action id and the operation
//! input. The three subcommands call `Orchestrator::run_task_shell`,
//! `run_task_extension_worker` and `call_task_extension_mcp_tool`, so the
//! emergency stop, lease proof, steering invalidation and impact budget govern
//! every dispatch. The shell command exposes no profile option: the stored
//! effective autonomy level is the sole authority (ADR 0223).

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand, ValueEnum};
use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_core::ids::SystemRandom;
use impkeeper_core::impact::ImpactBudget;
use impkeeper_core::redaction::{PayloadRedactor, Redactor};
use impkeeper_orchestrator::extensions::ExtensionMcpTransport;
use impkeeper_orchestrator::{
    ExtensionAuthority, ExtensionKey, ExtensionMcpCallRequest, ExtensionWorkerRequest,
    InstallScope, LeaseProof, Orchestrator, OrchestratorError, ScopeContext, TaskDispatch,
    WorkerInput,
};
use impkeeper_runtime::ProcessSpec;
use impkeeper_runtime::mcp::{
    EndpointIdentity, HttpReply, IoControl, MAX_MCP_MESSAGE_BYTES, McpError,
};
use impkeeper_runtime::shell::{SHELL_TOOL, ShellConfig, ShellOutcome, ShellReport, ShellStep};
use impkeeper_security::approvals::{ApprovalScope, ApprovalStore};
use impkeeper_security::broker::BrokerTarget;
use impkeeper_security::policy::{PolicyEngine, Profile, ProjectPolicy, RiskTier};
use serde_json::{Value, json};

type Failure = Box<dyn std::error::Error>;

#[derive(Debug, Args)]
pub struct TaskDispatchArgs {
    #[command(subcommand)]
    command: TaskDispatchCommand,
}

#[derive(Debug, Subcommand)]
enum TaskDispatchCommand {
    /// Dispatch the allowlisted shell tool for a claimed task through the gate.
    Shell(ShellArgs),
    /// Run an executable extension worker for a claimed task through the gate.
    ExtensionWorker(WorkerArgs),
    /// Call one extension MCP tool for a claimed task through the gate.
    ExtensionMcpCall(McpArgs),
}

#[derive(Debug, Args)]
struct DispatchScopeArgs {
    /// SQLite database path (opened and migrated).
    #[arg(long)]
    db: PathBuf,
    /// Project that owns the task.
    #[arg(long)]
    project: String,
    /// Claimed task.
    #[arg(long)]
    task: String,
    /// Lease owner held by the host while the task is active.
    #[arg(long)]
    owner: String,
    /// Lease epoch held by the host while the task is active.
    #[arg(long)]
    lease_epoch: u32,
    /// Comma-separated checkpoint steps the action depends on.
    #[arg(long)]
    steps: String,
    /// Names this one effect; an admitted id is not dispatched again.
    #[arg(long)]
    action_id: String,
    /// Configure the project host-policy impact budget from a JSON object.
    #[arg(long)]
    impact_budget: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Risk {
    R0,
    R1,
    R2,
    R3,
}

impl Risk {
    fn tier(self) -> RiskTier {
        match self {
            Risk::R0 => RiskTier::R0Observe,
            Risk::R1 => RiskTier::R1Low,
            Risk::R2 => RiskTier::R2Modify,
            Risk::R3 => RiskTier::R3Sensitive,
        }
    }
}

#[derive(Debug, Args)]
struct ShellArgs {
    #[command(flatten)]
    scope: DispatchScopeArgs,
    /// Sandboxed shell worker executable supplied by the host.
    #[arg(long)]
    worker_program: PathBuf,
    /// Worktree root supplied by the host.
    #[arg(long)]
    project_root: PathBuf,
    /// Existing file outside the worktree that the sandbox must deny reading.
    #[arg(long)]
    outside_probe: PathBuf,
    /// Allowlisted command name (`fixture-tests`, `fixture-inspect`, `fixture-status`).
    #[arg(long)]
    command: String,
    /// Command argument (repeatable).
    #[arg(long = "arg")]
    args: Vec<String>,
    /// Command risk tier for the policy evaluation.
    #[arg(long, value_enum, default_value = "r1")]
    risk: Risk,
    /// The host asserts the required isolation is satisfied.
    #[arg(long)]
    isolation_satisfied: bool,
    /// Existing durable approval id bound to the exact command.
    #[arg(long)]
    approval_id: Option<String>,
}

#[derive(Debug, Args)]
struct WorkerArgs {
    #[command(flatten)]
    scope: DispatchScopeArgs,
    /// Extension id of the installed package.
    #[arg(long)]
    extension: String,
    /// Installed extension version.
    #[arg(long)]
    version: String,
    /// Actor recorded on the run.
    #[arg(long, default_value = "operator-host")]
    actor: String,
    /// Durable approval reference bound to this worker run.
    #[arg(long)]
    approval_ref: String,
    /// Manifest entry point path.
    #[arg(long)]
    entry_point: String,
    /// Project root supplied by the host.
    #[arg(long)]
    project_root: PathBuf,
    /// Sandboxed extension worker executable supplied by the host.
    #[arg(long)]
    worker_program: PathBuf,
    /// Worker input as `name=value` (repeatable).
    #[arg(long = "input")]
    inputs: Vec<String>,
    /// Environment variable name (repeatable).
    #[arg(long = "env-name")]
    env_names: Vec<String>,
    /// Credential name (repeatable).
    #[arg(long = "credential-name")]
    credential_names: Vec<String>,
    /// Config key (repeatable).
    #[arg(long = "config-key")]
    config_keys: Vec<String>,
    /// Worker timeout in seconds.
    #[arg(long, default_value_t = 30)]
    timeout_seconds: u32,
}

#[derive(Debug, Args)]
struct McpArgs {
    #[command(flatten)]
    scope: DispatchScopeArgs,
    /// Registered extension MCP server id.
    #[arg(long)]
    server_id: String,
    /// Actor recorded on the call.
    #[arg(long, default_value = "operator-host")]
    actor: String,
    /// Durable approval reference bound to this MCP tool call.
    #[arg(long)]
    approval_ref: String,
    /// Tool name to call.
    #[arg(long)]
    tool_name: String,
    /// Tool arguments as a JSON value.
    #[arg(long)]
    arguments: String,
    /// Stdio MCP server executable supplied by the host.
    #[arg(long, conflicts_with = "mcp_endpoint")]
    mcp_program: Option<PathBuf>,
    /// Stdio MCP server argument (repeatable).
    #[arg(long = "mcp-arg", requires = "mcp_program", allow_hyphen_values = true)]
    mcp_args: Vec<String>,
    /// Worktree root supplied by the host; the `mcp` sandbox root for the
    /// stdio server.
    #[arg(long, requires = "mcp_program", conflicts_with = "mcp_endpoint")]
    project_root: Option<PathBuf>,
    /// Loopback streamable HTTP endpoint (`http://127.0.0.1:<port>/<path>`).
    #[arg(long)]
    mcp_endpoint: Option<String>,
}

fn refused(error: OrchestratorError) -> Failure {
    format!("task-dispatch refused: {}", error.label()).into()
}

fn refused_label(label: &str) -> Failure {
    format!("task-dispatch refused: {label}").into()
}

fn open(db: &Path, clock: &dyn Clock) -> Result<Orchestrator, Failure> {
    if !db.is_file() {
        return Err("task-dispatch: database not found".into());
    }
    Ok(Orchestrator::open(db, clock, &mut SystemRandom)?)
}

fn approval_store(db: &Path) -> Result<ApprovalStore, Failure> {
    ApprovalStore::open_durable(db, Box::new(SystemClock), Redactor::empty())
        .map_err(|_| "task-dispatch: approval store unavailable".into())
}

fn parse_steps(text: &str) -> Result<Vec<i64>, Failure> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    text.split(',')
        .map(|part| {
            part.trim().parse::<i64>().map_err(|_| -> Failure {
                "task-dispatch: --steps must be comma-separated integers".into()
            })
        })
        .collect()
}

fn apply_budget(
    orch: &mut Orchestrator,
    project: &str,
    impact_budget: &Option<String>,
) -> Result<(), Failure> {
    let Some(text) = impact_budget else {
        return Ok(());
    };
    let budget: ImpactBudget = serde_json::from_str(text)
        .map_err(|_| -> Failure { "invalid task-dispatch input: impact_budget".into() })?;
    budget.validate().map_err(|error| -> Failure {
        format!("invalid task-dispatch input: {}", error.label()).into()
    })?;
    let mut policy = PolicyEngine::new();
    policy.set_project_policy(
        project,
        ProjectPolicy {
            denied_operations: Vec::new(),
            preauthorized_r3_operations: Vec::new(),
            impact_budget: Some(budget),
        },
    );
    orch.set_host_policy(policy);
    Ok(())
}

fn shell_refused(report: &ShellReport) -> Failure {
    if let Some(reason) = &report.denial_reason {
        return refused_label(reason);
    }
    match report.outcome {
        ShellOutcome::Waiting => {
            // A shell step the policy requires approval for but none can grant
            // (missing or pending) is the contract's `approval_required`.
            let reason = report.wait_reason.as_deref().unwrap_or("waiting");
            refused_label(if reason == "approval" {
                "approval_required"
            } else {
                reason
            })
        }
        ShellOutcome::ToolTimeout => refused_label("tool_timeout"),
        ShellOutcome::Cancelled => refused_label("cancelled"),
        ShellOutcome::Failed => refused_label("shell_failed"),
        ShellOutcome::ToolDenied => refused_label("tool_denied"),
        ShellOutcome::Completed => "task-dispatch: shell did not complete".into(),
    }
}

/// The scope the request itself describes. Passed to the gate when the
/// supplied approval id is not in the durable store, so the gate still reports
/// emergency stop, lease and steering labels first and then refuses
/// `approval_invalid` without consuming the action id or dispatching.
fn declared_shell_scope(args: &ShellArgs) -> ApprovalScope {
    ApprovalScope {
        project_id: args.scope.project.clone(),
        task_id: args.scope.task.clone(),
        tool: SHELL_TOOL.into(),
        operation: SHELL_TOOL.into(),
        target: args.command.clone(),
        parameters: json!({"command": args.command, "args": args.args}),
        credential_scope: Vec::new(),
        risk: args.risk.tier(),
    }
}

fn shell_on(
    orch: &mut Orchestrator,
    args: &ShellArgs,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> Result<Value, Failure> {
    let steps = parse_steps(&args.scope.steps)?;
    let task = TaskDispatch {
        task_id: &args.scope.task,
        proof: LeaseProof {
            owner: &args.scope.owner,
            lease_epoch: args.scope.lease_epoch,
        },
        steps: &steps,
        action_id: &args.scope.action_id,
    };
    let store = approval_store(&args.scope.db)?;
    let approval = match &args.approval_id {
        Some(id) => {
            let scope = store
                .get(id)
                .map(|record| record.scope.clone())
                .unwrap_or_else(|| declared_shell_scope(args));
            Some((id.clone(), scope))
        }
        None => None,
    };
    let mut job_args: Vec<OsString> = vec![
        "--project-root".into(),
        args.project_root.clone().into_os_string(),
        "--command".into(),
        args.command.clone().into(),
    ];
    for arg in &args.args {
        job_args.push("--arg".into());
        job_args.push(arg.into());
    }
    job_args.push("--outside-probe".into());
    job_args.push(args.outside_probe.clone().into_os_string());
    let job = ProcessSpec {
        limits: None,
        program: args.worker_program.clone(),
        args: job_args,
        current_dir: Some(args.project_root.clone()),
        on_spawned: None,
        on_started: None,
    };
    let step = ShellStep {
        operation: SHELL_TOOL.into(),
        target_project: args.scope.project.clone(),
        risk: args.risk.tier(),
        command: args.command.clone(),
        args: args.args.clone(),
        approval,
        job,
    };
    // No profile option: the stored effective autonomy level is the only
    // authority for the task-bound shell call. The ignored caller slot carries
    // the widest preset so a stored level can only narrow it.
    let config = ShellConfig {
        profile: Profile::Autonomous,
        project: args.scope.project.clone(),
        isolation_required: true,
        isolation_satisfied: args.isolation_satisfied,
        deadline: None,
        clock: Some(clock),
        approvals: Some(&store),
        pool: None,
    };
    let report = orch.run_task_shell(
        &task,
        step,
        &PolicyEngine::new(),
        &config,
        &|| false,
        clock,
        redactor,
    );
    if report.outcome != ShellOutcome::Completed {
        return Err(shell_refused(&report));
    }
    Ok(serde_json::to_value(&report)?)
}

fn worker_on(
    orch: &mut Orchestrator,
    args: &WorkerArgs,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> Result<Value, Failure> {
    let steps = parse_steps(&args.scope.steps)?;
    let task = TaskDispatch {
        task_id: &args.scope.task,
        proof: LeaseProof {
            owner: &args.scope.owner,
            lease_epoch: args.scope.lease_epoch,
        },
        steps: &steps,
        action_id: &args.scope.action_id,
    };
    let mut inputs = Vec::with_capacity(args.inputs.len());
    for entry in &args.inputs {
        let (name, value) = entry
            .split_once('=')
            .ok_or_else(|| -> Failure { "task-dispatch: --input must be name=value".into() })?;
        inputs.push(WorkerInput {
            name: name.to_string(),
            value: value.to_string(),
        });
    }
    let store = approval_store(&args.scope.db)?;
    let authority = ExtensionAuthority::new(&store);
    let request = ExtensionWorkerRequest {
        project_id: &args.scope.project,
        key: ExtensionKey {
            scope: InstallScope::Project,
            extension_id: &args.extension,
            version: &args.version,
        },
        actor: &args.actor,
        approval_ref: &args.approval_ref,
        context: ScopeContext {
            task_id: Some(args.scope.task.clone()),
            ..ScopeContext::project(&args.scope.project)
        },
        entry_point_path: &args.entry_point,
        inputs,
        env_names: args.env_names.clone(),
        credential_names: args.credential_names.clone(),
        config_keys: args.config_keys.clone(),
        timeout_seconds: args.timeout_seconds,
    };
    let run = orch
        .run_task_extension_worker(
            &task,
            &request,
            &authority,
            &args.project_root,
            &args.worker_program,
            None,
            None,
            clock,
            redactor,
        )
        .map_err(refused)?;
    Ok(json!({
        "run_seq": run.run_seq,
        "project_id": run.project_id,
        "extension_id": run.extension_id,
        "version": run.version,
        "entry_point_path": run.entry_point_path,
        "outcome": run.outcome,
        "reason": run.reason,
        "worker_started": run.worker_started,
        "worker_stopped": run.worker_stopped,
        "output_digest": run.output_digest,
        "output_size": run.output_size,
        "actor": run.actor,
    }))
}

fn parse_loopback_endpoint(text: &str) -> Result<EndpointIdentity, Failure> {
    let rest = text
        .strip_prefix("http://127.0.0.1:")
        .ok_or_else(|| -> Failure {
            "task-dispatch: --mcp-endpoint must be http://127.0.0.1:<port>/<path>".into()
        })?;
    let (port_text, path) = rest.split_once('/').ok_or_else(|| -> Failure {
        "task-dispatch: --mcp-endpoint must be http://127.0.0.1:<port>/<path>".into()
    })?;
    let port: u16 = port_text
        .parse()
        .map_err(|_| -> Failure { "task-dispatch: --mcp-endpoint has an invalid port".into() })?;
    if port == 0 || path.is_empty() || path.contains([' ', '?', '#', '\r', '\n']) {
        return Err("task-dispatch: --mcp-endpoint is invalid".into());
    }
    Ok(EndpointIdentity::loopback(port, &format!("/{path}")))
}

fn loopback_http_post(
    endpoint: &EndpointIdentity,
    _target: &BrokerTarget,
    headers: &[(String, String)],
    body: &[u8],
    control: &mut IoControl<'_>,
) -> Result<HttpReply, McpError> {
    control.check()?;
    let addr = format!("{}:{}", endpoint.host, endpoint.port);
    let mut stream =
        std::net::TcpStream::connect(&addr).map_err(|_| McpError::TransportUnavailable)?;
    let timeout = std::time::Duration::from_secs(30);
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let mut request = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\n",
        endpoint.path,
        addr,
        body.len()
    );
    for (name, value) in headers {
        // The Host and Content-Length lines are emitted once above; repeating
        // them would send duplicate framing headers.
        if name.eq_ignore_ascii_case("host") || name.eq_ignore_ascii_case("content-length") {
            continue;
        }
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .and_then(|_| stream.write_all(body))
        .and_then(|_| stream.flush())
        .map_err(|_| McpError::TransportUnavailable)?;
    // Read a bounded response head, then exactly Content-Length bytes when the
    // server frames the body, or read to EOF within the same byte bound.
    const MAX_HEAD_BYTES: usize = 16 * 1024;
    let mut response = Vec::new();
    let mut buf = [0u8; 4096];
    let split = loop {
        if let Some(position) = response.windows(4).position(|w| w == b"\r\n\r\n") {
            break position;
        }
        if response.len() >= MAX_HEAD_BYTES {
            return Err(McpError::InvalidResponse);
        }
        let read = stream
            .read(&mut buf)
            .map_err(|_| McpError::TransportUnavailable)?;
        if read == 0 {
            return Err(McpError::InvalidResponse);
        }
        response.extend_from_slice(&buf[..read]);
    };
    let head = std::str::from_utf8(&response[..split]).map_err(|_| McpError::InvalidResponse)?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or(McpError::InvalidResponse)?;
    let mut content_type = String::new();
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim();
            let value = value.trim();
            if name.eq_ignore_ascii_case("content-type") {
                content_type = value.to_string();
            } else if name.eq_ignore_ascii_case("content-length") {
                let length = value
                    .parse::<usize>()
                    .map_err(|_| McpError::InvalidResponse)?;
                if length > MAX_MCP_MESSAGE_BYTES {
                    return Err(McpError::Oversize);
                }
                content_length = Some(length);
            }
        }
    }
    let start = split + 4;
    if let Some(length) = content_length {
        while response.len() < start + length {
            let read = stream
                .read(&mut buf)
                .map_err(|_| McpError::TransportUnavailable)?;
            if read == 0 {
                return Err(McpError::InvalidResponse);
            }
            response.extend_from_slice(&buf[..read]);
        }
        let body = &response[start..start + length];
        control.check()?;
        return Ok(HttpReply {
            status,
            content_type,
            body: String::from_utf8_lossy(body).into_owned(),
        });
    }
    loop {
        if response.len() - start > MAX_MCP_MESSAGE_BYTES {
            return Err(McpError::Oversize);
        }
        let read = stream
            .read(&mut buf)
            .map_err(|_| McpError::TransportUnavailable)?;
        if read == 0 {
            break;
        }
        response.extend_from_slice(&buf[..read]);
    }
    if response.len() - start > MAX_MCP_MESSAGE_BYTES {
        return Err(McpError::Oversize);
    }
    control.check()?;
    Ok(HttpReply {
        status,
        content_type,
        body: String::from_utf8_lossy(&response[start..]).into_owned(),
    })
}

fn mcp_on(
    orch: &mut Orchestrator,
    args: &McpArgs,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> Result<Value, Failure> {
    let steps = parse_steps(&args.scope.steps)?;
    let task = TaskDispatch {
        task_id: &args.scope.task,
        proof: LeaseProof {
            owner: &args.scope.owner,
            lease_epoch: args.scope.lease_epoch,
        },
        steps: &steps,
        action_id: &args.scope.action_id,
    };
    let store = approval_store(&args.scope.db)?;
    let authority = ExtensionAuthority::new(&store);
    let request = ExtensionMcpCallRequest {
        project_id: &args.scope.project,
        actor: &args.actor,
        server_id: &args.server_id,
        approval_ref: &args.approval_ref,
        context: ScopeContext {
            task_id: Some(args.scope.task.clone()),
            ..ScopeContext::project(&args.scope.project)
        },
        tool_name: &args.tool_name,
        arguments_json: &args.arguments,
    };
    let transport = match (&args.mcp_endpoint, &args.mcp_program) {
        (Some(endpoint), _) => ExtensionMcpTransport::Http {
            endpoint: parse_loopback_endpoint(endpoint)?,
            post: Box::new(loopback_http_post),
        },
        (None, Some(program)) => {
            let Some(project_root) = &args.project_root else {
                return Err("task-dispatch: --mcp-program requires --project-root".into());
            };
            ExtensionMcpTransport::Stdio {
                program: program.clone(),
                args: args.mcp_args.iter().map(OsString::from).collect(),
                project_root: project_root.clone(),
            }
        }
        (None, None) => {
            return Err("task-dispatch: give --mcp-program or --mcp-endpoint".into());
        }
    };
    let call = orch
        .call_task_extension_mcp_tool(
            &task, &request, &authority, transport, None, clock, redactor,
        )
        .map_err(refused)?;
    Ok(json!({
        "call_seq": call.call_seq,
        "project_id": call.project_id,
        "server_id": call.server_id,
        "tool_name": call.tool_name,
        "outcome": call.outcome,
        "reason": call.reason,
        "is_error": call.is_error,
        "output_digest": call.output_digest,
        "output_size": call.output_size,
        "called_by": call.called_by,
    }))
}

pub fn run(args: &TaskDispatchArgs) -> Result<Value, Failure> {
    let clock = SystemClock;
    let redactor = Redactor::empty();
    match &args.command {
        TaskDispatchCommand::Shell(shell) => {
            let mut orch = open(&shell.scope.db, &clock)?;
            apply_budget(&mut orch, &shell.scope.project, &shell.scope.impact_budget)?;
            shell_on(&mut orch, shell, &clock, &redactor)
        }
        TaskDispatchCommand::ExtensionWorker(worker) => {
            let mut orch = open(&worker.scope.db, &clock)?;
            apply_budget(
                &mut orch,
                &worker.scope.project,
                &worker.scope.impact_budget,
            )?;
            worker_on(&mut orch, worker, &clock, &redactor)
        }
        TaskDispatchCommand::ExtensionMcpCall(mcp) => {
            let mut orch = open(&mcp.scope.db, &clock)?;
            apply_budget(&mut orch, &mcp.scope.project, &mcp.scope.impact_budget)?;
            mcp_on(&mut orch, mcp, &clock, &redactor)
        }
    }
}
