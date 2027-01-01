//! Worker CPU/address-space limits on the remaining supervised process paths
//! (shell, MCP stdio server, browser, dry-run, report and pool/workflow) with
//! the fixed `resource_limit_exceeded` refusal label and within-limit controls
//! (ADR 0226, beta B3 remainder).

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::redaction::Redactor;
use impkeeper_providers::contract::{Message, NormalizedEvent, ProviderRequest, Role};
use impkeeper_runtime::browser::{BrowserAction, BrowserConfig, BrowserStep, run_browser};
use impkeeper_runtime::dryrun::{DryRunConfig, DryRunOutcome, DryRunStep, run_dry_run};
use impkeeper_runtime::handoff::{
    NodeOutcome, WorkflowConfig, WorkflowLimits, WorkflowNode, run_workflow,
};
use impkeeper_runtime::mcp::{
    McpClient, McpClientSpec, McpError, McpServerIdentity, McpTransportSpec,
};
use impkeeper_runtime::pool::{PoolJob, PoolLimits, PoolOutcome, WorkerPool};
use impkeeper_runtime::shell::{SHELL_TOOL, ShellConfig, ShellOutcome, ShellStep, run_shell};
use impkeeper_runtime::{
    DispatchControls, RESOURCE_LIMIT_LABEL, ToolJob, WorkerLimits, run_report,
};
use impkeeper_security::approvals::ApprovalStore;
use impkeeper_security::browser::BrowserFixture;
use impkeeper_security::policy::{PolicyEngine, Profile, RiskTier};
use serde_json::json;

const PROJECT: &str = "project-a";
const SOURCE: &str = "pub fn answer() -> u32 {\n    return 42;\n}\n";
const REPORT: &[u8] = include_bytes!("../../../fixtures/mvp/project-a/reports/test-report.json");
const REPORT_SOURCE: &[u8] = include_bytes!("../../../fixtures/mvp/project-a/src/validation.rs");
const PAGE: &str = r#"{"host":"bank.test","title":"Bank","text":"Account overview"}"#;

/// Over-limit limits that still let the sandboxed fixture start and reach its
/// post-handshake allocation or CPU-burn control.
fn small_limits() -> WorkerLimits {
    WorkerLimits {
        address_space_mb: 128,
        cpu_seconds: 1,
        resident_memory_mb: 1024,
    }
}

/// Limits for the resident-memory controls: enough address space for the
/// sandboxed worker to start and touch its pages, a 64 MiB resident bound.
fn resident_limits() -> WorkerLimits {
    WorkerLimits {
        address_space_mb: 1024,
        cpu_seconds: 30,
        resident_memory_mb: 64,
    }
}

fn sandbox_paths() -> (tempfile::TempDir, tempfile::TempDir, PathBuf) {
    let project = tempfile::tempdir().expect("project dir");
    fs::create_dir_all(project.path().join("src")).expect("src");
    fs::create_dir_all(project.path().join("pages")).expect("pages");
    fs::write(project.path().join("src/lib.rs"), SOURCE).expect("source");
    fs::write(project.path().join("notes.txt"), "keep me").expect("notes");
    fs::write(project.path().join("pages/bank.json"), PAGE).expect("page");
    let outside = tempfile::tempdir().expect("outside dir");
    let sentinel = outside.path().join("sentinel.txt");
    fs::write(&sentinel, "OUTSIDE_CANARY").expect("sentinel");
    (project, outside, sentinel)
}

fn missing_test_project() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("report project");
    let root = dir.path().join(PROJECT);
    fs::create_dir_all(root.join("src")).expect("report src");
    fs::write(root.join("report.json"), REPORT).expect("report");
    fs::write(root.join("src/validation.rs"), REPORT_SOURCE).expect("report source");
    (dir, root)
}

