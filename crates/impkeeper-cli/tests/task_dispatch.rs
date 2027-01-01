//! Beta B3 (ADR 0198): task-bound shell, extension worker and MCP dispatch
//! over the sandboxed fixture binaries. Every refusal has a permitted control
//! that produces the guarded process or request.

mod support;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::impact::ImpactBudget;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::TaskStatus;
use impkeeper_orchestrator::approval::{
    ExtensionApprovalBinding, McpCallApprovalInput, McpRegisterApprovalInput,
    WorkerRunApprovalInput, activation_approval_binding, mcp_call_approval_binding,
    mcp_register_approval_binding, review_approval_binding, worker_run_approval_binding,
};
use impkeeper_orchestrator::extensions::ExtensionMcpTransport;
use impkeeper_orchestrator::{
    ExtensionActivationRequest, ExtensionAuthority, ExtensionInstallRequest, ExtensionKey,
    ExtensionMcpCallRecord, ExtensionMcpCallRequest, ExtensionMcpRegisterRequest,
    ExtensionReviewRequest, ExtensionWorkerRequest, ExtensionWorkerRunRecord, InstallScope,
    InstallTarget, LeaseProof, Orchestrator, OrchestratorError, ScopeContext, ScopeRef,
    SteerUpdate, TaskDispatch, WorkerInput, canonical_json, compute_integrity_digest,
    content_sha256, extension_approval_scope, parse_package_snapshot, worker_input_digest,
};
use impkeeper_runtime::browser::{
    BrowserAction, BrowserConfig, BrowserOutcome, BrowserStep, run_browser,
};
use impkeeper_runtime::dryrun::{DryRunConfig, DryRunOutcome, DryRunStep, run_dry_run};
use impkeeper_runtime::mcp::{EndpointIdentity, HttpReply};
use impkeeper_runtime::pool::{PoolLimits, WorkerPool};
use impkeeper_runtime::shell::{SHELL_TOOL, ShellConfig, ShellOutcome, ShellReport, ShellStep};
use impkeeper_runtime::{ProcessSpec, WorkerLimits, WorkerOutcome, run_limited_process_worker};
use impkeeper_security::approvals::{
    ApprovalScope, ApprovalStatus, ApprovalStore, OwnerProof, reject_model_authority,
};
use impkeeper_security::browser::BrowserFixture;
use impkeeper_security::policy::{PolicyEngine, Profile, ProjectPolicy, RiskTier};
use impkeeper_storage::autonomy::AutonomyScope;
use impkeeper_storage::registry::{AgentProfileDraft, ProjectDraft};
use serde_json::{Value, json};

const PROJECT: &str = "project-alpha";
const TASK: &str = "task-a";
const NOW: i64 = 1_800_000_000;
const PORT: u16 = 4471;
const SOURCE: &str = "pub fn answer() -> u32 {\n    return 42;\n}\n";

struct Fixture {
    dir: tempfile::TempDir,
    db: PathBuf,
    clock: Arc<FixedClock>,
    orch: Orchestrator,
    extension_approvals: ApprovalStore,
    epoch: u32,
}

fn setup() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("dispatch.sqlite");
    let clock = Arc::new(FixedClock::new(NOW));
    let mut orch =
        Orchestrator::open(&db, clock.as_ref(), &mut DeterministicRandom::new(5)).expect("open");
    support::activation::activate_orchestrator(&mut orch);
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &Redactor::empty())
        .unwrap();
    let mut fixture = Fixture {
        dir,
        db,
        clock,
        orch,
        extension_approvals: ApprovalStore::new(Box::new(FixedClock::new(NOW))),
        epoch: 0,
    };
    claim(&mut fixture);
    fixture
}

fn claim(fixture: &mut Fixture) {
    fixture.epoch = fixture
        .orch
        .claim_next(
            PROJECT,
            "owner-a",
            600,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap()
        .expect("claimed")
        .lease
        .lease_epoch;
}

fn binding<'a>(epoch: u32, action_id: &'a str) -> TaskDispatch<'a> {
    TaskDispatch {
        task_id: TASK,
        proof: LeaseProof {
            owner: "owner-a",
            lease_epoch: epoch,
        },
        steps: &[1, 2],
        action_id,
    }
}

fn steer(orch: &mut Orchestrator, clock: &FixedClock) {
    let version = orch.database().get_task(PROJECT, TASK).unwrap().version;
    orch.steer(
        PROJECT,
        TASK,
        version,
        &SteerUpdate {
            from_step: 1,
            invalidated_steps: vec![2],
            invalidated_approvals: Vec::new(),
            note: None,
        },
        None,
        clock,
        &Redactor::empty(),
    )
    .expect("steer");
}

fn budget(fixture: &mut Fixture, max_external_effects: u32, max_distinct_targets: u32) {
    let mut policy = PolicyEngine::new();
    policy.set_project_policy(
        PROJECT,
        ProjectPolicy {
            impact_budget: Some(ImpactBudget {
                max_changed_files: 0,
                max_external_effects,
                max_distinct_targets,
            }),
            ..ProjectPolicy::default()
        },
    );
    fixture.orch.set_host_policy(policy);
}

fn label<T>(result: Result<T, OrchestratorError>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(error) => error.label(),
    }
}

fn status(fixture: &Fixture) -> TaskStatus {
    fixture
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .unwrap()
        .status
}

fn approve(store: &ApprovalStore, binding: &ExtensionApprovalBinding) -> String {
    let scope = extension_approval_scope(binding);
    let id = store.submit(scope.clone(), None, false).unwrap();
    let principal = reject_model_authority("owner").unwrap();
    let proof = OwnerProof::from_authenticated_session(&principal, "test-session", NOW);
    store.approve(&id, &scope, "owner", Some(&proof)).unwrap();
    id
}

fn activate(fixture: &mut Fixture, fixture_json: &str, id: &str) -> String {
    let snapshot = parse_package_snapshot(fixture_json).unwrap();
    let redactor = Redactor::empty();
    fixture
        .orch
        .install_extension_package(
            &ExtensionInstallRequest {
                target: InstallTarget::Project(PROJECT),
                snapshot: &snapshot,
                actor: "owner",
            },
            fixture.clock.as_ref(),
            &redactor,
        )
        .unwrap();
    let key = key(id);
    let digest = fixture
        .orch
        .get_extension_install(PROJECT, &key)
        .unwrap()
        .permission_digest;
    let review = approve(
        &fixture.extension_approvals,
        &review_approval_binding(PROJECT, id, "0.1.0", "project", &digest),
    );
    let activation = approve(
        &fixture.extension_approvals,
        &activation_approval_binding(PROJECT, id, "0.1.0", "project", "project", PROJECT, &digest),
    );
    let authority = ExtensionAuthority::new(&fixture.extension_approvals);
    fixture
        .orch
        .review_extension_permissions(
            &ExtensionReviewRequest {
                project_id: PROJECT,
                key,
                permission_digest: &digest,
                approval_ref: &review,
                actor: "owner",
            },
            &authority,
            fixture.clock.as_ref(),
            &redactor,
        )
        .unwrap();
    fixture
        .orch
        .activate_extension(
            &ExtensionActivationRequest {
                project_id: PROJECT,
                key,
                scope: ScopeRef::project(PROJECT),
                approval_ref: Some(&activation),
                actor: "owner",
            },
            &authority,
            fixture.clock.as_ref(),
            &redactor,
        )
        .unwrap();
    digest
}

fn key(id: &str) -> ExtensionKey<'_> {
    ExtensionKey {
        scope: InstallScope::Project,
        extension_id: id,
        version: "0.1.0",
    }
}

fn task_context() -> ScopeContext {
    ScopeContext {
        task_id: Some(TASK.to_string()),
        ..ScopeContext::project(PROJECT)
    }
}

struct Worker {
    digest: String,
}

impl Worker {
    fn install(fixture: &mut Fixture) -> Self {
        let digest = activate(
            fixture,
            include_str!("../../../fixtures/extensions/tool_alpha_worker.json"),
            "alpha-runner",
        );
        Self { digest }
    }

    fn run(
        &self,
        fixture: &mut Fixture,
        task: Option<&TaskDispatch<'_>>,
        inputs: &[(&str, &str)],
    ) -> Result<ExtensionWorkerRunRecord, OrchestratorError> {
        self.run_inner(fixture, task, inputs, None)
    }

    fn run_with_start_hook(
        &self,
        fixture: &mut Fixture,
        task: &TaskDispatch<'_>,
        inputs: &[(&str, &str)],
        on_started: Box<dyn FnMut() + Send>,
    ) -> Result<ExtensionWorkerRunRecord, OrchestratorError> {
        self.run_inner(fixture, Some(task), inputs, Some(on_started))
    }

    fn run_inner(
        &self,
        fixture: &mut Fixture,
        task: Option<&TaskDispatch<'_>>,
        inputs: &[(&str, &str)],
        on_started: Option<Box<dyn FnMut() + Send>>,
    ) -> Result<ExtensionWorkerRunRecord, OrchestratorError> {
        let inputs: Vec<WorkerInput> = inputs
            .iter()
            .map(|(name, value)| WorkerInput {
                name: name.to_string(),
                value: value.to_string(),
            })
            .collect();
        let approval = approve(
            &fixture.extension_approvals,
            &worker_run_approval_binding(WorkerRunApprovalInput {
                project_id: PROJECT,
                extension_id: "alpha-runner",
                version: "0.1.0",
                install_scope: "project",
                scope_kind: "project",
                scope_id: PROJECT,
                permission_digest: &self.digest,
                entry_point_kind: "executable",
                entry_point_path: "bin/run",
                input_digest: &worker_input_digest(&inputs),
                env_names: &[],
                credential_names: &[],
                config_keys: &[],
                timeout_seconds: 30,
            }),
        );
        let request = ExtensionWorkerRequest {
            project_id: PROJECT,
            key: key("alpha-runner"),
            actor: "owner",
            approval_ref: &approval,
            context: task_context(),
            entry_point_path: "bin/run",
            inputs,
            env_names: Vec::new(),
            credential_names: Vec::new(),
            config_keys: Vec::new(),
            timeout_seconds: 30,
        };
        let authority = ExtensionAuthority::new(&fixture.extension_approvals);
        let program = Path::new(env!("CARGO_BIN_EXE_impkeeper-extension-worker"));
        let root = fixture.dir.path();
        let redactor = Redactor::empty();
        match (task, on_started) {
            (Some(task), Some(on_started)) => {
                fixture.orch.run_task_extension_worker_with_start_hook(
                    task,
                    &request,
                    &authority,
                    root,
                    program,
                    None,
                    None,
                    on_started,
                    fixture.clock.as_ref(),
                    &redactor,
                )
            }
            (Some(task), None) => fixture.orch.run_task_extension_worker(
                task,
                &request,
                &authority,
                root,
                program,
                None,
                None,
                fixture.clock.as_ref(),
                &redactor,
            ),
            (None, _) => fixture.orch.run_extension_worker(
                &request,
                &authority,
                root,
                program,
                None,
                None,
                fixture.clock.as_ref(),
                &redactor,
            ),
        }
    }
}

fn worker_runs(fixture: &Fixture) -> usize {
    fixture
        .orch
        .list_extension_worker_runs(PROJECT, 32)
        .unwrap()
        .len()
}

struct Mcp {
    digest: String,
    kind: &'static str,
    reference: String,
}

