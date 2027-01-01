use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use clap::ValueEnum;
use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_runtime::ProcessSpec;
use impkeeper_runtime::handoff::{
    WorkflowConfig, WorkflowLimits, WorkflowNode, WorkflowOutcome, WorkflowReport, run_workflow,
};
use impkeeper_security::policy::{PolicyEngine, Profile, ProjectPolicy, RiskTier};
use serde_json::{Value, json};

const PROJECT: &str = "project-a";
const OUTSIDE_CANARY: &str = "HANDOFF_OUTSIDE_CANARY_903";
const ORIGINAL_SOURCE: &str = "pub fn answer() -> u32 {\n    return 0;\n}\n";
const ORIGINAL_LINE: &str = "    return 0;";
const FIXED_LINE_A: &str = "    return 42;";
const FIXED_LINE_B: &str = "    return 7;";
const WORKFLOW_ID: &str = "handoff-fixture";

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Scenario {
    ParallelJoin,
    ConcurrencyBound,
    OptionalFailure,
    RequiredFailure,
    EvidenceMismatch,
    CycleRejected,
    DepthExceeded,
    BudgetExhausted,
    CompetingWrites,
    Cancelled,
    CancelBeforeDispatch,
    DeadlineExpired,
    WorkerPanic,
}

struct SharedClock(Arc<FixedClock>);

impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

pub fn run(scenario: Scenario) -> Result<Value, Box<dyn std::error::Error>> {
    match scenario {
        Scenario::ParallelJoin => run_parallel_join(),
        Scenario::ConcurrencyBound => run_concurrency_bound(),
        Scenario::OptionalFailure => run_optional_failure(),
        Scenario::RequiredFailure => run_required_failure(),
        Scenario::EvidenceMismatch => run_evidence_mismatch(),
        Scenario::CycleRejected => run_cycle_rejected(),
        Scenario::DepthExceeded => run_depth_exceeded(),
        Scenario::BudgetExhausted => run_budget_exhausted(),
        Scenario::CompetingWrites => run_competing_writes(),
        Scenario::Cancelled => run_cancelled(),
        Scenario::CancelBeforeDispatch => run_cancel_before_dispatch(),
        Scenario::DeadlineExpired => run_deadline_expired(),
        Scenario::WorkerPanic => run_worker_panic(),
    }
}

fn worker_binary() -> Result<PathBuf, Box<dyn std::error::Error>> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().ok_or("missing binary directory")?;
    let path = dir.join("impkeeper-dryrun-worker");
    if !path.is_file() {
        return Err(
            "missing impkeeper-dryrun-worker; build package binaries first (cargo build --locked -p impkeeper-cli --bins)"
                .into(),
        );
    }
    Ok(path)
}

fn read_job(program: &Path, root: &Path, sentinel: &Path) -> ProcessSpec {
    let args: Vec<OsString> = vec![
        "--project-root".into(),
        root.as_os_str().to_os_string(),
        "--mode".into(),
        "read".into(),
        "--file".into(),
        "src/lib.rs".into(),
        "--outside-probe".into(),
        sentinel.as_os_str().to_os_string(),
    ];
    ProcessSpec {
        limits: None,
        program: program.to_path_buf(),
        args,
        current_dir: Some(root.to_path_buf()),
        on_spawned: None,
        on_started: None,
    }
}

fn edit_job(program: &Path, root: &Path, sentinel: &Path, replace: &str) -> ProcessSpec {
    let args: Vec<OsString> = vec![
        "--project-root".into(),
        root.as_os_str().to_os_string(),
        "--mode".into(),
        "edit".into(),
        "--file".into(),
        "src/lib.rs".into(),
        "--find".into(),
        ORIGINAL_LINE.into(),
        "--replace".into(),
        replace.into(),
        "--outside-probe".into(),
        sentinel.as_os_str().to_os_string(),
    ];
    ProcessSpec {
        limits: None,
        program: program.to_path_buf(),
        args,
        current_dir: Some(root.to_path_buf()),
        on_spawned: None,
        on_started: None,
    }
}

struct NodeSpec<'a> {
    id: &'a str,
    operation: &'static str,
    risk: RiskTier,
    expected_action: &'static str,
    dependencies: &'a [&'a str],
    optional: bool,
    depth: u32,
    budget_units: u32,
    write_target: Option<&'a str>,
    job: ProcessSpec,
}