fn shell_job(
    root: &Path,
    sentinel: &Path,
    extra: &[&str],
    limits: Option<WorkerLimits>,
) -> ShellStep {
    let mut args: Vec<OsString> = vec![
        "--project-root".into(),
        root.as_os_str().to_os_string(),
        "--command".into(),
        "fixture-tests".into(),
        "--outside-probe".into(),
        sentinel.as_os_str().to_os_string(),
    ];
    for arg in extra {
        args.push(OsString::from(arg));
    }
    ShellStep {
        operation: SHELL_TOOL.into(),
        target_project: PROJECT.into(),
        risk: RiskTier::R1Low,
        command: "fixture-tests".into(),
        args: Vec::new(),
        approval: None,
        job: impkeeper_runtime::ProcessSpec {
            program: PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-shell-worker")),
            args,
            current_dir: Some(root.to_path_buf()),
            limits,
            on_spawned: None,
            on_started: None,
        },
    }
}

fn run_shell_job(
    _root: &Path,
    _sentinel: &Path,
    step: ShellStep,
) -> impkeeper_runtime::shell::ShellReport {
    let fixed = FixedClock::new(3_000);
    let policy = PolicyEngine::new();
    let config = ShellConfig {
        profile: Profile::Developer,
        project: PROJECT.into(),
        isolation_required: true,
        isolation_satisfied: true,
        deadline: None,
        clock: Some(&fixed),
        approvals: None,
        pool: None,
    };
    run_shell(step, &policy, &config, &|| false)
}

fn dryrun_job(
    root: &Path,
    sentinel: &Path,
    extra: &[&str],
    limits: Option<WorkerLimits>,
) -> DryRunStep {
    let mut args: Vec<OsString> = vec![
        "--project-root".into(),
        root.as_os_str().to_os_string(),
        "--mode".into(),
        "read".into(),
        "--file".into(),
        "src/lib.rs".into(),
        "--outside-probe".into(),
        sentinel.as_os_str().to_os_string(),
    ];
    for arg in extra {
        args.push(OsString::from(arg));
    }
    DryRunStep {
        tool: "read_file".into(),
        operation: "read_file".into(),
        target_project: PROJECT.into(),
        risk: RiskTier::R0Observe,
        expected_action: "read_file",
        approval: None,
        job: impkeeper_runtime::ProcessSpec {
            program: PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-dryrun-worker")),
            args,
            current_dir: Some(root.to_path_buf()),
            limits,
            on_spawned: None,
            on_started: None,
        },
    }
}

fn run_dryrun_step(
    _root: &Path,
    _sentinel: &Path,
    step: DryRunStep,
) -> impkeeper_runtime::dryrun::DryRunReport {
    let fixed = FixedClock::new(3_000);
    let policy = PolicyEngine::new();
    let config = DryRunConfig {
        profile: Profile::Developer,
        project: PROJECT.into(),
        isolation_required: true,
        isolation_satisfied: true,
        deadline: None,
        clock: Some(&fixed),
        approvals: None,
    };
    run_dry_run(vec![step], &policy, &config, &|| false)
}

#[test]
fn shell_worker_over_limit_fails_closed_with_resource_label_and_control_succeeds() {
    let (project, _outside, sentinel) = sandbox_paths();
    let root = project.path();

    let control = run_shell_job(
        root,
        &sentinel,
        shell_job(root, &sentinel, &[], Some(small_limits())),
    );
    assert_eq!(
        control.outcome,
        ShellOutcome::Completed,
        "{:?}",
        control.denial_reason
    );
    assert!(control.evidence.is_some());
    assert_eq!(control.worker_started, Some(true));
    assert_eq!(control.worker_stopped, Some(true));

    let memory = run_shell_job(
        root,
        &sentinel,
        shell_job(
            root,
            &sentinel,
            &["--allocate-mb", "256"],
            Some(small_limits()),
        ),
    );
    assert_eq!(memory.outcome, ShellOutcome::Failed);
    assert_eq!(memory.denial_reason.as_deref(), Some(RESOURCE_LIMIT_LABEL));
    assert!(memory.evidence.is_none());
    assert_eq!(memory.worker_started, Some(true));
    assert_eq!(memory.worker_stopped, Some(true));

    let cpu = run_shell_job(
        root,
        &sentinel,
        shell_job(root, &sentinel, &["--burn"], Some(small_limits())),
    );
    assert_eq!(cpu.outcome, ShellOutcome::Failed);
    assert_eq!(cpu.denial_reason.as_deref(), Some(RESOURCE_LIMIT_LABEL));
    assert!(cpu.evidence.is_none());
    assert_eq!(cpu.worker_started, Some(true));
    assert_eq!(cpu.worker_stopped, Some(true));

    // Omitted and zero limits select the host defaults, never a zero kernel limit.
    for limits in [
        None,
        Some(WorkerLimits {
            address_space_mb: 0,
            cpu_seconds: 0,
            resident_memory_mb: 0,
        }),
    ] {
        let report = run_shell_job(root, &sentinel, shell_job(root, &sentinel, &[], limits));
        assert_eq!(
            report.outcome,
            ShellOutcome::Completed,
            "{:?}",
            report.denial_reason
        );
        assert!(report.evidence.is_some());
    }
}