impl Mcp {
    fn register(fixture: &mut Fixture, kind: &'static str) -> Self {
        let digest = activate(
            fixture,
            include_str!("../../../fixtures/extensions/mcp_alpha.json"),
            "alpha-mcp",
        );
        let reference = match kind {
            "stdio" => "impkeeper-mcp-fixture-server".to_string(),
            _ => format!("http://127.0.0.1:{PORT}/mcp"),
        };
        let approval = approve(
            &fixture.extension_approvals,
            &mcp_register_approval_binding(McpRegisterApprovalInput {
                project_id: PROJECT,
                extension_id: "alpha-mcp",
                version: "0.1.0",
                install_scope: "project",
                server_id: "alpha-mcp",
                transport_kind: kind,
                transport_ref: &reference,
                timeout_seconds: 10,
            }),
        );
        fixture
            .orch
            .register_extension_mcp_server(
                &ExtensionMcpRegisterRequest {
                    project_id: PROJECT,
                    key: key("alpha-mcp"),
                    actor: "owner",
                    approval_ref: &approval,
                    transport_kind: kind,
                    transport_ref: &reference,
                    timeout_seconds: 10,
                },
                &ExtensionAuthority::new(&fixture.extension_approvals),
                fixture.clock.as_ref(),
                &Redactor::empty(),
            )
            .unwrap();
        Self {
            digest,
            kind,
            reference,
        }
    }

    fn call(
        &self,
        fixture: &mut Fixture,
        task: Option<&TaskDispatch<'_>>,
        transport: ExtensionMcpTransport<'_>,
    ) -> Result<ExtensionMcpCallRecord, OrchestratorError> {
        let arguments = r#"{"project":"alpha"}"#;
        let parsed: Value = serde_json::from_str(arguments).unwrap();
        let approval = approve(
            &fixture.extension_approvals,
            &mcp_call_approval_binding(McpCallApprovalInput {
                project_id: PROJECT,
                extension_id: "alpha-mcp",
                version: "0.1.0",
                install_scope: "project",
                permission_digest: &self.digest,
                server_id: "alpha-mcp",
                transport_kind: self.kind,
                transport_ref: &self.reference,
                timeout_seconds: 10,
                tool_name: "report_lookup",
                arguments_digest: &content_sha256(canonical_json(&parsed).as_bytes()),
            }),
        );
        let request = ExtensionMcpCallRequest {
            project_id: PROJECT,
            actor: "owner",
            server_id: "alpha-mcp",
            approval_ref: &approval,
            context: task_context(),
            tool_name: "report_lookup",
            arguments_json: arguments,
        };
        let authority = ExtensionAuthority::new(&fixture.extension_approvals);
        let redactor = Redactor::empty();
        match task {
            Some(task) => fixture.orch.call_task_extension_mcp_tool(
                task,
                &request,
                &authority,
                transport,
                None,
                fixture.clock.as_ref(),
                &redactor,
            ),
            None => fixture.orch.call_extension_mcp_tool(
                &request,
                &authority,
                transport,
                None,
                fixture.clock.as_ref(),
                &redactor,
            ),
        }
    }
}

fn stdio(fixture: &Fixture) -> ExtensionMcpTransport<'static> {
    let root = fixture.dir.path();
    ExtensionMcpTransport::Stdio {
        program: PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-mcp-fixture-server")),
        args: vec![
            "--mode".into(),
            "normal".into(),
            "--project-root".into(),
            root.as_os_str().to_os_string(),
            "--log".into(),
            root.join("mcp.log").into_os_string(),
        ],
        project_root: root.to_path_buf(),
    }
}

/// Loopback fixture transport. `on_list` runs while the server is answering
/// discovery; `calls` counts `tools/call` requests.
fn http<'a>(calls: &'a AtomicUsize, mut on_list: impl FnMut() + 'a) -> ExtensionMcpTransport<'a> {
    ExtensionMcpTransport::Http {
        endpoint: EndpointIdentity::loopback(PORT, "/mcp"),
        post: Box::new(move |_, _, _, body, _| {
            let request: Value = serde_json::from_slice(body).unwrap();
            let result = match request["method"].as_str().unwrap() {
                "server/discover" => json!({
                    "resultType": "complete",
                    "supportedVersions": ["2026-07-28"],
                    "capabilities": {"tools": {}},
                }),
                "tools/list" => {
                    on_list();
                    json!({"resultType": "complete", "tools": [{
                        "name": "report_lookup",
                        "inputSchema": {
                            "type": "object",
                            "properties": {"project": {"type": "string"}},
                        },
                    }]})
                }
                "tools/call" => {
                    calls.fetch_add(1, Ordering::SeqCst);
                    json!({"resultType": "complete", "content": [], "isError": false})
                }
                other => panic!("unexpected method {other}"),
            };
            Ok(HttpReply {
                status: 200,
                content_type: "application/json".into(),
                body: json!({"jsonrpc": "2.0", "id": request["id"], "result": result}).to_string(),
            })
        }),
    }
}

fn shell(
    fixture: &mut Fixture,
    task: &TaskDispatch<'_>,
    spawned: &Arc<AtomicUsize>,
) -> ShellReport {
    shell_with(fixture, task, spawned, None, false)
}

fn shell_with(
    fixture: &mut Fixture,
    task: &TaskDispatch<'_>,
    spawned: &Arc<AtomicUsize>,
    approval: Option<(&ApprovalStore, String, ApprovalScope)>,
    pooled: bool,
) -> ShellReport {
    let pool = WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 0,
    })
    .unwrap();
    let root = fixture.dir.path().to_path_buf();
    let outside = tempfile::NamedTempFile::new().unwrap();
    let counter = spawned.clone();
    let step = ShellStep {
        operation: SHELL_TOOL.into(),
        target_project: PROJECT.into(),
        risk: RiskTier::R1Low,
        command: "fixture-tests".into(),
        args: Vec::new(),
        approval: approval
            .as_ref()
            .map(|(_, id, scope)| (id.clone(), scope.clone())),
        job: ProcessSpec {
            limits: None,
            program: PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-shell-worker")),
            args: [
                OsString::from("--project-root"),
                root.clone().into_os_string(),
                "--command".into(),
                "fixture-tests".into(),
                "--outside-probe".into(),
                outside.path().as_os_str().to_os_string(),
            ]
            .to_vec(),
            current_dir: Some(root),
            on_spawned: Some(Box::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            })),
            on_started: None,
        },
    };
    let config = ShellConfig {
        profile: Profile::Developer,
        project: PROJECT.into(),
        isolation_required: true,
        isolation_satisfied: true,
        deadline: None,
        clock: None,
        approvals: approval.as_ref().map(|(store, _, _)| *store),
        pool: pooled.then_some(&pool),
    };
    fixture.orch.run_task_shell(
        task,
        step,
        &PolicyEngine::new(),
        &config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    )
}

#[test]
fn stale_lease_and_steering_refuse_every_path_without_an_effect() {
    let mut fixture = setup();
    // Source the shell fixture's `fixture-tests` command reads.
    fs::create_dir(fixture.dir.path().join("src")).unwrap();
    fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    let worker = Worker::install(&mut fixture);
    let mcp = Mcp::register(&mut fixture, "stdio");
    let epoch = fixture.epoch;
    let spawned = Arc::new(AtomicUsize::new(0));
    let mcp_log = fixture.dir.path().join("mcp.log");

    let stale = binding(epoch + 1, "stale");
    let report = shell(&mut fixture, &stale, &spawned);
    assert_eq!(report.denial_reason.as_deref(), Some("stale_lease"));
    assert_eq!(
        label(worker.run(&mut fixture, Some(&stale), &[])),
        "stale_lease"
    );
    let transport = stdio(&fixture);
    assert_eq!(
        label(mcp.call(&mut fixture, Some(&stale), transport)),
        "stale_lease"
    );
    // A task-scoped request cannot skip the gate through the unbound calls.
    assert_eq!(
        label(worker.run(&mut fixture, None, &[])),
        "task_dispatch_unbound"
    );
    let transport = stdio(&fixture);
    assert_eq!(
        label(mcp.call(&mut fixture, None, transport)),
        "task_dispatch_unbound"
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 0);
    assert_eq!(worker_runs(&fixture), 0);
    assert!(!mcp_log.exists());

    // Control: the same dispatches run with the live lease.
    let report = shell(&mut fixture, &binding(epoch, "one"), &spawned);
    assert_eq!(
        report.outcome,
        ShellOutcome::Completed,
        "{:?}",
        report.denial_reason
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 1);
    let run = worker
        .run(&mut fixture, Some(&binding(epoch, "two")), &[])
        .unwrap();
    assert_eq!((run.outcome.as_str(), run.worker_started), ("ok", true));
    let transport = stdio(&fixture);
    let call = mcp
        .call(&mut fixture, Some(&binding(epoch, "three")), transport)
        .unwrap();
    assert_eq!(call.outcome, "ok");
    let log_len = fs::metadata(&mcp_log).unwrap().len();

    steer(&mut fixture.orch, fixture.clock.as_ref());
    let task = binding(epoch, "after-steer");
    let report = shell(&mut fixture, &task, &spawned);
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("steering_invalidated")
    );
    assert_eq!(
        label(worker.run(&mut fixture, Some(&task), &[])),
        "steering_invalidated"
    );
    let transport = stdio(&fixture);
    assert_eq!(
        label(mcp.call(&mut fixture, Some(&task), transport)),
        "steering_invalidated"
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 1);
    assert_eq!(worker_runs(&fixture), 1);
    assert_eq!(fs::metadata(&mcp_log).unwrap().len(), log_len);

    fixture
        .orch
        .activate_emergency_stop("owner", None, fixture.clock.as_ref())
        .unwrap();
    let report = shell(&mut fixture, &task, &spawned);
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("emergency_stop_active")
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 1);
}

#[test]
fn an_expired_lease_refuses_the_dispatch() {
    let mut fixture = setup();
    let spawned = Arc::new(AtomicUsize::new(0));
    let task = binding(fixture.epoch, "expired");
    // `claim` leases for 600 seconds.
    fixture.clock.advance(600);
    let report = shell(&mut fixture, &task, &spawned);
    assert_eq!(report.denial_reason.as_deref(), Some("lease_expired"));
    assert_eq!(spawned.load(Ordering::SeqCst), 0);
}

#[test]
fn a_worker_with_zero_manifest_limits_runs_under_host_defaults() {
    let mut fixture = setup();
    let original = include_str!("../../../fixtures/extensions/tool_alpha_worker.json");
    let mut snapshot = parse_package_snapshot(original).unwrap();
    snapshot.manifest.resource_limits.max_runtime_seconds = 0;
    snapshot.manifest.resource_limits.max_memory_mb = 0;
    let manifest = original
        .replace("\"max_runtime_seconds\": 30", "\"max_runtime_seconds\": 0")
        .replace("\"max_memory_mb\": 128", "\"max_memory_mb\": 0")
        .replace(
            &snapshot.integrity_digest,
            &compute_integrity_digest(&snapshot.manifest, &snapshot.files),
        );
    let worker = Worker {
        digest: activate(&mut fixture, &manifest, "alpha-runner"),
    };
    let task = binding(fixture.epoch, "zero");
    let run = worker.run(&mut fixture, Some(&task), &[]).unwrap();
    assert_eq!((run.outcome.as_str(), run.worker_started), ("ok", true));
}

