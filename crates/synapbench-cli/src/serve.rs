use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::Args;
use synapbench_core::clock::{Clock, SystemClock};
use synapbench_core::ids::SystemRandom;
use synapbench_core::redaction::Redactor;
use synapbench_orchestrator::Orchestrator;
use synapbench_orchestrator::runner::RunnerRoute;
use synapbench_orchestrator::service::{
    ServeRequest, ServeSeed, ServeTick, serve_loop, validate_serve_request,
};

use crate::run::{report_job, report_worker_binary};

/// Long-running single-project worker loop over the durable queue on an
/// explicit loopback openai-compatible provider route.
#[derive(Debug, Args)]
pub struct ServeArgs {
    /// SQLite database path (opened and migrated).
    #[arg(long)]
    pub db: PathBuf,
    /// Project that owns the tasks.
    #[arg(long)]
    pub project: String,
    /// Project root holding the bound test report.
    #[arg(long)]
    pub project_root: PathBuf,
    /// Relative report name inside the project root.
    #[arg(long)]
    pub report: String,
    /// Loopback http base URL of the openai-compatible fixture route.
    #[arg(long)]
    pub base_url: String,
    /// Model id sent on the loopback route.
    #[arg(long)]
    pub model: String,
    /// Model version sent on the loopback route.
    #[arg(long)]
    pub model_version: String,
    /// Lease owner name.
    #[arg(long, default_value = "headless-serve")]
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
    /// Owner approval for the exact one-time read scope; without it the task waits.
    #[arg(long)]
    pub approve_read: bool,
    /// Report worker binary; defaults to `synapbench-report-worker` beside this binary.
    #[arg(long)]
    pub worker: Option<PathBuf>,
    /// Seed task id submitted once when the queue has no candidate (requires --goal).
    #[arg(long)]
    pub task: Option<String>,
    /// Seed task goal submitted with --task (requires --task).
    #[arg(long)]
    pub goal: Option<String>,
    /// Poll interval in milliseconds between idle or busy ticks (0..=60000).
    #[arg(long, default_value_t = 1000)]
    pub poll_millis: u64,
    /// Stop after this many ticks (0 is refused); absent runs until the stop file or a fail-closed stop.
    #[arg(long)]
    pub max_ticks: Option<u32>,
    /// Graceful stop request file; the loop stops before the next tick when it exists.
    #[arg(long)]
    pub stop_file: Option<PathBuf>,
}

pub fn serve_command(args: &ServeArgs) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let seed = match (&args.task, &args.goal) {
        (None, None) => None,
        (Some(task_id), Some(goal)) => Some(ServeSeed { task_id, goal }),
        _ => return Err("seed: --task and --goal must be given together".into()),
    };
    if !args.project_root.is_dir() {
        return Err("project root is not a directory".into());
    }
    let project_root = std::fs::canonicalize(&args.project_root)?;
    let worker = report_worker_binary(args.worker.as_ref())?;
    let request = ServeRequest {
        project_id: &args.project,
        project_root: &project_root,
        report: &args.report,
        owner: &args.owner,
        lease_seconds: args.lease_seconds,
        tool_deadline_seconds: Some(args.tool_timeout_seconds),
        approve_read: args.approve_read,
        route: RunnerRoute {
            base_url: &args.base_url,
            model_id: &args.model,
            model_version: &args.model_version,
            max_output_tokens: Some(args.max_output_tokens),
        },
        seed,
        poll_interval_millis: args.poll_millis,
        max_ticks: args.max_ticks,
        stop_file: args.stop_file.as_deref(),
    };
    // Reject every invalid input and unbound project root before opening or migrating the database.
    validate_serve_request(&request).map_err(|err| -> Box<dyn std::error::Error> {
        format!("invalid service input: {}", err.label()).into()
    })?;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let redactor = Redactor::empty();
    let mut random = SystemRandom;
    let mut orch = Orchestrator::open(&args.db, clock.as_ref(), &mut random)?;
    let mut job_factory = || report_job(&worker, &project_root, &args.report);
    let sink_failed = std::cell::Cell::new(false);
    let mut on_tick = |current: &ServeTick| match serde_json::to_string(current) {
        Ok(line) => println!("{line}"),
        Err(_) => sink_failed.set(true),
    };
    let summary = serve_loop(
        &mut orch,
        &request,
        &mut job_factory,
        clock.clone(),
        &redactor,
        &mut on_tick,
    )
    .map_err(|err| -> Box<dyn std::error::Error> {
        format!("service loop failed: {}", err.label()).into()
    })?;
    if sink_failed.get() {
        return Err("tick serialization failed".into());
    }
    println!("{}", serde_json::to_string(&summary)?);
    Ok(match summary.stop_reason {
        "tick_limit" | "stop_requested" => ExitCode::SUCCESS,
        _ => ExitCode::from(1),
    })
}