#[test]
fn shell_worker_over_resident_limit_fails_closed_with_resource_label_and_control_succeeds() {
    let (project, _outside, sentinel) = sandbox_paths();
    let root = project.path();

    // Touched pages within the resident bound complete normally.
    let control = run_shell_job(
        root,
        &sentinel,
        shell_job(
            root,
            &sentinel,
            &["--resident-mb", "8"],
            Some(resident_limits()),
        ),
    );
    assert_eq!(
        control.outcome,
        ShellOutcome::Completed,
        "{:?}",
        control.denial_reason
    );
    assert!(control.evidence.is_some());
    assert_eq!(control.worker_started, Some(true));
    assert_eq!(control.worker_stopped, Some(true));

    // A declared zero resident field normalizes to the host default, never a
    // zero resident limit.
    let zero = run_shell_job(
        root,
        &sentinel,
        shell_job(
            root,
            &sentinel,
            &["--resident-mb", "8"],
            Some(WorkerLimits {
                address_space_mb: 1024,
                cpu_seconds: 30,
                resident_memory_mb: 0,
            }),
        ),
    );
    assert_eq!(
        zero.outcome,
        ShellOutcome::Completed,
        "{:?}",
        zero.denial_reason
    );
    assert!(zero.evidence.is_some());

    // Resident memory over the bound is killed and reaped before any payload.
    let resident = run_shell_job(
        root,
        &sentinel,
        shell_job(
            root,
            &sentinel,
            &["--resident-mb", "128", "--block"],
            Some(resident_limits()),
        ),
    );
    assert_eq!(resident.outcome, ShellOutcome::Failed);
    assert_eq!(
        resident.denial_reason.as_deref(),
        Some(RESOURCE_LIMIT_LABEL)
    );
    assert!(resident.evidence.is_none());
    assert_eq!(resident.worker_started, Some(true));
    assert_eq!(resident.worker_stopped, Some(true));
}