#[test]
fn a_shell_approval_is_bound_to_the_task_and_respects_steering() {
    let mut fixture = setup();
    fs::create_dir(fixture.dir.path().join("src")).unwrap();
    fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    budget(&mut fixture, 0, 8);
    let approvals = ApprovalStore::new(Box::new(FixedClock::new(NOW)));
    let scope = ApprovalScope {
        project_id: PROJECT.into(),
        task_id: TASK.into(),
        tool: SHELL_TOOL.into(),
        operation: SHELL_TOOL.into(),
        target: "fixture-tests".into(),
        parameters: json!({"command": "fixture-tests", "args": []}),
        credential_scope: vec![],
        risk: RiskTier::R1Low,
    };
    let spawned = Arc::new(AtomicUsize::new(0));
    let task = binding(fixture.epoch, "approved");
    let id = approvals.submit(scope.clone(), None, true).unwrap();
    let presented = Some((&approvals, id.clone(), scope.clone()));

    let report = shell_with(&mut fixture, &task, &spawned, presented.clone(), false);
    assert_eq!(report.denial_reason.as_deref(), Some("approval_required"));
    let principal = reject_model_authority("owner").unwrap();
    let proof = OwnerProof::from_authenticated_session(&principal, "test-session", NOW);
    approvals
        .approve(&id, &scope, "owner", Some(&proof))
        .unwrap();
    let report = shell_with(&mut fixture, &task, &spawned, presented.clone(), true);
    assert_eq!(report.denial_reason.as_deref(), Some("task_dispatch_pool"));
    let mut foreign = scope.clone();
    foreign.task_id = "other-task".into();
    let foreign = Some((&approvals, id.clone(), foreign));
    let report = shell_with(&mut fixture, &task, &spawned, foreign, false);
    assert_eq!(report.denial_reason.as_deref(), Some("task_dispatch_scope"));
    assert_eq!(spawned.load(Ordering::SeqCst), 0);
    // The refusals above used up neither the approval nor the action id.
    let report = shell_with(&mut fixture, &task, &spawned, presented.clone(), false);
    assert_eq!(
        report.outcome,
        ShellOutcome::Completed,
        "{:?}",
        report.denial_reason
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 1);

    // A spent or unknown approval is refused before admission.
    let task = binding(fixture.epoch, "second");
    let report = shell_with(&mut fixture, &task, &spawned, presented, false);
    assert_eq!(report.denial_reason.as_deref(), Some("approval_consumed"));
    let missing = Some((&approvals, "missing".to_string(), scope.clone()));
    let report = shell_with(&mut fixture, &task, &spawned, missing, false);
    assert_eq!(report.denial_reason.as_deref(), Some("approval_invalid"));
    let id = approvals.submit(scope.clone(), None, true).unwrap();
    approvals
        .approve(&id, &scope, "owner", Some(&proof))
        .unwrap();
    let fresh = Some((&approvals, id, scope.clone()));
    let report = shell_with(&mut fixture, &task, &spawned, fresh, false);
    assert_eq!(
        report.outcome,
        ShellOutcome::Completed,
        "{:?}",
        report.denial_reason
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 2);

    let id = approvals.submit(scope.clone(), None, true).unwrap();
    approvals
        .approve(&id, &scope, "owner", Some(&proof))
        .unwrap();
    let version = fixture
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .unwrap()
        .version;
    fixture
        .orch
        .steer(
            PROJECT,
            TASK,
            version,
            &SteerUpdate {
                from_step: 3,
                invalidated_steps: Vec::new(),
                invalidated_approvals: vec![id.clone()],
                note: None,
            },
            None,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    let presented = Some((&approvals, id.clone(), scope));
    let task = binding(fixture.epoch, "invalidated");
    let report = shell_with(&mut fixture, &task, &spawned, presented, false);
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("approval_invalidated")
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 2);
    assert!(matches!(
        approvals.get(&id).unwrap().status,
        ApprovalStatus::Approved { .. }
    ));
}

#[test]
fn steering_during_mcp_discovery_prevents_the_tool_call() {
    let mut fixture = setup();
    let mcp = Mcp::register(&mut fixture, "streamable_http");
    let epoch = fixture.epoch;
    let calls = AtomicUsize::new(0);

    let record = mcp
        .call(
            &mut fixture,
            Some(&binding(epoch, "control")),
            http(&calls, || {}),
        )
        .unwrap();
    assert_eq!(
        (record.outcome.as_str(), calls.load(Ordering::SeqCst)),
        ("ok", 1)
    );

    let db = fixture.db.clone();
    let transport = http(&calls, move || {
        let clock = FixedClock::new(NOW);
        let mut other = Orchestrator::open(&db, &clock, &mut DeterministicRandom::new(9)).unwrap();
        steer(&mut other, &clock);
    });
    let result = mcp.call(&mut fixture, Some(&binding(epoch, "late")), transport);
    assert_eq!(label(result), "steering_invalidated");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    // The attempted contact stays on record.
    let records = fixture
        .orch
        .list_extension_mcp_calls(PROJECT, "alpha-mcp", 8)
        .unwrap();
    assert_eq!(records.len(), 2);
    assert!(records.iter().any(|record| record.outcome == "cancelled"));
}

