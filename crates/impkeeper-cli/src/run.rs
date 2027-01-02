use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::Args;
use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_core::ids::SystemRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_orchestrator::Orchestrator;
use impkeeper_orchestrator::runner::{
    RunnerOutcome, RunnerProviderAuth, RunnerRequest, RunnerRoute, WorktreeConfig,
    run_next_task_with_worktree,
};
use impkeeper_runtime::{ProcessSpec, ToolJob};

/// Run one eligible durable task through the headless runner on an explicit
/// loopback openai-compatible provider route or an operator provider route
/// file (version 2 adds bounded failover routes).
#[derive(Debug, Args)]
pub struct RunArgs {
    /// SQLite database path (opened and migrated).
    #[arg(long)]
    pub db: PathBuf,
    /// Project that owns the task.
    #[arg(long)]
    pub project: String,
    /// Task id; created when absent and required to be the project FIFO head.
    #[arg(long)]
    pub task: String,
    /// Bounded task goal sent to the provider as the user message.
    #[arg(long)]
    pub goal: String,
    /// Project root holding the bound test report.
    #[arg(long)]
    pub project_root: PathBuf,
    /// Relative report name inside the project root.
    #[arg(long)]
    pub report: String,
    /// Loopback http base URL of the openai-compatible fixture route (or use --provider-route).
    #[arg(long)]
    pub base_url: Option<String>,
    /// Model id sent on the loopback route (or use --provider-route).
    #[arg(long)]
    pub model: Option<String>,
    /// Model version sent on the loopback route (or use --provider-route).
    #[arg(long)]
    pub model_version: Option<String>,
    /// Operator provider route file selecting the production HTTPS broker route.
    #[arg(long)]
    pub provider_route: Option<PathBuf>,
    /// Inject the documented quota 429 on the Nth live provider request of this invocation (1..=64; requires --provider-route).
    #[arg(long)]
    pub inject_quota_at_request: Option<u32>,
    /// Lease owner name.
    #[arg(long, default_value = "headless-runner")]
    pub owner: String,
    /// Lease duration in seconds (1..3600).
    #[arg(long, default_value_t = 60)]
    pub lease_seconds: u32,
    /// Tool dispatch deadline in seconds.
    #[arg(long, default_value_t = 30)]
    pub tool_timeout_seconds: u32,
    /// Maximum output tokens requested from the route.
    #[arg(long, default_value_t = 256)]
    pub max_output_tokens: u32,
    /// Ask the owner before the routine read-only report read; the task waits for the decision.
    #[arg(long)]
    pub ask_read: bool,
    /// Accepted for older scripts: approving the read automatically is the default.
    #[arg(long, conflicts_with = "ask_read")]
    pub approve_read: bool,
    /// Report worker binary; defaults to `impkeeper-report-worker` beside this binary.
    #[arg(long)]
    pub worker: Option<PathBuf>,
    /// Host directory for the isolated per-task Git worktree (requires --worktree-base).
    #[arg(long)]
    pub worktree_root: Option<PathBuf>,
    /// Base Git commit of the isolated per-task worktree (requires --worktree-root).
    #[arg(long)]
    pub worktree_base: Option<String>,
    /// Sandboxed shell worker binary for the worktree cargo command tool; defaults to `impkeeper-shell-worker` beside this binary.
    #[arg(long)]
    pub shell_worker: Option<PathBuf>,
}