#[test]
fn browser_navigate_worker_over_limit_fails_closed_with_resource_label_and_control_succeeds() {
    let (project, _outside, sentinel) = sandbox_paths();
    let root = project.path();
    let fixed = Arc::new(FixedClock::new(3_000));
    let approvals = Arc::new(ApprovalStore::new(Box::new(FixedClock::new(3_000))));
    let downloads = tempfile::tempdir().expect("downloads");
    let browser = BrowserFixture::new(
        downloads.path().to_path_buf(),
        approvals.clone(),
        Redactor::empty(),
    )
    .expect("browser fixture");
    browser.create_profile(PROJECT);
    let policy = PolicyEngine::new();

    let run = |extra: &[&str], limits: WorkerLimits| {
        let mut args: Vec<OsString> = vec![
            "--mode".into(),
            "navigate".into(),
            "--host".into(),
            "bank.test".into(),
            "--page".into(),
            "pages/bank.json".into(),
            "--project-root".into(),
            root.as_os_str().to_os_string(),
            "--outside-probe".into(),
            sentinel.as_os_str().to_os_string(),
        ];
        for arg in extra {
            args.push(OsString::from(arg));
        }
        let plan = vec![BrowserStep {
            operation: "browser_navigate".into(),
            host: "bank.test".into(),
            risk: RiskTier::R0Observe,
            expected_action: "browser_navigate",
            approval: None,
            action: BrowserAction::Navigate {
                job: impkeeper_runtime::ProcessSpec {
                    program: PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-browser-worker")),
                    args,
                    current_dir: Some(root.to_path_buf()),
                    limits: Some(limits),
                    on_spawned: None,
                    on_started: None,
                },
            },
        }];
        let mut config = BrowserConfig {
            profile: Profile::Observer,
            project: PROJECT.into(),
            isolation_required: true,
            isolation_satisfied: true,
            deadline: None,
            clock: Some(fixed.as_ref()),
            approvals: Some(approvals.as_ref()),
            browser: &browser,
            credential: None,
        };
        run_browser(plan, &policy, &mut config, &|| false)
    };

    let control = run(&[], small_limits());
    assert_eq!(
        control.outcome,
        impkeeper_runtime::browser::BrowserOutcome::Completed,
        "{:?}",
        control.denial_reason
    );
    assert!(control.steps[0].evidence.is_some());

    let limited = run(&["--allocate-mb", "256"], small_limits());
    assert_eq!(
        limited.outcome,
        impkeeper_runtime::browser::BrowserOutcome::Failed
    );
    assert_eq!(limited.denial_reason.as_deref(), Some(RESOURCE_LIMIT_LABEL));
    assert_eq!(
        limited.steps[0].denial_reason.as_deref(),
        Some(RESOURCE_LIMIT_LABEL)
    );
    assert!(limited.steps[0].evidence.is_none());
    assert_eq!(limited.steps[0].worker_started, Some(true));
    assert_eq!(limited.steps[0].worker_stopped, Some(true));

    // Resident memory: touched pages over the resident bound are refused;
    // the same worker within the bound completes.
    let resident_control = run(&["--resident-mb", "8"], resident_limits());
    assert_eq!(
        resident_control.outcome,
        impkeeper_runtime::browser::BrowserOutcome::Completed,
        "{:?}",
        resident_control.denial_reason
    );
    assert!(resident_control.steps[0].evidence.is_some());

    let resident = run(&["--resident-mb", "128", "--block"], resident_limits());
    assert_eq!(
        resident.outcome,
        impkeeper_runtime::browser::BrowserOutcome::Failed
    );
    assert_eq!(
        resident.denial_reason.as_deref(),
        Some(RESOURCE_LIMIT_LABEL)
    );
    assert_eq!(
        resident.steps[0].denial_reason.as_deref(),
        Some(RESOURCE_LIMIT_LABEL)
    );
    assert!(resident.steps[0].evidence.is_none());
    assert_eq!(resident.steps[0].worker_started, Some(true));
    assert_eq!(resident.steps[0].worker_stopped, Some(true));
}

#[test]
fn dryrun_worker_over_limit_fails_closed_with_resource_label_and_control_succeeds() {
    let (project, _outside, sentinel) = sandbox_paths();
    let root = project.path();

    let control = run_dryrun_step(
        root,
        &sentinel,
        dryrun_job(root, &sentinel, &[], Some(small_limits())),
    );
    assert_eq!(
        control.outcome,
        DryRunOutcome::Completed,
        "{:?}",
        control.denial_reason
    );
    assert!(control.steps[0].evidence.is_some());

    let limited = run_dryrun_step(
        root,
        &sentinel,
        dryrun_job(
            root,
            &sentinel,
            &["--allocate-mb", "256"],
            Some(small_limits()),
        ),
    );
    assert_eq!(limited.outcome, DryRunOutcome::Failed);
    assert_eq!(limited.denial_reason.as_deref(), Some(RESOURCE_LIMIT_LABEL));
    assert_eq!(
        limited.steps[0].denial_reason.as_deref(),
        Some(RESOURCE_LIMIT_LABEL)
    );
    assert!(limited.steps[0].evidence.is_none());
    assert_eq!(limited.steps[0].worker_started, Some(true));
    assert_eq!(limited.steps[0].worker_stopped, Some(true));
}