#[test]
fn over_budget_parks_and_only_the_approved_dispatch_runs_once() {
    let mut fixture = setup();
    let mcp = Mcp::register(&mut fixture, "streamable_http");
    budget(&mut fixture, 0, 8);
    let calls = AtomicUsize::new(0);
    fixture
        .orch
        .checkpoint(
            PROJECT,
            TASK,
            &impkeeper_orchestrator::CheckpointDraft::minimal(1, "goal", "call the tool"),
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();

    let task = binding(fixture.epoch, "effect");
    let result = mcp.call(&mut fixture, Some(&task), http(&calls, || {}));
    assert_eq!(label(result), "task_dispatch_impact_wait");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(status(&fixture), TaskStatus::Waiting);

    let approvals = ApprovalStore::open_durable(
        &fixture.db,
        Box::new(FixedClock::new(NOW)),
        Redactor::empty(),
    )
    .unwrap();
    let pending = approvals.list_pending();
    assert_eq!(pending.len(), 1);
    approvals
        .approve(&pending[0].id, &pending[0].scope, "owner", None)
        .unwrap();
    let version = fixture
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .unwrap()
        .version;
    fixture
        .orch
        .resume(
            PROJECT,
            TASK,
            version,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    claim(&mut fixture);

    let task = binding(fixture.epoch, "effect");
    let record = mcp
        .call(&mut fixture, Some(&task), http(&calls, || {}))
        .unwrap();
    assert_eq!(
        (record.outcome.as_str(), calls.load(Ordering::SeqCst)),
        ("ok", 1)
    );
    let result = mcp.call(&mut fixture, Some(&task), http(&calls, || {}));
    assert_eq!(label(result), "task_dispatch_replayed");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn worker_and_shell_targets_count_against_the_budget() {
    let spawned = Arc::new(AtomicUsize::new(0));
    let mut fixture = setup();
    budget(&mut fixture, 0, 0);
    let task = binding(fixture.epoch, "shell");
    let report = shell(&mut fixture, &task, &spawned);
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("task_dispatch_impact_wait")
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 0);
    assert_eq!(status(&fixture), TaskStatus::Waiting);

    let mut fixture = setup();
    let worker = Worker::install(&mut fixture);
    budget(&mut fixture, 0, 0);
    let task = binding(fixture.epoch, "worker");
    assert_eq!(
        label(worker.run(&mut fixture, Some(&task), &[])),
        "task_dispatch_impact_wait"
    );
    assert_eq!(worker_runs(&fixture), 0);
    assert_eq!(status(&fixture), TaskStatus::Waiting);
}

#[test]
fn a_worker_over_its_declared_memory_limit_fails_closed() {
    let mut fixture = setup();
    let worker = Worker::install(&mut fixture);
    let allocate = |mb| [("fixture_mode", "allocate"), ("allocate_mb", mb)];
    let task = binding(fixture.epoch, "small");
    let run = worker
        .run(&mut fixture, Some(&task), &allocate("8"))
        .unwrap();
    assert_eq!(run.outcome, "ok");
    // The manifest declares 128 MiB.
    let task = binding(fixture.epoch, "large");
    let run = worker
        .run(&mut fixture, Some(&task), &allocate("256"))
        .unwrap();
    assert_eq!(
        (run.outcome.as_str(), run.reason.as_str()),
        ("failed", "worker_failed")
    );
}

#[test]
fn cpu_limit_kills_a_spinning_worker_and_an_impossible_limit_prevents_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let run = |mode: &str, limits: WorkerLimits| {
        let payload = json!({
            "tag": "synapbench-extension-worker-v1",
            "inputs": [{"name": "fixture_mode", "value": mode}],
        });
        let spec = ProcessSpec {
            limits: None,
            program: PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-extension-worker")),
            args: vec![
                "--profile".into(),
                "plugin".into(),
                "--project-root".into(),
                dir.path().as_os_str().to_os_string(),
                "--payload".into(),
                payload.to_string().into(),
            ],
            current_dir: Some(dir.path().to_path_buf()),
            on_spawned: None,
            on_started: None,
        };
        let clock = impkeeper_core::clock::SystemClock;
        let deadline = clock.now_unix_seconds() + 60;
        run_limited_process_worker(Some(deadline), Some(&clock), &|| false, spec, limits)
    };
    let limits = WorkerLimits {
        address_space_mb: 128,
        cpu_seconds: 1,
        resident_memory_mb: 4096,
    };
    assert_eq!(run("ok", limits).outcome, WorkerOutcome::Ready);
    let spinning = run("burn", limits);
    assert_eq!(spinning.outcome, WorkerOutcome::ResourceLimitExceeded);
    assert!(spinning.worker_started && spinning.worker_stopped);
    let unstartable = run(
        "ok",
        WorkerLimits {
            address_space_mb: 0,
            cpu_seconds: 1,
            resident_memory_mb: 4096,
        },
    );
    assert_eq!(unstartable.outcome, WorkerOutcome::Unavailable);
    assert!(!unstartable.worker_started);
}

#[test]
fn resident_limit_kills_an_over_resident_worker_and_within_limit_control_completes() {
    let dir = tempfile::tempdir().unwrap();
    let run = |inputs: Value, limits: WorkerLimits| {
        let payload = json!({
            "tag": "synapbench-extension-worker-v1",
            "inputs": inputs,
        });
        let spec = ProcessSpec {
            limits: None,
            program: PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-extension-worker")),
            args: vec![
                "--profile".into(),
                "plugin".into(),
                "--project-root".into(),
                dir.path().as_os_str().to_os_string(),
                "--payload".into(),
                payload.to_string().into(),
            ],
            current_dir: Some(dir.path().to_path_buf()),
            on_spawned: None,
            on_started: None,
        };
        let clock = impkeeper_core::clock::SystemClock;
        let deadline = clock.now_unix_seconds() + 60;
        run_limited_process_worker(Some(deadline), Some(&clock), &|| false, spec, limits)
    };
    let limits = WorkerLimits {
        address_space_mb: 1024,
        cpu_seconds: 30,
        resident_memory_mb: 64,
    };
    // Within-limit control: touches pages below the resident bound and completes.
    let control = run(
        json!([
            {"name": "fixture_mode", "value": "resident"},
            {"name": "resident_mb", "value": "8"}
        ]),
        limits,
    );
    assert_eq!(control.outcome, WorkerOutcome::Ready);
    assert!(control.worker_started && control.worker_stopped);

    // Over the resident bound the supervisor kills and reaps the worker
    // while it is parked; no payload is returned.
    let over = run(
        json!([
            {"name": "fixture_mode", "value": "resident"},
            {"name": "resident_mb", "value": "128"},
            {"name": "fixture_hold", "value": "park"}
        ]),
        limits,
    );
    assert_eq!(over.outcome, WorkerOutcome::ResourceLimitExceeded);
    assert!(over.worker_started && over.worker_stopped);
    assert!(over.bytes.is_none());
}

fn register_project(fixture: &mut Fixture, level: &str) {
    let root = fixture.dir.path().join("project");
    fs::create_dir_all(&root).unwrap();
    let db = fixture.orch.database_mut();
    db.create_agent_profile(
        &AgentProfileDraft {
            name: "Helper".into(),
            slug: Some("helper".into()),
            instructions: None,
            preferred_model: None,
            autonomy_level: Some(level.into()),
        },
        NOW,
    )
    .unwrap();
    db.create_project(
        &ProjectDraft {
            name: "Alpha".into(),
            slug: Some(PROJECT.into()),
            root: root.to_string_lossy().into_owned(),
            policy_preset: "standard".into(),
            agent_profile: "helper".into(),
            adopt: true,
            indexing: None,
        },
        NOW,
        &[],
    )
    .unwrap();
}

fn set_override(fixture: &mut Fixture, scope: AutonomyScope, level: Option<&str>) {
    let slug = match scope {
        AutonomyScope::Project => PROJECT,
        AutonomyScope::Profile => "helper",
    };
    let db = fixture.orch.database_mut();
    let previous = db.autonomy_override(scope, slug).unwrap().level;
    db.set_autonomy_override(scope, slug, level, previous, NOW)
        .unwrap();
}

fn shell_as(
    fixture: &mut Fixture,
    task: &TaskDispatch<'_>,
    spawned: &Arc<AtomicUsize>,
    profile: Profile,
    risk: RiskTier,
    isolation_satisfied: bool,
) -> ShellReport {
    shell_as_cancelled(
        fixture,
        task,
        spawned,
        profile,
        risk,
        isolation_satisfied,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn shell_as_cancelled(
    fixture: &mut Fixture,
    task: &TaskDispatch<'_>,
    spawned: &Arc<AtomicUsize>,
    profile: Profile,
    risk: RiskTier,
    isolation_satisfied: bool,
    cancelled: bool,
) -> ShellReport {
    let root = fixture.dir.path().to_path_buf();
    let outside = tempfile::NamedTempFile::new().unwrap();
    let counter = spawned.clone();
    let step = ShellStep {
        operation: SHELL_TOOL.into(),
        target_project: PROJECT.into(),
        risk,
        command: "fixture-tests".into(),
        args: Vec::new(),
        approval: None,
        job: ProcessSpec {
            limits: None,
            program: PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-shell-worker")),
            args: [
                OsString::from("--project-root"),
                root.clone().into_os_string(),
                "--command".into(),
                "fixture-tests".into(),
                "--outside-probe".into(),
                outside.path().as_os_str().to_os_string(),
            ]
            .to_vec(),
            current_dir: Some(root),
            on_spawned: Some(Box::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            })),
            on_started: None,
        },
    };
    let config = ShellConfig {
        profile,
        project: PROJECT.into(),
        isolation_required: true,
        isolation_satisfied,
        deadline: None,
        clock: None,
        approvals: None,
        pool: None,
    };
    fixture.orch.run_task_shell(
        task,
        step,
        &PolicyEngine::new(),
        &config,
        &|| cancelled,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    )
}

#[test]
fn shell_dispatch_resolves_the_effective_autonomy_and_cannot_be_widened() {
    let mut fixture = setup();
    let epoch = fixture.epoch;
    fs::create_dir(fixture.dir.path().join("src")).unwrap();
    fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    register_project(&mut fixture, "assistant");
    let spawned = Arc::new(AtomicUsize::new(0));
    let caller = Profile::Autonomous;

    // Profile level tier allows R1Low.
    let report = shell_as(
        &mut fixture,
        &binding(epoch, "level"),
        &spawned,
        caller,
        RiskTier::R1Low,
        true,
    );
    assert_eq!(
        report.outcome,
        ShellOutcome::Completed,
        "{:?}",
        report.denial_reason
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 1);

    // The profile override wins over the profile level and tightens the next dispatch.
    set_override(&mut fixture, AutonomyScope::Profile, Some("observer"));
    let report = shell_as(
        &mut fixture,
        &binding(epoch, "profile-tight"),
        &spawned,
        caller,
        RiskTier::R1Low,
        true,
    );
    assert_eq!(report.outcome, ShellOutcome::ToolDenied);
    assert_eq!(report.denial_reason.as_deref(), Some("observer_read_only"));
    assert!(!report.dispatched);
    assert_eq!(spawned.load(Ordering::SeqCst), 1);

    // The project override wins over the profile override and loosens the next dispatch.
    set_override(&mut fixture, AutonomyScope::Project, Some("autonomous"));
    let report = shell_as(
        &mut fixture,
        &binding(epoch, "project-loosen"),
        &spawned,
        caller,
        RiskTier::R1Low,
        true,
    );
    assert_eq!(
        report.outcome,
        ShellOutcome::Completed,
        "{:?}",
        report.denial_reason
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 2);

    // Tightening to observer refuses the next dispatch even with a caller profile of autonomous.
    set_override(&mut fixture, AutonomyScope::Project, Some("observer"));
    let report = shell_as(
        &mut fixture,
        &binding(epoch, "project-tight"),
        &spawned,
        caller,
        RiskTier::R1Low,
        true,
    );
    assert_eq!(report.outcome, ShellOutcome::ToolDenied);
    assert_eq!(report.denial_reason.as_deref(), Some("observer_read_only"));
    assert_eq!(spawned.load(Ordering::SeqCst), 2);

    // Clearing falls back to the profile override (observer), then to the profile level (assistant).
    set_override(&mut fixture, AutonomyScope::Project, None);
    let report = shell_as(
        &mut fixture,
        &binding(epoch, "clear-project"),
        &spawned,
        caller,
        RiskTier::R1Low,
        true,
    );
    assert_eq!(report.denial_reason.as_deref(), Some("observer_read_only"));
    set_override(&mut fixture, AutonomyScope::Profile, None);
    let report = shell_as(
        &mut fixture,
        &binding(epoch, "clear-profile"),
        &spawned,
        caller,
        RiskTier::R1Low,
        true,
    );
    assert_eq!(
        report.outcome,
        ShellOutcome::Completed,
        "{:?}",
        report.denial_reason
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 3);

    // Default tier: an unregistered project id is autonomous and ignores a narrower caller profile.
    let mut free = setup();
    let free_epoch = free.epoch;
    fs::create_dir(free.dir.path().join("src")).unwrap();
    fs::write(free.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    let free_spawned = Arc::new(AtomicUsize::new(0));
    let report = shell_as(
        &mut free,
        &binding(free_epoch, "default"),
        &free_spawned,
        Profile::Observer,
        RiskTier::R1Low,
        true,
    );
    assert_eq!(
        report.outcome,
        ShellOutcome::Completed,
        "{:?}",
        report.denial_reason
    );
    assert_eq!(free_spawned.load(Ordering::SeqCst), 1);
}

#[test]
fn unreadable_or_unknown_autonomy_refuses_the_shell_dispatch() {
    let mut fixture = setup();
    let epoch = fixture.epoch;
    fs::create_dir(fixture.dir.path().join("src")).unwrap();
    fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    register_project(&mut fixture, "developer");
    let spawned = Arc::new(AtomicUsize::new(0));

    let connection = rusqlite::Connection::open(&fixture.db).unwrap();
    connection
        .execute_batch("PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    connection
        .execute(
            "INSERT INTO autonomy_overrides (scope, slug, level, updated_at)
             VALUES ('project', ?1, 'root', ?2)",
            rusqlite::params![PROJECT, NOW],
        )
        .unwrap();
    let report = shell_as(
        &mut fixture,
        &binding(epoch, "unknown"),
        &spawned,
        Profile::Autonomous,
        RiskTier::R1Low,
        true,
    );
    assert_eq!(report.outcome, ShellOutcome::ToolDenied);
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("autonomy_unavailable")
    );
    assert_eq!(report.events, vec!["command_denied", "tool_denied"]);
    assert!(!report.dispatched);
    assert_eq!(spawned.load(Ordering::SeqCst), 0);

    // A missing override table makes the state unreadable and refuses too, and
    // the refusal precedes cancellation and an active emergency stop.
    let mut missing = setup();
    let missing_epoch = missing.epoch;
    register_project(&mut missing, "developer");
    missing
        .orch
        .activate_emergency_stop("owner", None, missing.clock.as_ref())
        .unwrap();
    rusqlite::Connection::open(&missing.db)
        .unwrap()
        .execute_batch("DROP TABLE autonomy_overrides")
        .unwrap();
    for cancelled in [false, true] {
        let report = shell_as_cancelled(
            &mut missing,
            &binding(
                missing_epoch,
                if cancelled { "cancelled" } else { "missing" },
            ),
            &spawned,
            Profile::Autonomous,
            RiskTier::R1Low,
            true,
            cancelled,
        );
        assert_eq!(report.outcome, ShellOutcome::ToolDenied);
        assert_eq!(
            report.denial_reason.as_deref(),
            Some("autonomy_unavailable")
        );
        assert!(!report.dispatched);
        assert_eq!(spawned.load(Ordering::SeqCst), 0);
    }

    // A project whose agent profile record is missing cannot resolve and refuses too.
    let mut orphan = setup();
    let orphan_epoch = orphan.epoch;
    register_project(&mut orphan, "developer");
    let connection = rusqlite::Connection::open(&orphan.db).unwrap();
    connection
        .execute_batch("PRAGMA foreign_keys = OFF;")
        .unwrap();
    connection
        .execute("DELETE FROM agent_profiles WHERE slug = 'helper'", [])
        .unwrap();
    drop(connection);
    let report = shell_as(
        &mut orphan,
        &binding(orphan_epoch, "orphan"),
        &spawned,
        Profile::Autonomous,
        RiskTier::R1Low,
        true,
    );
    assert_eq!(report.outcome, ShellOutcome::ToolDenied);
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("autonomy_unavailable")
    );
    assert!(!report.dispatched);
    assert_eq!(spawned.load(Ordering::SeqCst), 0);
}

#[test]
fn an_autonomous_override_keeps_isolation_emergency_and_budget_refusals() {
    let spawned = Arc::new(AtomicUsize::new(0));
    let mut fixture = setup();
    let epoch = fixture.epoch;
    fs::create_dir(fixture.dir.path().join("src")).unwrap();
    fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    register_project(&mut fixture, "observer");
    set_override(&mut fixture, AutonomyScope::Project, Some("autonomous"));

    // Positive control: the stored autonomous override governs the dispatch even
    // though the caller declares the narrower observer profile.
    let report = shell_as(
        &mut fixture,
        &binding(epoch, "control"),
        &spawned,
        Profile::Observer,
        RiskTier::R1Low,
        true,
    );
    assert_eq!(
        report.outcome,
        ShellOutcome::Completed,
        "{:?}",
        report.denial_reason
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 1);

    let report = shell_as(
        &mut fixture,
        &binding(epoch, "isolation"),
        &spawned,
        Profile::Observer,
        RiskTier::R1Low,
        false,
    );
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("isolation_unavailable")
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 1);

    fixture
        .orch
        .activate_emergency_stop("owner", None, fixture.clock.as_ref())
        .unwrap();
    let report = shell_as(
        &mut fixture,
        &binding(epoch, "stop"),
        &spawned,
        Profile::Observer,
        RiskTier::R1Low,
        true,
    );
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("emergency_stop_active")
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 1);

    let mut budgeted = setup();
    let budgeted_epoch = budgeted.epoch;
    fs::create_dir(budgeted.dir.path().join("src")).unwrap();
    fs::write(budgeted.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    register_project(&mut budgeted, "observer");
    set_override(&mut budgeted, AutonomyScope::Project, Some("autonomous"));
    budget(&mut budgeted, 0, 0);
    let report = shell_as(
        &mut budgeted,
        &binding(budgeted_epoch, "budget"),
        &spawned,
        Profile::Observer,
        RiskTier::R1Low,
        true,
    );
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("task_dispatch_impact_wait")
    );
    assert_eq!(spawned.load(Ordering::SeqCst), 1);
    assert_eq!(status(&budgeted), TaskStatus::Waiting);
}