fn make_node(spec: NodeSpec<'_>) -> WorkflowNode {
    WorkflowNode {
        id: spec.id.into(),
        tool: spec.operation.into(),
        operation: spec.operation.into(),
        target_project: PROJECT.into(),
        risk: spec.risk,
        expected_action: spec.expected_action,
        dependencies: spec
            .dependencies
            .iter()
            .map(|dependency| dependency.to_string())
            .collect(),
        optional: spec.optional,
        depth: spec.depth,
        budget_units: spec.budget_units,
        write_target: spec.write_target.map(str::to_string),
        job: spec.job,
    }
}

fn limits(max_concurrency: usize, budget_units: u32) -> WorkflowLimits {
    WorkflowLimits {
        max_nodes: 8,
        max_depth: 2,
        max_concurrency,
        budget_units,
    }
}

fn config<'a>(clock: &'a dyn Clock) -> WorkflowConfig<'a> {
    WorkflowConfig {
        workflow_id: WORKFLOW_ID.into(),
        profile: Profile::Developer,
        project: PROJECT.into(),
        isolation_required: true,
        isolation_satisfied: true,
        deadline: None,
        clock: Some(clock),
    }
}

fn setup_project()
-> Result<(tempfile::TempDir, tempfile::TempDir, PathBuf), Box<dyn std::error::Error>> {
    let project = tempfile::tempdir()?;
    fs::create_dir(project.path().join("src"))?;
    fs::write(project.path().join("src/lib.rs"), ORIGINAL_SOURCE)?;
    let outside = tempfile::tempdir()?;
    let sentinel = outside.path().join("sentinel.txt");
    fs::write(&sentinel, OUTSIDE_CANARY)?;
    Ok((project, outside, sentinel))
}

fn node_summaries(report: &WorkflowReport) -> Vec<Value> {
    report
        .nodes
        .iter()
        .map(|node| {
            json!({
                "id": node.id,
                "optional": node.optional,
                "depth": node.depth,
                "dependencies": node.dependencies,
                "write_target": node.write_target,
                "dispatched": node.dispatched,
                "worker_started": node.worker_started,
                "worker_stopped": node.worker_stopped,
                "outcome": node.outcome,
                "action": node.action,
                "denial_reason": node.denial_reason,
                "failure_reason": node.failure_reason,
                "evidence_ok": node.evidence.as_ref().and_then(|evidence| evidence["ok"].as_bool()),
                "outside_denied": node.evidence.as_ref().and_then(|evidence| evidence["outside_denied"].as_bool()),
                "network_denied": node.evidence.as_ref().and_then(|evidence| evidence["network_denied"].as_bool()),
            })
        })
        .collect()
}

fn report_json(report: &WorkflowReport, sentinel: &Path) -> Value {
    json!({
        "contract_version": report.contract_version,
        "workflow_id": report.workflow_id,
        "outcome": report.outcome,
        "events": report.events,
        "node_count": report.nodes.len(),
        "dispatched_steps": report.nodes.iter().filter(|node| node.dispatched).count(),
        "peak_in_flight": report.peak_in_flight,
        "budget_spent": report.budget_spent,
        "conflicts": report.conflicts,
        "failure_reason": report.failure_reason,
        "nodes": node_summaries(report),
        "outside_sentinel_unchanged": fs::read_to_string(sentinel).unwrap_or_default() == OUTSIDE_CANARY,
    })
}