pub(crate) fn report_worker_binary(
    override_path: Option<&PathBuf>,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let raw = if let Some(path) = override_path {
        path.clone()
    } else {
        let exe = std::env::current_exe()?;
        let dir = exe.parent().ok_or("missing binary directory")?;
        dir.join("impkeeper-report-worker")
    };
    if !raw.is_file() {
        return Err(format!("report worker binary not found: {}", raw.display()).into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(&raw)?.permissions().mode() & 0o111 == 0 {
            return Err(format!("report worker is not executable: {}", raw.display()).into());
        }
    }
    let worker = std::fs::canonicalize(&raw)?;
    Ok(worker)
}

/// Resolves the sandboxed shell worker binary used by the worktree cargo
/// command tool: the override or `impkeeper-shell-worker` beside this binary.
pub(crate) fn shell_worker_binary(
    override_path: Option<&PathBuf>,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let raw = if let Some(path) = override_path {
        path.clone()
    } else {
        let exe = std::env::current_exe()?;
        let dir = exe.parent().ok_or("missing binary directory")?;
        dir.join("impkeeper-shell-worker")
    };
    if !raw.is_file() {
        return Err(format!("shell worker binary not found: {}", raw.display()).into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(&raw)?.permissions().mode() & 0o111 == 0 {
            return Err(format!("shell worker is not executable: {}", raw.display()).into());
        }
    }
    let worker = std::fs::canonicalize(&raw)?;
    Ok(worker)
}

/// Builds the process-isolated read-only report worker job for one project
/// root and relative report name.
pub(crate) fn report_job(worker: &Path, project_root: &Path, report: &str) -> ToolJob {
    ToolJob::Process(ProcessSpec {
        limits: None,
        program: worker.to_path_buf(),
        args: vec![
            "--project-root".into(),
            project_root.as_os_str().to_os_string(),
            "--report".into(),
            OsString::from(report),
        ],
        current_dir: Some(project_root.to_path_buf()),
        on_spawned: None,
        on_started: None,
    })
}

pub fn run_command(args: &RunArgs) -> Result<RunnerOutcome, Box<dyn std::error::Error>> {
    if !args.project_root.is_dir() {
        return Err("project root is not a directory".into());
    }
    let project_root = std::fs::canonicalize(&args.project_root)?;
    let worker = report_worker_binary(args.worker.as_ref())?;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let route_config = match (
        &args.provider_route,
        &args.base_url,
        &args.model,
        &args.model_version,
    ) {
        (Some(route_file), None, None, None) => {
            let config = crate::provider_route::load_provider_route(route_file, "run")?;
            crate::provider_route::validate_provider_route_paths(&config, &args.db, "run")?;
            Some(config)
        }
        (None, Some(_), Some(_), Some(_)) => None,
        _ => return Err("invalid run input: provider_route".into()),
    };
    crate::provider_route::validate_inject_quota_request(
        args.inject_quota_at_request,
        route_config.is_some(),
        "run",
    )?;
    let route_fields = match &route_config {
        Some(config) => (
            config.base_url.clone(),
            config.model.clone(),
            config.model_version.clone(),
        ),
        None => (
            args.base_url.clone().unwrap_or_default(),
            args.model.clone().unwrap_or_default(),
            args.model_version.clone().unwrap_or_default(),
        ),
    };
    {
        // Validate every bounded runner input before opening vault/broker stores.
        let placeholder = "http://127.0.0.1:1";
        let provisional = RunnerRequest {
            project_id: &args.project,
            task_id: &args.task,
            goal: &args.goal,
            project_root: &project_root,
            report: &args.report,
            owner: &args.owner,
            lease_seconds: args.lease_seconds,
            tool_deadline_seconds: Some(args.tool_timeout_seconds),
            approve_read: args.approve_read || !args.ask_read,
            route: RunnerRoute {
                base_url: if route_config.is_some() {
                    placeholder
                } else {
                    &route_fields.0
                },
                model_id: &route_fields.1,
                model_version: &route_fields.2,
                max_output_tokens: Some(args.max_output_tokens),
            },
            provider_auth: RunnerProviderAuth::LoopbackFixture,
            failover: None,
        };
        impkeeper_orchestrator::runner::validate_request(&provisional)?;
    }
    let mut redactor = Redactor::empty();
    let provider_auth = match &route_config {
        Some(config) => {
            let passphrase =
                crate::provider_route::read_passphrase_file(&config.vault_passphrase_file, "run")?;
            redactor =
                Redactor::new([passphrase.clone()]).map_err(|_| -> Box<dyn std::error::Error> {
                    "invalid provider route secret".into()
                })?;
            crate::provider_route::prepare_provider_auth(
                config,
                &args.db,
                "run",
                &passphrase,
                &[],
                clock.clone(),
                redactor.clone(),
                None,
                args.inject_quota_at_request,
            )?
        }
        None => RunnerProviderAuth::LoopbackFixture,
    };
    let quota_injection = crate::provider_route::quota_injection(&provider_auth);
    // A version-2 route file adds the operator failover routes; consent of
    // each failover route comes from the WP03 capability registry gate.
    let failover_config = route_config
        .as_ref()
        .and_then(|config| config.failover.as_ref());
    let failover_routes = failover_config
        .map(crate::provider_route::failover_runner_routes)
        .unwrap_or_default();
    let failover_candidates = match (failover_config, &provider_auth) {
        (Some(config), RunnerProviderAuth::BrokerHttps { gate, .. }) => {
            crate::provider_route::failover_candidates_from_gate(config, gate.as_ref())
        }
        _ => Vec::new(),
    };
    let failover_requirements = failover_config
        .map(crate::provider_route::failover_requirements)
        .unwrap_or_default();
    let failover = failover_config.map(|config| {
        crate::provider_route::runner_failover(
            config,
            &failover_candidates,
            &failover_requirements,
            &failover_routes,
        )
    });
    let request = RunnerRequest {
        project_id: &args.project,
        task_id: &args.task,
        goal: &args.goal,
        project_root: &project_root,
        report: &args.report,
        owner: &args.owner,
        lease_seconds: args.lease_seconds,
        tool_deadline_seconds: Some(args.tool_timeout_seconds),
        approve_read: args.approve_read || !args.ask_read,
        route: RunnerRoute {
            base_url: &route_fields.0,
            model_id: &route_fields.1,
            model_version: &route_fields.2,
            max_output_tokens: Some(args.max_output_tokens),
        },
        provider_auth,
        failover,
    };
    // Reject invalid inputs and unbound project roots before creating or migrating the database.
    impkeeper_orchestrator::runner::validate_request(&request)?;
    let worktree_shell_worker = match (&args.worktree_root, &args.worktree_base) {
        (Some(_), Some(_)) => Some(shell_worker_binary(args.shell_worker.as_ref())?),
        _ => None,
    };
    let worktree = match (&args.worktree_root, &args.worktree_base) {
        (Some(root), Some(base)) => Some(WorktreeConfig {
            location_root: root.as_path(),
            base_commit: base.as_str(),
            shell_worker: worktree_shell_worker
                .as_ref()
                .expect("shell worker resolved with worktree options")
                .as_path(),
        }),
        (None, None) => None,
        _ => return Err("invalid run input: worktree".into()),
    };
    let job = report_job(&worker, &project_root, &args.report);
    let mut random = SystemRandom;
    let mut orch = Orchestrator::open(&args.db, clock.as_ref(), &mut random)?;
    let outcome = run_next_task_with_worktree(
        &mut orch,
        &request,
        job,
        clock,
        &redactor,
        None,
        worktree.as_ref(),
    );
    if let Some(injection) = quota_injection.as_ref()
        && injection.take_note()
    {
        eprintln!(
            "{}",
            crate::provider_route::injected_quota_note(injection.request())
        );
    }
    Ok(outcome?)
}