#[test]
fn a_lease_that_expires_during_a_shell_run_kills_the_worker_and_reports_lease_expired() {
    let mut fixture = setup();
    fs::create_dir(fixture.dir.path().join("src")).unwrap();
    fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    let root = fixture.dir.path().to_path_buf();
    let outside = tempfile::NamedTempFile::new().unwrap();
    let build_step = |on_started: Option<Box<dyn FnMut() + Send>>| ShellStep {
        operation: SHELL_TOOL.into(),
        target_project: PROJECT.into(),
        risk: RiskTier::R1Low,
        command: "fixture-tests".into(),
        args: Vec::new(),
        approval: None,
        job: ProcessSpec {
            program: PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-shell-worker")),
            args: [
                OsString::from("--project-root"),
                root.clone().into_os_string(),
                "--command".into(),
                "fixture-tests".into(),
                "--outside-probe".into(),
                outside.path().as_os_str().to_os_string(),
            ]
            .to_vec(),
            current_dir: Some(root.clone()),
            limits: None,
            on_spawned: None,
            on_started,
        },
    };
    let config = ShellConfig {
        profile: Profile::Developer,
        project: PROJECT.into(),
        isolation_required: true,
        isolation_satisfied: true,
        deadline: None,
        clock: None,
        approvals: None,
        pool: None,
    };
    let policy = PolicyEngine::new();

    // Positive control: the same worker and valid lease completes.
    let control = fixture.orch.run_task_shell(
        &binding(fixture.epoch, "control"),
        build_step(None),
        &policy,
        &config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(
        control.outcome,
        ShellOutcome::Completed,
        "{:?}",
        control.denial_reason
    );
    assert!(control.evidence.is_some());

    let hook_clock = fixture.clock.clone();
    let report = fixture.orch.run_task_shell(
        &binding(fixture.epoch, "expires"),
        build_step(Some(Box::new(move || hook_clock.set(NOW + 601)))),
        &policy,
        &config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(report.outcome, ShellOutcome::Cancelled);
    assert_eq!(report.denial_reason.as_deref(), Some("lease_expired"));
    assert_eq!(report.worker_started, Some(true));
    assert_eq!(report.worker_stopped, Some(true));
    assert!(report.evidence.is_none());
    assert!(report.events.contains(&"cancelled"));
    assert!(!report.events.contains(&"command_completed"));
}

#[test]
fn a_lease_that_expires_during_an_extension_worker_run_stops_and_reaps_it() {
    let mut fixture = setup();
    let worker = Worker::install(&mut fixture);
    let epoch = fixture.epoch;
    let control = worker
        .run(&mut fixture, Some(&binding(epoch, "control")), &[])
        .unwrap();
    assert_eq!(control.outcome, "ok");
    assert!(control.worker_started && control.worker_stopped);

    let hook_clock = fixture.clock.clone();
    let result = worker.run_with_start_hook(
        &mut fixture,
        &binding(epoch, "expires"),
        &[("fixture_mode", "hang")],
        Box::new(move || hook_clock.set(NOW + 601)),
    );
    assert_eq!(label(result), "lease_expired");
    let runs = fixture.orch.list_extension_worker_runs(PROJECT, 8).unwrap();
    assert_eq!(runs.len(), 2);
    assert!(runs.iter().any(|run| {
        run.outcome == "cancelled"
            && run.reason == "worker_cancelled"
            && run.worker_started
            && run.worker_stopped
    }));
}

#[test]
fn a_lease_that_expires_during_mcp_discovery_refuses_the_tool_call() {
    let mut fixture = setup();
    let mcp = Mcp::register(&mut fixture, "streamable_http");
    let epoch = fixture.epoch;
    let calls = AtomicUsize::new(0);
    let control = mcp
        .call(
            &mut fixture,
            Some(&binding(epoch, "control")),
            http(&calls, || {}),
        )
        .unwrap();
    assert_eq!(
        (control.outcome.as_str(), calls.load(Ordering::SeqCst)),
        ("ok", 1)
    );

    let hook_clock = fixture.clock.clone();
    let transport = http(&calls, move || {
        hook_clock.set(NOW + 601);
    });
    let result = mcp.call(&mut fixture, Some(&binding(epoch, "expires")), transport);
    assert_eq!(label(result), "lease_expired");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let records = fixture
        .orch
        .list_extension_mcp_calls(PROJECT, "alpha-mcp", 8)
        .unwrap();
    assert_eq!(records.len(), 2);
    assert!(records.iter().any(|record| record.outcome == "cancelled"));
}

#[test]
fn a_lease_that_expires_during_mcp_tool_call_cancels_it_and_marks_cancelled() {
    let mut fixture = setup();
    let mcp = Mcp::register(&mut fixture, "streamable_http");
    let epoch = fixture.epoch;
    let calls = AtomicUsize::new(0);
    let control = mcp
        .call(
            &mut fixture,
            Some(&binding(epoch, "control")),
            http(&calls, || {}),
        )
        .unwrap();
    assert_eq!(
        (control.outcome.as_str(), calls.load(Ordering::SeqCst)),
        ("ok", 1)
    );

    // Advance the clock only inside the `tools/call` request, after discovery
    // and the post-discovery gate already ran. The lease-watch closure must
    // cancel the in-flight call and mark the record cancelled.
    let hook_clock = fixture.clock.clone();
    let call_count = &calls;
    let transport = ExtensionMcpTransport::Http {
        endpoint: EndpointIdentity::loopback(PORT, "/mcp"),
        post: Box::new(move |_, _, _, body, control| {
            let request: Value = serde_json::from_slice(body).unwrap();
            let result = match request["method"].as_str().unwrap() {
                "server/discover" => json!({
                    "resultType": "complete",
                    "supportedVersions": ["2026-07-28"],
                    "capabilities": {"tools": {}},
                }),
                "tools/list" => json!({
                    "resultType": "complete",
                    "tools": [{
                        "name": "report_lookup",
                        "inputSchema": {
                            "type": "object",
                            "properties": {"project": {"type": "string"}},
                        },
                    }],
                }),
                "tools/call" => {
                    call_count.fetch_add(1, Ordering::SeqCst);
                    hook_clock.set(NOW + 601);
                    control.check()?;
                    json!({"resultType": "complete", "content": [], "isError": false})
                }
                other => panic!("unexpected method {other}"),
            };
            Ok(HttpReply {
                status: 200,
                content_type: "application/json".into(),
                body: json!({"jsonrpc": "2.0", "id": request["id"], "result": result}).to_string(),
            })
        }),
    };
    let result = mcp.call(&mut fixture, Some(&binding(epoch, "expires")), transport);
    assert_eq!(label(result), "lease_expired");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let records = fixture
        .orch
        .list_extension_mcp_calls(PROJECT, "alpha-mcp", 8)
        .unwrap();
    assert_eq!(records.len(), 2);
    assert!(
        records
            .iter()
            .any(|record| { record.outcome == "cancelled" && record.reason == "mcp_cancelled" })
    );
}

const BROWSER_HOST: &str = "bank.test";

fn count_rows(fixture: &Fixture, table: &str) -> i64 {
    rusqlite::Connection::open(&fixture.db)
        .unwrap()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn sentinel_worker(dir: &Path) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let sentinel = dir.join("spawned");
    let script = dir.join("touch-sentinel.sh");
    fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\n", sentinel.display()),
    )
    .unwrap();
    let mut permissions = fs::metadata(&script).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&script, permissions).unwrap();
    (script, sentinel)
}

fn browser_fixture(dir: &Path) -> (BrowserFixture, Arc<ApprovalStore>) {
    fs::create_dir_all(dir.join("pages")).unwrap();
    fs::write(
        dir.join("pages/bank.json"),
        json!({
            "host": BROWSER_HOST,
            "title": "Account overview",
            "text": "Account overview"
        })
        .to_string(),
    )
    .unwrap();
    let approvals = Arc::new(ApprovalStore::new(Box::new(FixedClock::new(NOW))));
    let browser =
        BrowserFixture::new(dir.join("downloads"), approvals.clone(), Redactor::empty()).unwrap();
    browser.create_profile(PROJECT);
    (browser, approvals)
}

fn navigate_step(
    program: &Path,
    root: &Path,
    probe: &Path,
    block: bool,
    approval: Option<(String, ApprovalScope)>,
    on_started: Option<Box<dyn FnMut() + Send>>,
) -> BrowserStep {
    let mut args: Vec<OsString> = vec![
        "--mode".into(),
        "navigate".into(),
        "--host".into(),
        BROWSER_HOST.into(),
        "--page".into(),
        "pages/bank.json".into(),
        "--project-root".into(),
        root.as_os_str().to_os_string(),
        "--outside-probe".into(),
        probe.as_os_str().to_os_string(),
    ];
    if block {
        args.push("--block".into());
    }
    BrowserStep {
        operation: "browser_navigate".into(),
        host: BROWSER_HOST.into(),
        risk: RiskTier::R0Observe,
        expected_action: "browser_navigate",
        approval,
        action: BrowserAction::Navigate {
            job: ProcessSpec {
                limits: None,
                program: program.to_path_buf(),
                args,
                current_dir: Some(root.to_path_buf()),
                on_spawned: None,
                on_started,
            },
        },
    }
}

fn upload_step(approval: Option<(String, ApprovalScope)>) -> BrowserStep {
    BrowserStep {
        operation: "browser_upload".into(),
        host: BROWSER_HOST.into(),
        risk: RiskTier::R0Observe,
        expected_action: "browser_upload",
        approval,
        action: BrowserAction::Upload {
            filename: "notes.txt".into(),
        },
    }
}

fn read_step(
    program: &Path,
    root: &Path,
    probe: &Path,
    block: bool,
    approval: Option<(String, ApprovalScope)>,
    on_started: Option<Box<dyn FnMut() + Send>>,
) -> DryRunStep {
    let mut args: Vec<OsString> = vec![
        "--project-root".into(),
        root.as_os_str().to_os_string(),
        "--mode".into(),
        "read".into(),
        "--file".into(),
        "src/lib.rs".into(),
        "--outside-probe".into(),
        probe.as_os_str().to_os_string(),
    ];
    if block {
        args.push("--block".into());
    }
    DryRunStep {
        tool: "read_file".into(),
        operation: "read_file".into(),
        target_project: PROJECT.into(),
        risk: RiskTier::R0Observe,
        expected_action: "read_file",
        approval,
        job: ProcessSpec {
            limits: None,
            program: program.to_path_buf(),
            args,
            current_dir: Some(root.to_path_buf()),
            on_spawned: None,
            on_started,
        },
    }
}

fn browser_config<'a>(
    browser: &'a BrowserFixture,
    approvals: &'a ApprovalStore,
    clock: &'a dyn Clock,
) -> BrowserConfig<'a> {
    BrowserConfig {
        profile: Profile::Autonomous,
        project: PROJECT.into(),
        isolation_required: true,
        isolation_satisfied: true,
        deadline: None,
        clock: Some(clock),
        approvals: Some(approvals),
        browser,
        credential: None,
    }
}