#[test]
fn dryrun_worker_over_resident_limit_fails_closed_with_resource_label_and_control_succeeds() {
    let (project, _outside, sentinel) = sandbox_paths();
    let root = project.path();

    let control = run_dryrun_step(
        root,
        &sentinel,
        dryrun_job(
            root,
            &sentinel,
            &["--resident-mb", "8"],
            Some(resident_limits()),
        ),
    );
    assert_eq!(
        control.outcome,
        DryRunOutcome::Completed,
        "{:?}",
        control.denial_reason
    );
    assert!(control.steps[0].evidence.is_some());

    let limited = run_dryrun_step(
        root,
        &sentinel,
        dryrun_job(
            root,
            &sentinel,
            &["--resident-mb", "128", "--block"],
            Some(resident_limits()),
        ),
    );
    assert_eq!(limited.outcome, DryRunOutcome::Failed);
    assert_eq!(limited.denial_reason.as_deref(), Some(RESOURCE_LIMIT_LABEL));
    assert_eq!(
        limited.steps[0].denial_reason.as_deref(),
        Some(RESOURCE_LIMIT_LABEL)
    );
    assert!(limited.steps[0].evidence.is_none());
    assert_eq!(limited.steps[0].worker_started, Some(true));
    assert_eq!(limited.steps[0].worker_stopped, Some(true));
}

#[test]
fn pool_and_workflow_workers_over_limit_fail_closed_with_resource_label() {
    let (project, _outside, sentinel) = sandbox_paths();
    let root = project.path();
    let pool = WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 0,
    })
    .expect("pool");

    let control = pool.run(PoolJob::new(
        "file_read",
        dryrun_job(root, &sentinel, &[], Some(small_limits())).job,
        None,
        None,
    ));
    assert_eq!(control.outcome, PoolOutcome::Ready);

    let limited = pool.run(PoolJob::new(
        "file_read",
        dryrun_job(
            root,
            &sentinel,
            &["--allocate-mb", "256"],
            Some(small_limits()),
        )
        .job,
        None,
        None,
    ));
    assert_eq!(limited.outcome, PoolOutcome::ResourceLimitExceeded);
    assert!(limited.spawned);
    assert!(limited.worker_started);
    assert!(limited.worker_stopped);
    assert!(limited.bytes.is_none());
    let snapshot = pool.snapshot();
    assert_eq!(snapshot.resource_limit_exceeded, 1);
    assert_eq!(snapshot.completed, 1);
    assert!(
        snapshot
            .events()
            .contains(&"worker_resource_limit_exceeded")
    );

    let fixed = FixedClock::new(3_000);
    let policy = PolicyEngine::new();
    let workflow_run = |extra: &[&str]| {
        let node = WorkflowNode {
            id: "read".into(),
            tool: "read_file".into(),
            operation: "read_file".into(),
            target_project: PROJECT.into(),
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: Vec::new(),
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: dryrun_job(root, &sentinel, extra, Some(small_limits())).job,
        };
        let limits = WorkflowLimits {
            max_nodes: 4,
            max_depth: 2,
            max_concurrency: 1,
            budget_units: 4,
        };
        let config = WorkflowConfig {
            workflow_id: "resource-limit-fixture".into(),
            profile: Profile::Developer,
            project: PROJECT.into(),
            isolation_required: true,
            isolation_satisfied: true,
            deadline: None,
            clock: Some(&fixed),
        };
        run_workflow(vec![node], &policy, &limits, &config, &|| false).expect("workflow")
    };
    let ok = workflow_run(&[]);
    assert!(
        ok.nodes
            .iter()
            .all(|node| node.outcome == NodeOutcome::Completed)
    );
    let over = workflow_run(&["--allocate-mb", "256"]);
    assert_eq!(over.nodes[0].outcome, NodeOutcome::Failed);
    assert_eq!(
        over.nodes[0].failure_reason.as_deref(),
        Some(RESOURCE_LIMIT_LABEL)
    );
    assert!(over.nodes[0].worker_stopped.unwrap_or(false));
}