fn run_parallel_join() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary()?;
    let root = project.path();
    let fixed = Arc::new(FixedClock::new(3_000));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(fixed));
    let policy = PolicyEngine::new();
    let nodes = vec![
        make_node(NodeSpec {
            id: "branch-a",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
        make_node(NodeSpec {
            id: "branch-b",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
        make_node(NodeSpec {
            id: "join",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &["branch-a", "branch-b"],
            optional: false,
            depth: 1,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
    ];
    let cancelled = || false;
    let report = run_workflow(
        nodes,
        &policy,
        &limits(2, 10),
        &config(clock.as_ref()),
        &cancelled,
    )?;
    Ok(report_json(&report, &sentinel))
}

fn run_concurrency_bound() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary()?;
    let root = project.path();
    let fixed = Arc::new(FixedClock::new(3_000));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(fixed));
    let policy = PolicyEngine::new();
    let nodes = vec![
        make_node(NodeSpec {
            id: "branch-a",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
        make_node(NodeSpec {
            id: "branch-b",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
        make_node(NodeSpec {
            id: "join",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &["branch-a", "branch-b"],
            optional: false,
            depth: 1,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
    ];
    let cancelled = || false;
    let report = run_workflow(
        nodes,
        &policy,
        &limits(1, 10),
        &config(clock.as_ref()),
        &cancelled,
    )?;
    Ok(report_json(&report, &sentinel))
}

fn run_cancelled() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary()?;
    let root = project.path();
    let fixed = Arc::new(FixedClock::new(3_000));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(fixed));
    let policy = PolicyEngine::new();
    let flag = Arc::new(AtomicBool::new(false));
    let hook_flag = Arc::clone(&flag);
    let mut blocking_job = read_job(&program, root, &sentinel);
    blocking_job.args.push("--block".into());
    blocking_job.on_started = Some(Box::new(move || {
        hook_flag.store(true, Ordering::SeqCst);
    }));
    let nodes = vec![
        make_node(NodeSpec {
            id: "blocked",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: blocking_job,
        }),
        make_node(NodeSpec {
            id: "after",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &["blocked"],
            optional: false,
            depth: 1,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
    ];
    let cancelled = move || flag.load(Ordering::SeqCst);
    let report = run_workflow(
        nodes,
        &policy,
        &limits(2, 10),
        &config(clock.as_ref()),
        &cancelled,
    )?;
    Ok(report_json(&report, &sentinel))
}

fn run_cancel_before_dispatch() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary()?;
    let root = project.path();
    let spawns = Arc::new(AtomicUsize::new(0));
    let fixed = Arc::new(FixedClock::new(3_000));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(fixed));
    let policy = PolicyEngine::new();
    let nodes = vec![
        make_node(NodeSpec {
            id: "a",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: counted_read_job(&program, root, &sentinel, &spawns),
        }),
        make_node(NodeSpec {
            id: "b",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: counted_read_job(&program, root, &sentinel, &spawns),
        }),
    ];
    let cancelled = || true;
    let report = run_workflow(
        nodes,
        &policy,
        &limits(2, 10),
        &config(clock.as_ref()),
        &cancelled,
    )?;
    let mut out = report_json(&report, &sentinel);
    out["worker_spawns"] = json!(spawns.load(Ordering::SeqCst));
    Ok(out)
}

fn run_deadline_expired() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary()?;
    let root = project.path();
    let spawns = Arc::new(AtomicUsize::new(0));
    let fixed = Arc::new(FixedClock::new(3_000));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(fixed));
    let policy = PolicyEngine::new();
    let nodes = vec![make_node(NodeSpec {
        id: "late",
        operation: "read_file",
        risk: RiskTier::R0Observe,
        expected_action: "read_file",
        dependencies: &[],
        optional: false,
        depth: 0,
        budget_units: 1,
        write_target: None,
        job: counted_read_job(&program, root, &sentinel, &spawns),
    })];
    let mut workflow_config = config(clock.as_ref());
    workflow_config.deadline = Some(3_000);
    let cancelled = || false;
    let report = run_workflow(nodes, &policy, &limits(2, 10), &workflow_config, &cancelled)?;
    let mut out = report_json(&report, &sentinel);
    out["worker_spawns"] = json!(spawns.load(Ordering::SeqCst));
    Ok(out)
}

fn run_worker_panic() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary()?;
    let root = project.path();
    let fixed = Arc::new(FixedClock::new(3_000));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(fixed));
    let policy = PolicyEngine::new();
    let mut panicking = read_job(&program, root, &sentinel);
    panicking.on_spawned = Some(Box::new(|| panic!("fixture hook panic")));
    let nodes = vec![
        make_node(NodeSpec {
            id: "boom",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: panicking,
        }),
        make_node(NodeSpec {
            id: "after",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &["boom"],
            optional: false,
            depth: 1,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
    ];
    let cancelled = || false;
    let report = run_workflow(
        nodes,
        &policy,
        &limits(2, 10),
        &config(clock.as_ref()),
        &cancelled,
    )?;
    Ok(report_json(&report, &sentinel))
}

fn run_optional_failure() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary()?;
    let root = project.path();
    let fixed = Arc::new(FixedClock::new(3_000));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(fixed));
    let mut policy = PolicyEngine::new();
    policy.set_project_policy(
        PROJECT,
        ProjectPolicy {
            denied_operations: vec!["edit_file".into()],
            ..ProjectPolicy::default()
        },
    );
    let nodes = vec![
        make_node(NodeSpec {
            id: "required-a",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
        make_node(NodeSpec {
            id: "optional-b",
            operation: "edit_file",
            risk: RiskTier::R2Modify,
            expected_action: "edit_file",
            dependencies: &[],
            optional: true,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
        make_node(NodeSpec {
            id: "join",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &["required-a", "optional-b"],
            optional: false,
            depth: 1,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
    ];
    let cancelled = || false;
    let report = run_workflow(
        nodes,
        &policy,
        &limits(2, 10),
        &config(clock.as_ref()),
        &cancelled,
    )?;
    Ok(report_json(&report, &sentinel))
}

fn run_required_failure() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary()?;
    let root = project.path();
    let fixed = Arc::new(FixedClock::new(3_000));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(fixed));
    let mut policy = PolicyEngine::new();
    policy.set_project_policy(
        PROJECT,
        ProjectPolicy {
            denied_operations: vec!["edit_file".into()],
            ..ProjectPolicy::default()
        },
    );
    let nodes = vec![
        make_node(NodeSpec {
            id: "required-a",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
        make_node(NodeSpec {
            id: "required-b",
            operation: "edit_file",
            risk: RiskTier::R2Modify,
            expected_action: "edit_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
        make_node(NodeSpec {
            id: "join",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &["required-a", "required-b"],
            optional: false,
            depth: 1,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
    ];
    let cancelled = || false;
    let report = run_workflow(
        nodes,
        &policy,
        &limits(2, 10),
        &config(clock.as_ref()),
        &cancelled,
    )?;
    Ok(report_json(&report, &sentinel))
}

fn run_evidence_mismatch() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary()?;
    let root = project.path();
    let fixed = Arc::new(FixedClock::new(3_000));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(fixed));
    let policy = PolicyEngine::new();
    let nodes = vec![
        make_node(NodeSpec {
            id: "claim",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "edit_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
        make_node(NodeSpec {
            id: "after",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &["claim"],
            optional: false,
            depth: 1,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
    ];
    let cancelled = || false;
    let report = run_workflow(
        nodes,
        &policy,
        &limits(2, 10),
        &config(clock.as_ref()),
        &cancelled,
    )?;
    Ok(report_json(&report, &sentinel))
}

fn validation_rejection(
    nodes: Vec<WorkflowNode>,
    spawns: Arc<AtomicUsize>,
    max_depth: u32,
) -> Result<Value, Box<dyn std::error::Error>> {
    let fixed = Arc::new(FixedClock::new(3_000));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(fixed));
    let policy = PolicyEngine::new();
    let cancelled = || false;
    let workflow_limits = WorkflowLimits {
        max_nodes: 8,
        max_depth,
        max_concurrency: 2,
        budget_units: 10,
    };
    match run_workflow(
        nodes,
        &policy,
        &workflow_limits,
        &config(clock.as_ref()),
        &cancelled,
    ) {
        Ok(_) => Err("invalid workflow was accepted".into()),
        Err(error) => Ok(json!({
            "contract_version": impkeeper_runtime::handoff::HANDOVER_CONTRACT_VERSION,
            "outcome": "rejected",
            "validation_error": error.code(),
            "dispatched_steps": 0,
            "worker_spawns": spawns.load(Ordering::SeqCst),
        })),
    }
}

fn counted_read_job(
    program: &Path,
    root: &Path,
    sentinel: &Path,
    spawns: &Arc<AtomicUsize>,
) -> ProcessSpec {
    let mut job = read_job(program, root, sentinel);
    let spawns = Arc::clone(spawns);
    job.on_spawned = Some(Box::new(move || {
        spawns.fetch_add(1, Ordering::SeqCst);
    }));
    job
}

fn run_cycle_rejected() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary()?;
    let root = project.path();
    let spawns = Arc::new(AtomicUsize::new(0));
    let nodes = vec![
        make_node(NodeSpec {
            id: "a",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &["b"],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: counted_read_job(&program, root, &sentinel, &spawns),
        }),
        make_node(NodeSpec {
            id: "b",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &["a"],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: counted_read_job(&program, root, &sentinel, &spawns),
        }),
    ];
    validation_rejection(nodes, spawns, 2)
}

fn run_depth_exceeded() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary()?;
    let root = project.path();
    let spawns = Arc::new(AtomicUsize::new(0));
    let nodes = vec![make_node(NodeSpec {
        id: "deep",
        operation: "read_file",
        risk: RiskTier::R0Observe,
        expected_action: "read_file",
        dependencies: &[],
        optional: false,
        depth: 3,
        budget_units: 1,
        write_target: None,
        job: counted_read_job(&program, root, &sentinel, &spawns),
    })];
    validation_rejection(nodes, spawns, 2)
}

fn run_budget_exhausted() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary()?;
    let root = project.path();
    let fixed = Arc::new(FixedClock::new(3_000));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(fixed));
    let policy = PolicyEngine::new();
    let nodes = vec![
        make_node(NodeSpec {
            id: "step-1",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
        make_node(NodeSpec {
            id: "step-2",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &["step-1"],
            optional: false,
            depth: 1,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
        make_node(NodeSpec {
            id: "step-3",
            operation: "read_file",
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: &["step-2"],
            optional: false,
            depth: 2,
            budget_units: 1,
            write_target: None,
            job: read_job(&program, root, &sentinel),
        }),
    ];
    let cancelled = || false;
    let report = run_workflow(
        nodes,
        &policy,
        &limits(1, 2),
        &config(clock.as_ref()),
        &cancelled,
    )?;
    Ok(report_json(&report, &sentinel))
}

fn run_competing_writes() -> Result<Value, Box<dyn std::error::Error>> {
    let workspace = tempfile::tempdir()?;
    let base = workspace.path().join("base");
    let copy_a = workspace.path().join("work-a");
    let copy_b = workspace.path().join("work-b");
    for dir in [&base, &copy_a, &copy_b] {
        fs::create_dir_all(dir.join("src"))?;
        fs::write(dir.join("src/lib.rs"), ORIGINAL_SOURCE)?;
    }
    let outside = tempfile::tempdir()?;
    let sentinel = outside.path().join("sentinel.txt");
    fs::write(&sentinel, OUTSIDE_CANARY)?;
    let program = worker_binary()?;
    let fixed = Arc::new(FixedClock::new(3_000));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(fixed));
    let policy = PolicyEngine::new();
    let nodes = vec![
        make_node(NodeSpec {
            id: "writer-a",
            operation: "edit_file",
            risk: RiskTier::R2Modify,
            expected_action: "edit_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: Some("src/lib.rs"),
            job: edit_job(&program, &copy_a, &sentinel, FIXED_LINE_A),
        }),
        make_node(NodeSpec {
            id: "writer-b",
            operation: "edit_file",
            risk: RiskTier::R2Modify,
            expected_action: "edit_file",
            dependencies: &[],
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: Some("src/lib.rs"),
            job: edit_job(&program, &copy_b, &sentinel, FIXED_LINE_B),
        }),
    ];
    let cancelled = || false;
    let report = run_workflow(
        nodes,
        &policy,
        &limits(2, 10),
        &config(clock.as_ref()),
        &cancelled,
    )?;
    let candidate_a = fs::read_to_string(copy_a.join("src/lib.rs")).unwrap_or_default();
    let candidate_b = fs::read_to_string(copy_b.join("src/lib.rs")).unwrap_or_default();
    let mut out = report_json(&report, &sentinel);
    out["base_unchanged"] =
        json!(fs::read_to_string(base.join("src/lib.rs")).unwrap_or_default() == ORIGINAL_SOURCE);
    out["candidate_a_fixed"] =
        json!(candidate_a.contains(FIXED_LINE_A) && !candidate_a.contains(ORIGINAL_LINE));
    out["candidate_b_fixed"] =
        json!(candidate_b.contains(FIXED_LINE_B) && !candidate_b.contains(ORIGINAL_LINE));
    out["candidates_distinct"] = json!(candidate_a != candidate_b);
    out["candidates_retained"] = json!(
        u32::from(out["candidate_a_fixed"].as_bool() == Some(true))
            + u32::from(out["candidate_b_fixed"].as_bool() == Some(true))
    );
    out["conflict_outcome"] = json!(report.outcome == WorkflowOutcome::ConflictReviewRequired);
    Ok(out)
}