fn dry_run_config<'a>(approvals: &'a ApprovalStore, clock: &'a dyn Clock) -> DryRunConfig<'a> {
    DryRunConfig {
        profile: Profile::Autonomous,
        project: PROJECT.into(),
        isolation_required: true,
        isolation_satisfied: true,
        deadline: None,
        clock: Some(clock),
        approvals: Some(approvals),
    }
}

fn navigate_scope() -> ApprovalScope {
    ApprovalScope {
        project_id: PROJECT.into(),
        task_id: TASK.into(),
        tool: "browser".into(),
        operation: "browser_navigate".into(),
        target: BROWSER_HOST.into(),
        parameters: json!({}),
        credential_scope: Vec::new(),
        risk: RiskTier::R0Observe,
    }
}

#[test]
fn browser_and_dry_run_dispatch_are_gated_with_zero_effect_on_refusal() {
    let mut fixture = setup();
    let epoch = fixture.epoch;
    fs::create_dir(fixture.dir.path().join("src")).unwrap();
    fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    let (browser, approvals) = browser_fixture(fixture.dir.path());
    let outside = tempfile::NamedTempFile::new().unwrap();
    let (script, sentinel) = sentinel_worker(fixture.dir.path());
    let root = fixture.dir.path().to_path_buf();
    budget(&mut fixture, 8, 8);

    // Stale lease on both paths: no worker starts and no ledger row is written.
    let stale = binding(epoch + 1, "stale");
    let mut config = browser_config(&browser, approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_browser(
        &stale,
        vec![navigate_step(
            &script,
            &root,
            outside.path(),
            false,
            None,
            None,
        )],
        &PolicyEngine::new(),
        &mut config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(report.outcome, BrowserOutcome::ToolDenied);
    assert_eq!(report.denial_reason.as_deref(), Some("stale_lease"));
    assert!(!report.steps[0].dispatched);
    let config = dry_run_config(approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_dry_run(
        &stale,
        vec![read_step(&script, &root, outside.path(), false, None, None)],
        &PolicyEngine::new(),
        &config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(report.outcome, DryRunOutcome::ToolDenied);
    assert_eq!(report.denial_reason.as_deref(), Some("stale_lease"));
    assert!(!report.steps[0].dispatched);
    assert!(!sentinel.exists());
    assert_eq!(count_rows(&fixture, "task_impact_ledger"), 0);

    // Steering-invalidated step refuses both paths before any admission.
    let clock = fixture.clock.clone();
    steer(&mut fixture.orch, clock.as_ref());
    let steered = binding(epoch, "steered");
    let mut config = browser_config(&browser, approvals.as_ref(), clock.as_ref());
    let report = fixture.orch.run_task_browser(
        &steered,
        vec![navigate_step(
            &script,
            &root,
            outside.path(),
            false,
            None,
            None,
        )],
        &PolicyEngine::new(),
        &mut config,
        &|| false,
        clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("steering_invalidated")
    );
    assert!(!report.steps[0].dispatched);
    let config = dry_run_config(approvals.as_ref(), clock.as_ref());
    let report = fixture.orch.run_task_dry_run(
        &steered,
        vec![read_step(&script, &root, outside.path(), false, None, None)],
        &PolicyEngine::new(),
        &config,
        &|| false,
        clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("steering_invalidated")
    );
    assert!(!report.steps[0].dispatched);
    assert!(!sentinel.exists());
    assert_eq!(count_rows(&fixture, "task_impact_ledger"), 0);

    // Expired lease refuses both paths.
    let mut expired = setup();
    let expired_epoch = expired.epoch;
    fs::create_dir(expired.dir.path().join("src")).unwrap();
    fs::write(expired.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    let (browser, approvals) = browser_fixture(expired.dir.path());
    let outside = tempfile::NamedTempFile::new().unwrap();
    let (script, sentinel) = sentinel_worker(expired.dir.path());
    let root = expired.dir.path().to_path_buf();
    let clock = expired.clock.clone();
    clock.set(NOW + 600);
    let expired_task = binding(expired_epoch, "expired");
    let mut config = browser_config(&browser, approvals.as_ref(), clock.as_ref());
    let report = expired.orch.run_task_browser(
        &expired_task,
        vec![navigate_step(
            &script,
            &root,
            outside.path(),
            false,
            None,
            None,
        )],
        &PolicyEngine::new(),
        &mut config,
        &|| false,
        clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(report.denial_reason.as_deref(), Some("lease_expired"));
    assert!(!report.steps[0].dispatched);
    let config = dry_run_config(approvals.as_ref(), clock.as_ref());
    let report = expired.orch.run_task_dry_run(
        &expired_task,
        vec![read_step(&script, &root, outside.path(), false, None, None)],
        &PolicyEngine::new(),
        &config,
        &|| false,
        clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(report.denial_reason.as_deref(), Some("lease_expired"));
    assert!(!report.steps[0].dispatched);
    assert!(!sentinel.exists());

    // Active emergency stop refuses both paths.
    let mut stopped = setup();
    let stopped_epoch = stopped.epoch;
    fs::create_dir(stopped.dir.path().join("src")).unwrap();
    fs::write(stopped.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    let (browser, approvals) = browser_fixture(stopped.dir.path());
    let outside = tempfile::NamedTempFile::new().unwrap();
    let (script, sentinel) = sentinel_worker(stopped.dir.path());
    let root = stopped.dir.path().to_path_buf();
    stopped
        .orch
        .activate_emergency_stop("owner", None, stopped.clock.as_ref())
        .unwrap();
    let stopped_task = binding(stopped_epoch, "stopped");
    let mut config = browser_config(&browser, approvals.as_ref(), stopped.clock.as_ref());
    let report = stopped.orch.run_task_browser(
        &stopped_task,
        vec![navigate_step(
            &script,
            &root,
            outside.path(),
            false,
            None,
            None,
        )],
        &PolicyEngine::new(),
        &mut config,
        &|| false,
        stopped.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("emergency_stop_active")
    );
    assert!(!report.steps[0].dispatched);
    let config = dry_run_config(approvals.as_ref(), stopped.clock.as_ref());
    let report = stopped.orch.run_task_dry_run(
        &stopped_task,
        vec![read_step(&script, &root, outside.path(), false, None, None)],
        &PolicyEngine::new(),
        &config,
        &|| false,
        stopped.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("emergency_stop_active")
    );
    assert!(!report.steps[0].dispatched);
    assert!(!sentinel.exists());
}

#[test]
fn browser_and_dry_run_permitted_controls_complete_once() {
    let mut fixture = setup();
    let epoch = fixture.epoch;
    fs::create_dir(fixture.dir.path().join("src")).unwrap();
    fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    let (browser, approvals) = browser_fixture(fixture.dir.path());
    let outside = tempfile::NamedTempFile::new().unwrap();
    let root = fixture.dir.path().to_path_buf();

    let browser_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-browser-worker"));
    let mut config = browser_config(&browser, approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_browser(
        &binding(epoch, "browser"),
        vec![navigate_step(
            &browser_worker,
            &root,
            outside.path(),
            false,
            None,
            None,
        )],
        &PolicyEngine::new(),
        &mut config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(
        report.outcome,
        BrowserOutcome::Completed,
        "{:?}",
        report.denial_reason
    );
    assert!(report.steps[0].dispatched);
    assert_eq!(report.steps[0].worker_started, Some(true));
    assert!(report.steps[0].evidence.is_some());

    let dryrun_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-dryrun-worker"));
    let config = dry_run_config(approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_dry_run(
        &binding(epoch, "dryrun"),
        vec![read_step(
            &dryrun_worker,
            &root,
            outside.path(),
            false,
            None,
            None,
        )],
        &PolicyEngine::new(),
        &config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(
        report.outcome,
        DryRunOutcome::Completed,
        "{:?}",
        report.denial_reason
    );
    assert!(report.steps[0].dispatched);
    assert_eq!(report.steps[0].worker_started, Some(true));
    assert_eq!(report.steps[0].action.as_deref(), Some("read_file"));
    assert!(report.steps[0].evidence.is_some());
}

#[test]
fn browser_step_approval_binding_and_state_refusals() {
    let mut fixture = setup();
    let epoch = fixture.epoch;
    fs::create_dir(fixture.dir.path().join("src")).unwrap();
    fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    let (browser, approvals) = browser_fixture(fixture.dir.path());
    let outside = tempfile::NamedTempFile::new().unwrap();
    let (script, sentinel) = sentinel_worker(fixture.dir.path());
    let root = fixture.dir.path().to_path_buf();
    let browser_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-browser-worker"));
    let scope = navigate_scope();
    let proof = OwnerProof::from_authenticated_session(
        &reject_model_authority("owner").unwrap(),
        "test-session",
        NOW,
    );
    let run = |fixture: &mut Fixture, task: &TaskDispatch<'_>, step: BrowserStep| {
        let mut config = browser_config(&browser, approvals.as_ref(), fixture.clock.as_ref());
        fixture.orch.run_task_browser(
            task,
            vec![step],
            &PolicyEngine::new(),
            &mut config,
            &|| false,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
    };

    // A step approval scope bound to another task refuses task_dispatch_scope.
    let mut foreign = scope.clone();
    foreign.task_id = "task-other".into();
    let report = run(
        &mut fixture,
        &binding(epoch, "foreign"),
        navigate_step(
            &script,
            &root,
            outside.path(),
            false,
            Some(("approval-000001".into(), foreign)),
            None,
        ),
    );
    assert_eq!(report.denial_reason.as_deref(), Some("task_dispatch_scope"));
    assert!(!sentinel.exists());

    // A pending approval refuses approval_required without a start or admission.
    let pending_id = approvals.submit(scope.clone(), None, false).unwrap();
    let report = run(
        &mut fixture,
        &binding(epoch, "pending"),
        navigate_step(
            &script,
            &root,
            outside.path(),
            false,
            Some((pending_id.clone(), scope.clone())),
            None,
        ),
    );
    assert_eq!(report.denial_reason.as_deref(), Some("approval_required"));
    assert!(!sentinel.exists());

    // A missing approval id refuses approval_invalid before the runtime path.
    let report = run(
        &mut fixture,
        &binding(epoch, "missing"),
        navigate_step(
            &script,
            &root,
            outside.path(),
            false,
            Some(("approval-000099".into(), scope.clone())),
            None,
        ),
    );
    assert_eq!(report.denial_reason.as_deref(), Some("approval_invalid"));
    assert!(!sentinel.exists());

    // A steering-invalidated approval refuses approval_invalidated.
    let clock = fixture.clock.clone();
    let version = fixture
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .unwrap()
        .version;
    fixture
        .orch
        .steer(
            PROJECT,
            TASK,
            version,
            &SteerUpdate {
                from_step: 3,
                invalidated_steps: Vec::new(),
                invalidated_approvals: vec![pending_id.clone()],
                note: None,
            },
            None,
            clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    let report = run(
        &mut fixture,
        &binding(epoch, "invalidated"),
        navigate_step(
            &script,
            &root,
            outside.path(),
            false,
            Some((pending_id, scope.clone())),
            None,
        ),
    );
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("approval_invalidated")
    );
    assert!(!sentinel.exists());

    // An approved one-time approval dispatches once and then refuses consumed.
    let id = approvals.submit(scope.clone(), None, true).unwrap();
    approvals
        .approve(&id, &scope, "owner", Some(&proof))
        .unwrap();
    let report = run(
        &mut fixture,
        &binding(epoch, "permitted"),
        navigate_step(
            &browser_worker,
            &root,
            outside.path(),
            false,
            Some((id.clone(), scope.clone())),
            None,
        ),
    );
    assert_eq!(
        report.outcome,
        BrowserOutcome::Completed,
        "{:?}",
        report.denial_reason
    );
    assert!(report.steps[0].dispatched);
    let report = run(
        &mut fixture,
        &binding(epoch, "replay"),
        navigate_step(
            &script,
            &root,
            outside.path(),
            false,
            Some((id, scope)),
            None,
        ),
    );
    assert_eq!(report.denial_reason.as_deref(), Some("approval_consumed"));
    assert!(!sentinel.exists());

    // An upload step requires a presented approval and never reaches the sink.
    let report = run(&mut fixture, &binding(epoch, "upload"), upload_step(None));
    assert_eq!(report.denial_reason.as_deref(), Some("approval_invalid"));
    assert!(!report.steps[0].dispatched);
    assert_eq!(browser.upload_count(), 0);
}

#[test]
fn over_budget_browser_and_dry_run_plans_park_and_the_approved_dispatch_runs_once() {
    for plan in ["browser", "dry_run"] {
        let mut fixture = setup();
        let epoch = fixture.epoch;
        fs::create_dir(fixture.dir.path().join("src")).unwrap();
        fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
        let (browser, approvals) = browser_fixture(fixture.dir.path());
        let outside = tempfile::NamedTempFile::new().unwrap();
        let (script, sentinel) = sentinel_worker(fixture.dir.path());
        let root = fixture.dir.path().to_path_buf();
        fixture
            .orch
            .checkpoint(
                PROJECT,
                TASK,
                &impkeeper_orchestrator::CheckpointDraft::minimal(1, "goal", "dispatch the plan"),
                fixture.clock.as_ref(),
                &Redactor::empty(),
            )
            .unwrap();
        budget(&mut fixture, 0, 0);
        let browser_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-browser-worker"));
        let dryrun_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-dryrun-worker"));

        let dispatch = |fixture: &mut Fixture,
                        task: &TaskDispatch<'_>,
                        program: &Path|
         -> (Option<String>, bool) {
            if plan == "browser" {
                let mut config =
                    browser_config(&browser, approvals.as_ref(), fixture.clock.as_ref());
                let report = fixture.orch.run_task_browser(
                    task,
                    vec![navigate_step(
                        program,
                        &root,
                        outside.path(),
                        false,
                        None,
                        None,
                    )],
                    &PolicyEngine::new(),
                    &mut config,
                    &|| false,
                    fixture.clock.as_ref(),
                    &Redactor::empty(),
                );
                (report.denial_reason, report.steps[0].dispatched)
            } else {
                let config = dry_run_config(approvals.as_ref(), fixture.clock.as_ref());
                let report = fixture.orch.run_task_dry_run(
                    task,
                    vec![read_step(program, &root, outside.path(), false, None, None)],
                    &PolicyEngine::new(),
                    &config,
                    &|| false,
                    fixture.clock.as_ref(),
                    &Redactor::empty(),
                );
                (report.denial_reason, report.steps[0].dispatched)
            }
        };
        // Over budget the plan parks the task and no worker starts.
        let task = binding(epoch, "effect");
        let (denial, dispatched) = dispatch(&mut fixture, &task, &script);
        assert_eq!(
            denial.as_deref(),
            Some("task_dispatch_impact_wait"),
            "{plan}"
        );
        assert!(!dispatched, "{plan}");
        assert!(!sentinel.exists(), "{plan}");
        assert_eq!(status(&fixture), TaskStatus::Waiting, "{plan}");

        // Approve the parked impact request, resume and claim a fresh lease.
        let store = ApprovalStore::open_durable(
            &fixture.db,
            Box::new(FixedClock::new(NOW)),
            Redactor::empty(),
        )
        .unwrap();
        let pending = store.list_pending();
        assert_eq!(pending.len(), 1, "{plan}");
        store
            .approve(&pending[0].id, &pending[0].scope, "owner", None)
            .unwrap();
        let version = fixture
            .orch
            .database()
            .get_task(PROJECT, TASK)
            .unwrap()
            .version;
        fixture
            .orch
            .resume(
                PROJECT,
                TASK,
                version,
                fixture.clock.as_ref(),
                &Redactor::empty(),
            )
            .unwrap();
        claim(&mut fixture);

        // The approved dispatch runs once; the same action id replays.
        let real_worker = if plan == "browser" {
            &browser_worker
        } else {
            &dryrun_worker
        };
        let task = binding(fixture.epoch, "effect");
        let (denial, dispatched) = dispatch(&mut fixture, &task, real_worker);
        assert_eq!(denial, None, "{plan}");
        assert!(dispatched, "{plan}");
        let (denial, dispatched) = dispatch(&mut fixture, &task, &script);
        assert_eq!(denial.as_deref(), Some("task_dispatch_replayed"), "{plan}");
        assert!(!dispatched, "{plan}");
        assert!(!sentinel.exists(), "{plan}");
    }
}

#[test]
fn a_lease_that_expires_during_a_browser_or_dry_run_run_stops_the_worker() {
    let mut fixture = setup();
    let epoch = fixture.epoch;
    fs::create_dir(fixture.dir.path().join("src")).unwrap();
    fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    let (browser, approvals) = browser_fixture(fixture.dir.path());
    let outside = tempfile::NamedTempFile::new().unwrap();
    let root = fixture.dir.path().to_path_buf();
    let browser_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-browser-worker"));
    let dryrun_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-dryrun-worker"));

    // Positive controls: the same workers complete while the lease stays valid.
    let control = {
        let mut config = browser_config(&browser, approvals.as_ref(), fixture.clock.as_ref());
        fixture.orch.run_task_browser(
            &binding(epoch, "control"),
            vec![navigate_step(
                &browser_worker,
                &root,
                outside.path(),
                false,
                None,
                None,
            )],
            &PolicyEngine::new(),
            &mut config,
            &|| false,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
    };
    assert_eq!(
        control.outcome,
        BrowserOutcome::Completed,
        "{:?}",
        control.denial_reason
    );
    let control = {
        let config = dry_run_config(approvals.as_ref(), fixture.clock.as_ref());
        fixture.orch.run_task_dry_run(
            &binding(epoch, "control-dry"),
            vec![read_step(
                &dryrun_worker,
                &root,
                outside.path(),
                false,
                None,
                None,
            )],
            &PolicyEngine::new(),
            &config,
            &|| false,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
    };
    assert_eq!(
        control.outcome,
        DryRunOutcome::Completed,
        "{:?}",
        control.denial_reason
    );

    // A lease that expires while the browser worker runs stops and reaps it.
    let hook_clock = fixture.clock.clone();
    let report = {
        let mut config = browser_config(&browser, approvals.as_ref(), fixture.clock.as_ref());
        fixture.orch.run_task_browser(
            &binding(epoch, "expires"),
            vec![navigate_step(
                &browser_worker,
                &root,
                outside.path(),
                true,
                None,
                Some(Box::new(move || hook_clock.set(NOW + 601))),
            )],
            &PolicyEngine::new(),
            &mut config,
            &|| false,
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
    };
    assert_eq!(report.outcome, BrowserOutcome::Cancelled);
    assert_eq!(report.denial_reason.as_deref(), Some("lease_expired"));
    assert_eq!(report.steps[0].worker_started, Some(true));
    assert_eq!(report.steps[0].worker_stopped, Some(true));
    assert!(report.steps[0].evidence.is_none());
    assert!(report.events.contains(&"cancelled"));

    // A lease that expires while the dry-run worker runs stops and reaps it.
    let mut fixture = setup();
    let epoch = fixture.epoch;
    fs::create_dir(fixture.dir.path().join("src")).unwrap();
    fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    let (_browser, approvals) = browser_fixture(fixture.dir.path());
    let outside = tempfile::NamedTempFile::new().unwrap();
    let root = fixture.dir.path().to_path_buf();
    let hook_clock = fixture.clock.clone();
    let config = dry_run_config(approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_dry_run(
        &binding(epoch, "expires-dry"),
        vec![read_step(
            &dryrun_worker,
            &root,
            outside.path(),
            true,
            None,
            Some(Box::new(move || hook_clock.set(NOW + 601))),
        )],
        &PolicyEngine::new(),
        &config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(report.outcome, DryRunOutcome::Cancelled);
    assert_eq!(report.denial_reason.as_deref(), Some("lease_expired"));
    assert_eq!(report.steps[0].worker_started, Some(true));
    assert_eq!(report.steps[0].worker_stopped, Some(true));
    assert!(report.steps[0].evidence.is_none());
    assert!(report.events.contains(&"cancelled"));
}

#[test]
fn unbound_calls_carry_no_task_scope_and_invalid_bindings_refuse() {
    let mut fixture = setup();
    let epoch = fixture.epoch;
    fs::create_dir(fixture.dir.path().join("src")).unwrap();
    fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    let (browser, approvals) = browser_fixture(fixture.dir.path());
    let outside = tempfile::NamedTempFile::new().unwrap();
    let root = fixture.dir.path().to_path_buf();
    let browser_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-browser-worker"));
    let dryrun_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-dryrun-worker"));

    // An empty step binding refuses task_dispatch_invalid on both paths.
    let empty = TaskDispatch {
        steps: &[],
        ..binding(epoch, "empty")
    };
    let mut config = browser_config(&browser, approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_browser(
        &empty,
        vec![navigate_step(
            &browser_worker,
            &root,
            outside.path(),
            false,
            None,
            None,
        )],
        &PolicyEngine::new(),
        &mut config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("task_dispatch_invalid")
    );
    assert!(!report.steps[0].dispatched);
    let config = dry_run_config(approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_dry_run(
        &empty,
        vec![read_step(
            &dryrun_worker,
            &root,
            outside.path(),
            false,
            None,
            None,
        )],
        &PolicyEngine::new(),
        &config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("task_dispatch_invalid")
    );
    assert!(!report.steps[0].dispatched);

    // A task without a lease refuses lease_not_found on both paths.
    fixture
        .orch
        .database_mut()
        .create_task(
            PROJECT,
            "task-b",
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    let unleased = TaskDispatch {
        task_id: "task-b",
        ..binding(epoch, "unleased")
    };
    let mut config = browser_config(&browser, approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_browser(
        &unleased,
        vec![navigate_step(
            &browser_worker,
            &root,
            outside.path(),
            false,
            None,
            None,
        )],
        &PolicyEngine::new(),
        &mut config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(report.denial_reason.as_deref(), Some("lease_not_found"));
    let config = dry_run_config(approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_dry_run(
        &unleased,
        vec![read_step(
            &dryrun_worker,
            &root,
            outside.path(),
            false,
            None,
            None,
        )],
        &PolicyEngine::new(),
        &config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(report.denial_reason.as_deref(), Some("lease_not_found"));

    // Under an active emergency stop the task-scoped calls refuse, while the
    // unbound policy-only runtime entry points carry no task id or lease proof
    // and still dispatch their fixture plan.
    fixture
        .orch
        .activate_emergency_stop("owner", None, fixture.clock.as_ref())
        .unwrap();
    let mut config = browser_config(&browser, approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_browser(
        &binding(epoch, "stopped"),
        vec![navigate_step(
            &browser_worker,
            &root,
            outside.path(),
            false,
            None,
            None,
        )],
        &PolicyEngine::new(),
        &mut config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("emergency_stop_active")
    );
    assert!(!report.steps[0].dispatched);
    let unbound = {
        let mut config = browser_config(&browser, approvals.as_ref(), fixture.clock.as_ref());
        run_browser(
            vec![navigate_step(
                &browser_worker,
                &root,
                outside.path(),
                false,
                None,
                None,
            )],
            &PolicyEngine::new(),
            &mut config,
            &|| false,
        )
    };
    assert_eq!(
        unbound.outcome,
        BrowserOutcome::Completed,
        "{:?}",
        unbound.denial_reason
    );
    let unbound = {
        let config = dry_run_config(approvals.as_ref(), fixture.clock.as_ref());
        run_dry_run(
            vec![read_step(
                &dryrun_worker,
                &root,
                outside.path(),
                false,
                None,
                None,
            )],
            &PolicyEngine::new(),
            &config,
            &|| false,
        )
    };
    assert_eq!(
        unbound.outcome,
        DryRunOutcome::Completed,
        "{:?}",
        unbound.denial_reason
    );
}

#[test]
fn upload_without_approval_keeps_stop_and_lease_label_precedence() {
    // Under an active emergency stop the upload refuses the stop label, not
    // approval_invalid, and the sink stays empty.
    let mut fixture = setup();
    let epoch = fixture.epoch;
    let (browser, approvals) = browser_fixture(fixture.dir.path());
    fixture
        .orch
        .activate_emergency_stop("owner", None, fixture.clock.as_ref())
        .unwrap();
    let mut config = browser_config(&browser, approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_browser(
        &binding(epoch, "upload-stop"),
        vec![upload_step(None)],
        &PolicyEngine::new(),
        &mut config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(report.outcome, BrowserOutcome::ToolDenied);
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("emergency_stop_active")
    );
    assert!(!report.steps[0].dispatched);
    assert_eq!(browser.upload_count(), 0);
    assert_eq!(count_rows(&fixture, "task_impact_ledger"), 0);

    // With an expired lease the same upload refuses lease_expired.
    let mut expired = setup();
    let expired_epoch = expired.epoch;
    let (browser, approvals) = browser_fixture(expired.dir.path());
    let clock = expired.clock.clone();
    clock.set(NOW + 600);
    let mut config = browser_config(&browser, approvals.as_ref(), clock.as_ref());
    let report = expired.orch.run_task_browser(
        &binding(expired_epoch, "upload-expired"),
        vec![upload_step(None)],
        &PolicyEngine::new(),
        &mut config,
        &|| false,
        clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(report.outcome, BrowserOutcome::ToolDenied);
    assert_eq!(report.denial_reason.as_deref(), Some("lease_expired"));
    assert!(!report.steps[0].dispatched);
    assert_eq!(browser.upload_count(), 0);
    assert_eq!(count_rows(&expired, "task_impact_ledger"), 0);
}

#[test]
fn unreadable_or_unknown_autonomy_refuses_browser_and_dry_run_dispatch() {
    let mut fixture = setup();
    let epoch = fixture.epoch;
    fs::create_dir(fixture.dir.path().join("src")).unwrap();
    fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    let (browser, approvals) = browser_fixture(fixture.dir.path());
    let outside = tempfile::NamedTempFile::new().unwrap();
    let (script, sentinel) = sentinel_worker(fixture.dir.path());
    let root = fixture.dir.path().to_path_buf();
    register_project(&mut fixture, "developer");

    // An unknown stored effective autonomy level refuses both paths before
    // any gate, approval, budget or spawn.
    let connection = rusqlite::Connection::open(&fixture.db).unwrap();
    connection
        .execute_batch("PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    connection
        .execute(
            "INSERT INTO autonomy_overrides (scope, slug, level, updated_at)
             VALUES ('project', ?1, 'root', ?2)",
            rusqlite::params![PROJECT, NOW],
        )
        .unwrap();
    drop(connection);
    let mut config = browser_config(&browser, approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_browser(
        &binding(epoch, "unknown-browser"),
        vec![navigate_step(
            &script,
            &root,
            outside.path(),
            false,
            None,
            None,
        )],
        &PolicyEngine::new(),
        &mut config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(report.outcome, BrowserOutcome::ToolDenied);
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("autonomy_unavailable")
    );
    assert_eq!(report.events, vec!["step_denied", "tool_denied"]);
    assert!(!report.steps[0].dispatched);
    let config = dry_run_config(approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_dry_run(
        &binding(epoch, "unknown-dry"),
        vec![read_step(&script, &root, outside.path(), false, None, None)],
        &PolicyEngine::new(),
        &config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(report.outcome, DryRunOutcome::ToolDenied);
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("autonomy_unavailable")
    );
    assert_eq!(report.events, vec!["step_denied", "tool_denied"]);
    assert!(!report.steps[0].dispatched);
    assert!(!sentinel.exists());
    assert_eq!(count_rows(&fixture, "task_impact_ledger"), 0);

    // A missing override table makes the state unreadable and refuses too,
    // before cancellation and an active emergency stop.
    let mut missing = setup();
    let missing_epoch = missing.epoch;
    fs::create_dir(missing.dir.path().join("src")).unwrap();
    fs::write(missing.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    let (browser, approvals) = browser_fixture(missing.dir.path());
    let outside = tempfile::NamedTempFile::new().unwrap();
    let (script, sentinel) = sentinel_worker(missing.dir.path());
    let root = missing.dir.path().to_path_buf();
    register_project(&mut missing, "developer");
    missing
        .orch
        .activate_emergency_stop("owner", None, missing.clock.as_ref())
        .unwrap();
    rusqlite::Connection::open(&missing.db)
        .unwrap()
        .execute_batch("DROP TABLE autonomy_overrides")
        .unwrap();
    let mut config = browser_config(&browser, approvals.as_ref(), missing.clock.as_ref());
    let report = missing.orch.run_task_browser(
        &binding(missing_epoch, "missing-browser"),
        vec![navigate_step(
            &script,
            &root,
            outside.path(),
            false,
            None,
            None,
        )],
        &PolicyEngine::new(),
        &mut config,
        &|| true,
        missing.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(report.outcome, BrowserOutcome::ToolDenied);
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("autonomy_unavailable")
    );
    assert!(!report.steps[0].dispatched);
    let config = dry_run_config(approvals.as_ref(), missing.clock.as_ref());
    let report = missing.orch.run_task_dry_run(
        &binding(missing_epoch, "missing-dry"),
        vec![read_step(&script, &root, outside.path(), false, None, None)],
        &PolicyEngine::new(),
        &config,
        &|| true,
        missing.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(report.outcome, DryRunOutcome::ToolDenied);
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("autonomy_unavailable")
    );
    assert!(!report.steps[0].dispatched);
    assert!(!sentinel.exists());
}

#[test]
fn multi_step_plans_admit_distinct_steps_and_upload_declares_external_effect() {
    let mut fixture = setup();
    let epoch = fixture.epoch;
    fs::create_dir(fixture.dir.path().join("src")).unwrap();
    fs::write(fixture.dir.path().join("src/lib.rs"), SOURCE).unwrap();
    let (browser, approvals) = browser_fixture(fixture.dir.path());
    let outside = tempfile::NamedTempFile::new().unwrap();
    let root = fixture.dir.path().to_path_buf();
    budget(&mut fixture, 8, 8);
    let browser_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-browser-worker"));
    let dryrun_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-dryrun-worker"));

    // A two-step browser plan admits one committed action per step.
    let mut config = browser_config(&browser, approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_browser(
        &binding(epoch, "multi-browser"),
        vec![
            navigate_step(&browser_worker, &root, outside.path(), false, None, None),
            navigate_step(&browser_worker, &root, outside.path(), false, None, None),
        ],
        &PolicyEngine::new(),
        &mut config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(
        report.outcome,
        BrowserOutcome::Completed,
        "{:?}",
        report.denial_reason
    );
    assert_eq!(report.steps.len(), 2);
    assert!(report.steps.iter().all(|step| step.dispatched));
    let ledger = fixture.orch.list_impact_ledger(PROJECT, TASK).unwrap();
    let rows: Vec<_> = ledger
        .iter()
        .filter(|row| row.action_id.starts_with("browser_navigate:multi-browser:"))
        .collect();
    assert_eq!(rows.len(), 2);
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(
            row.action_id,
            format!("browser_navigate:multi-browser:s{index}")
        );
        assert_eq!(row.impact_kind, "target");
        assert_eq!(row.impact_value, "browser:bank.test");
        assert_eq!(row.state, "committed");
    }

    // A two-step dry-run plan admits one committed action per step too.
    let config = dry_run_config(approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_dry_run(
        &binding(epoch, "multi-dry"),
        vec![
            read_step(&dryrun_worker, &root, outside.path(), false, None, None),
            read_step(&dryrun_worker, &root, outside.path(), false, None, None),
        ],
        &PolicyEngine::new(),
        &config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(
        report.outcome,
        DryRunOutcome::Completed,
        "{:?}",
        report.denial_reason
    );
    assert_eq!(report.steps.len(), 2);
    assert!(report.steps.iter().all(|step| step.dispatched));
    let ledger = fixture.orch.list_impact_ledger(PROJECT, TASK).unwrap();
    let rows: Vec<_> = ledger
        .iter()
        .filter(|row| row.action_id.starts_with("read_file:multi-dry:"))
        .collect();
    assert_eq!(rows.len(), 2);
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.action_id, format!("read_file:multi-dry:s{index}"));
        assert_eq!(row.impact_kind, "target");
        assert_eq!(row.impact_value, "dry_run:read_file");
        assert_eq!(row.state, "committed");
    }

    // An approved upload admits once with external_effect: true and the
    // browser:<host> target, then consumes the one-time approval.
    let upload_scope = ApprovalScope {
        project_id: PROJECT.into(),
        task_id: TASK.into(),
        tool: "browser".into(),
        operation: "browser_upload".into(),
        target: BROWSER_HOST.into(),
        parameters: json!({"file": "notes.txt"}),
        credential_scope: Vec::new(),
        risk: RiskTier::R0Observe,
    };
    let id = approvals.submit(upload_scope.clone(), None, true).unwrap();
    let proof = OwnerProof::from_authenticated_session(
        &reject_model_authority("owner").unwrap(),
        "test-session",
        NOW,
    );
    approvals
        .approve(&id, &upload_scope, "owner", Some(&proof))
        .unwrap();
    let mut config = browser_config(&browser, approvals.as_ref(), fixture.clock.as_ref());
    let report = fixture.orch.run_task_browser(
        &binding(epoch, "upload-ok"),
        vec![upload_step(Some((id, upload_scope)))],
        &PolicyEngine::new(),
        &mut config,
        &|| false,
        fixture.clock.as_ref(),
        &Redactor::empty(),
    );
    assert_eq!(
        report.outcome,
        BrowserOutcome::Completed,
        "{:?}",
        report.denial_reason
    );
    assert!(report.steps[0].dispatched);
    assert_eq!(browser.upload_count(), 1);
    let ledger = fixture.orch.list_impact_ledger(PROJECT, TASK).unwrap();
    let rows: Vec<_> = ledger
        .iter()
        .filter(|row| row.action_id == "browser_upload:upload-ok:s0")
        .collect();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|row| {
        row.impact_kind == "target"
            && row.impact_value == "browser:bank.test"
            && row.state == "committed"
    }));
    assert!(rows.iter().any(|row| {
        row.impact_kind == "external_effect"
            && row.impact_value == "browser_upload:upload-ok:s0"
            && row.state == "committed"
    }));
}