#[test]
fn pool_and_workflow_workers_over_resident_limit_fail_closed_with_resource_label() {
    let (project, _outside, sentinel) = sandbox_paths();
    let root = project.path();
    let pool = WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 0,
    })
    .expect("pool");

    let control = pool.run(PoolJob::new(
        "file_read",
        dryrun_job(
            root,
            &sentinel,
            &["--resident-mb", "8"],
            Some(resident_limits()),
        )
        .job,
        None,
        None,
    ));
    assert_eq!(control.outcome, PoolOutcome::Ready);

    let limited = pool.run(PoolJob::new(
        "file_read",
        dryrun_job(
            root,
            &sentinel,
            &["--resident-mb", "128", "--block"],
            Some(resident_limits()),
        )
        .job,
        None,
        None,
    ));
    assert_eq!(limited.outcome, PoolOutcome::ResourceLimitExceeded);
    assert!(limited.spawned);
    assert!(limited.worker_started);
    assert!(limited.worker_stopped);
    assert!(limited.bytes.is_none());
    let snapshot = pool.snapshot();
    assert_eq!(snapshot.resource_limit_exceeded, 1);
    assert_eq!(snapshot.completed, 1);
    assert!(
        snapshot
            .events()
            .contains(&"worker_resource_limit_exceeded")
    );

    let fixed = FixedClock::new(3_000);
    let policy = PolicyEngine::new();
    let workflow_run = |extra: &[&str]| {
        let node = WorkflowNode {
            id: "read".into(),
            tool: "read_file".into(),
            operation: "read_file".into(),
            target_project: PROJECT.into(),
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: Vec::new(),
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: dryrun_job(root, &sentinel, extra, Some(resident_limits())).job,
        };
        let limits = WorkflowLimits {
            max_nodes: 4,
            max_depth: 2,
            max_concurrency: 1,
            budget_units: 4,
        };
        let config = WorkflowConfig {
            workflow_id: "resident-limit-fixture".into(),
            profile: Profile::Developer,
            project: PROJECT.into(),
            isolation_required: true,
            isolation_satisfied: true,
            deadline: None,
            clock: Some(&fixed),
        };
        run_workflow(vec![node], &policy, &limits, &config, &|| false).expect("workflow")
    };
    let ok = workflow_run(&["--resident-mb", "8"]);
    assert!(
        ok.nodes
            .iter()
            .all(|node| node.outcome == NodeOutcome::Completed)
    );
    let over = workflow_run(&["--resident-mb", "128", "--block"]);
    assert_eq!(over.nodes[0].outcome, NodeOutcome::Failed);
    assert_eq!(
        over.nodes[0].failure_reason.as_deref(),
        Some(RESOURCE_LIMIT_LABEL)
    );
    assert!(over.nodes[0].worker_stopped.unwrap_or(false));
}

fn report_events() -> Vec<NormalizedEvent> {
    vec![
        NormalizedEvent::ToolCall {
            id: "report-1".into(),
            name: "read_test_report".into(),
            arguments_json: json!({"project": PROJECT}),
        },
        NormalizedEvent::Done {
            stop_reason: "tool_use".into(),
            provider_request_id: None,
        },
    ]
}

fn report_request() -> ProviderRequest {
    ProviderRequest {
        project_id: PROJECT.into(),
        task_id: "report-citation".into(),
        model_id: "wp04-fixture".into(),
        model_version: "1".into(),
        messages: vec![Message::new(
            Role::User,
            "Read the current project's report and return a JSON citation (test, file, line).",
        )],
        tools: vec![],
        response_format: Default::default(),
        modalities: vec![],
        max_output_tokens: Some(256),
        stream: true,
        effort: None,
        metadata: Default::default(),
    }
}

fn run_report_with(
    root: &Path,
    limits: Option<WorkerLimits>,
    extra: &[&str],
) -> impkeeper_runtime::RunResult {
    let mut args: Vec<OsString> = vec![
        "--project-root".into(),
        root.as_os_str().to_os_string(),
        "--report".into(),
        "report.json".into(),
    ];
    for arg in extra {
        args.push(OsString::from(arg));
    }
    let job = ToolJob::Process(impkeeper_runtime::ProcessSpec {
        program: PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-report-worker")),
        args,
        current_dir: Some(root.to_path_buf()),
        limits,
        on_spawned: None,
        on_started: None,
    });
    let policy = PolicyEngine::new();
    let controls = DispatchControls::default();
    let mut turn = 0usize;
    run_report(
        report_request(),
        &policy,
        controls,
        |_request| {
            turn += 1;
            if turn == 1 {
                report_events()
            } else {
                vec![
                    NormalizedEvent::TextDelta {
                        text:
                            r#"{"test":"rejects_empty_name","file":"src/validation.rs","line":27}"#
                                .into(),
                    },
                    NormalizedEvent::Done {
                        stop_reason: "stop".into(),
                        provider_request_id: None,
                    },
                ]
            }
        },
        job,
        || false,
    )
}

fn run_report_job(root: &Path, extra_mode: Option<(&str, &str)>) -> impkeeper_runtime::RunResult {
    let mut extra: Vec<&str> = Vec::new();
    if let Some((mode, allocate)) = extra_mode {
        extra.push("--mode");
        extra.push(mode);
        if !allocate.is_empty() {
            extra.push("--allocate-mb");
            extra.push(allocate);
        }
    }
    run_report_with(root, Some(small_limits()), &extra)
}

#[test]
fn report_process_over_limit_fails_closed_with_resource_label_and_control_succeeds() {
    let (_dir, root) = missing_test_project();

    let control = run_report_job(&root, None);
    assert_eq!(
        control.outcome,
        impkeeper_runtime::Outcome::Completed,
        "{:?}",
        control.denial_reason
    );
    assert_eq!(control.worker_started, Some(true));
    assert_eq!(control.worker_stopped, Some(true));

    let limited = run_report_job(&root, Some(("allocate", "256")));
    assert_eq!(
        limited.outcome,
        impkeeper_runtime::Outcome::ReportUnavailable
    );
    assert_eq!(limited.denial_reason, Some(RESOURCE_LIMIT_LABEL));
    assert!(limited.answer.is_none());
    assert_eq!(limited.worker_started, Some(true));
    assert_eq!(limited.worker_stopped, Some(true));
}

#[test]
fn report_process_over_resident_limit_fails_closed_with_resource_label_and_control_succeeds() {
    let (_dir, root) = missing_test_project();

    let control = run_report_with(&root, Some(resident_limits()), &["--resident-mb", "8"]);
    assert_eq!(
        control.outcome,
        impkeeper_runtime::Outcome::Completed,
        "{:?}",
        control.denial_reason
    );
    assert_eq!(control.worker_started, Some(true));
    assert_eq!(control.worker_stopped, Some(true));

    let limited = run_report_with(
        &root,
        Some(resident_limits()),
        &["--mode", "block", "--resident-mb", "128"],
    );
    assert_eq!(
        limited.outcome,
        impkeeper_runtime::Outcome::ReportUnavailable
    );
    assert_eq!(limited.denial_reason, Some(RESOURCE_LIMIT_LABEL));
    assert!(limited.answer.is_none());
    assert_eq!(limited.worker_started, Some(true));
    assert_eq!(limited.worker_stopped, Some(true));
}

fn mcp_client(
    root: &Path,
    log: &Path,
    mode: &str,
    extra: &[&str],
    limits: Option<WorkerLimits>,
) -> McpClient<'static> {
    let program = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-mcp-fixture-server"));
    let mut args: Vec<OsString> = vec![
        "--mode".into(),
        mode.into(),
        "--project-root".into(),
        root.as_os_str().to_os_string(),
        "--log".into(),
        log.as_os_str().to_os_string(),
    ];
    for arg in extra {
        args.push(OsString::from(arg));
    }
    let spec = McpClientSpec {
        server_id: "fixture-mcp".into(),
        transport: McpTransportSpec::Stdio {
            program: program.clone(),
            args,
            project_root: root.to_path_buf(),
        },
        identity: McpServerIdentity::StdioProcess { program },
        limits,
    };
    McpClient::new(spec, None).expect("client")
}

#[test]
fn mcp_stdio_server_over_limit_fails_closed_with_resource_label_and_control_succeeds() {
    let (_project, _outside, _sentinel) = sandbox_paths();
    let root = tempfile::tempdir().expect("mcp root");
    let log = root.path().join("mcp.log");

    let mut control = mcp_client(root.path(), &log, "normal", &[], Some(small_limits()));
    let discovery = control
        .connect_and_discover(None, None, &|| false)
        .expect("control discovery");
    assert_eq!(discovery.server_id, "fixture-mcp");
    let shutdown = control.shutdown();
    assert!(shutdown.stopped);
    assert!(control.stdio_spawned());

    // Zero limits normalize to the host defaults and still start the server.
    let log_zero = root.path().join("mcp-zero.log");
    let mut zero = mcp_client(
        root.path(),
        &log_zero,
        "normal",
        &[],
        Some(WorkerLimits {
            address_space_mb: 0,
            cpu_seconds: 0,
            resident_memory_mb: 0,
        }),
    );
    zero.connect_and_discover(None, None, &|| false)
        .expect("zero-limit control discovery");
    let _ = zero.shutdown();

    let log_memory = root.path().join("mcp-memory.log");
    let mut memory = mcp_client(
        root.path(),
        &log_memory,
        "allocate",
        &["--allocate-mb", "256"],
        Some(small_limits()),
    );
    let error = memory
        .connect_and_discover(None, None, &|| false)
        .expect_err("over-limit memory refusal");
    assert_eq!(error, McpError::ResourceLimitExceeded);
    assert_eq!(error.to_string(), RESOURCE_LIMIT_LABEL);
    assert!(memory.trace().contains(&"resource_limit_exceeded"));
    let _ = memory.shutdown();

    let log_cpu = root.path().join("mcp-cpu.log");
    let mut cpu = mcp_client(root.path(), &log_cpu, "burn", &[], Some(small_limits()));
    let error = cpu
        .connect_and_discover(None, None, &|| false)
        .expect_err("over-limit CPU refusal");
    assert_eq!(error, McpError::ResourceLimitExceeded);
    let _ = cpu.shutdown();

    // Resident memory: the client samples the stdio server's VmRSS at each
    // 5 ms poll tick and stops a server over its bound.
    let log_resident_control = root.path().join("mcp-resident-control.log");
    let mut resident_control = mcp_client(
        root.path(),
        &log_resident_control,
        "normal",
        &["--resident-mb", "8"],
        Some(resident_limits()),
    );
    resident_control
        .connect_and_discover(None, None, &|| false)
        .expect("within-limit resident control discovery");
    let _ = resident_control.shutdown();

    let log_resident = root.path().join("mcp-resident.log");
    let mut resident = mcp_client(
        root.path(),
        &log_resident,
        "hang",
        &["--resident-mb", "128"],
        Some(resident_limits()),
    );
    let error = resident
        .connect_and_discover(None, None, &|| false)
        .expect_err("over-limit resident refusal");
    assert_eq!(error, McpError::ResourceLimitExceeded);
    assert_eq!(error.to_string(), RESOURCE_LIMIT_LABEL);
    assert!(resident.trace().contains(&"resource_limit_exceeded"));
    let shutdown = resident.shutdown();
    assert!(shutdown.stopped);
}
