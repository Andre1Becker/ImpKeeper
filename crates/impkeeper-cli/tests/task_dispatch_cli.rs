//! Beta B3 continued (ADR 0224): `impkeeper task-dispatch
//! shell|extension-worker|extension-mcp-call` production caller fixtures over
//! a temporary SQLite database and the sandboxed fixture binaries. Every
//! refusal has a permitted control that produces the guarded effect.

mod support;

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_orchestrator::approval::{
    ExtensionApprovalBinding, McpCallApprovalInput, McpRegisterApprovalInput,
    WorkerRunApprovalInput, activation_approval_binding, mcp_call_approval_binding,
    mcp_register_approval_binding, review_approval_binding, worker_run_approval_binding,
};
use impkeeper_orchestrator::{
    CheckpointDraft, ExtensionActivationRequest, ExtensionAuthority, ExtensionInstallRequest,
    ExtensionKey, ExtensionMcpRegisterRequest, ExtensionReviewRequest, InstallScope, InstallTarget,
    Orchestrator, ScopeRef, SteerUpdate, WorkerInput, canonical_json, content_sha256,
    extension_approval_scope, parse_package_snapshot, worker_input_digest,
};
use impkeeper_runtime::shell::SHELL_TOOL;
use impkeeper_security::approvals::{
    ApprovalScope, ApprovalStore, OwnerProof, reject_model_authority,
};
use impkeeper_security::policy::RiskTier;
use impkeeper_storage::autonomy::AutonomyScope;
use impkeeper_storage::registry::{AgentProfileDraft, ProjectDraft};
use serde_json::{Value, json};

const PROJECT: &str = "project-alpha";
const TASK: &str = "task-a";
const SOURCE: &str = "pub fn answer() -> u32 {\n    return 42;\n}\n";
const BUDGET_JSON: &str =
    r#"{"max_changed_files":0,"max_external_effects":0,"max_distinct_targets":0}"#;

struct Fixture {
    dir: tempfile::TempDir,
    db: PathBuf,
    root: PathBuf,
    probe: PathBuf,
    now: i64,
    epoch: u32,
}

impl Fixture {
    fn new() -> Self {
        Self::with_clock_shift(0)
    }

    fn with_clock_shift(claim_shift: i64) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("dispatch.sqlite");
        let root = dir.path().join("worktree");
        fs::create_dir_all(root.join("src")).expect("root");
        fs::write(root.join("src/lib.rs"), SOURCE).expect("source");
        fs::create_dir_all(root.join("pages")).expect("pages");
        fs::write(
            root.join("pages/bank.json"),
            json!({"host": "bank.test", "title": "Account overview", "text": "Account overview"})
                .to_string(),
        )
        .expect("page");
        let probe = dir.path().join("outside.txt");
        fs::write(&probe, b"outside").expect("probe");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_secs() as i64;
        let claim_clock = FixedClock::new(now + claim_shift);
        let mut orch =
            Orchestrator::open(&db, &claim_clock, &mut DeterministicRandom::new(5)).expect("open");
        support::activation::activate_orchestrator(&mut orch);
        orch.database_mut()
            .create_task(PROJECT, TASK, &claim_clock, &Redactor::empty())
            .expect("task");
        let claimed = orch
            .claim_next(PROJECT, "worker", 600, &claim_clock, &Redactor::empty())
            .expect("claim")
            .expect("claimed");
        drop(orch);
        Self {
            dir,
            db,
            root,
            probe,
            now,
            epoch: claimed.lease.lease_epoch,
        }
    }

    fn db_str(&self) -> String {
        self.db.display().to_string()
    }

    fn dir_str(&self) -> String {
        self.dir.path().display().to_string()
    }

    fn root_str(&self) -> String {
        self.root.display().to_string()
    }

    fn clock(&self) -> FixedClock {
        FixedClock::new(self.now)
    }

    fn orch(&self) -> Orchestrator {
        let clock = self.clock();
        Orchestrator::open(&self.db, &clock, &mut DeterministicRandom::new(9)).expect("reopen")
    }

    fn store(&self) -> ApprovalStore {
        ApprovalStore::open_durable(&self.db, Box::new(self.clock()), Redactor::empty())
            .expect("durable approvals")
    }

    fn count(&self, table: &str) -> i64 {
        rusqlite::Connection::open(&self.db)
            .expect("raw db")
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("count")
    }

    fn approval_id(&self, binding: &ExtensionApprovalBinding) -> String {
        let store = self.store();
        let scope = extension_approval_scope(binding);
        let id = store.submit(scope.clone(), None, false).expect("submit");
        let principal = reject_model_authority("owner").unwrap();
        let proof = OwnerProof::from_authenticated_session(&principal, "test-session", self.now);
        store
            .approve(&id, &scope, "owner", Some(&proof))
            .expect("approve");
        id
    }

    fn shell_approval_id(&self) -> String {
        let store = self.store();
        let scope = ApprovalScope {
            project_id: PROJECT.into(),
            task_id: TASK.into(),
            tool: SHELL_TOOL.into(),
            operation: SHELL_TOOL.into(),
            target: "fixture-status".into(),
            parameters: json!({"command": "fixture-status", "args": []}),
            credential_scope: vec![],
            risk: RiskTier::R1Low,
        };
        let id = store.submit(scope.clone(), None, true).expect("submit");
        let principal = reject_model_authority("owner").unwrap();
        let proof = OwnerProof::from_authenticated_session(&principal, "test-session", self.now);
        store
            .approve(&id, &scope, "owner", Some(&proof))
            .expect("approve");
        id
    }

    fn key<'a>(id: &'a str) -> ExtensionKey<'a> {
        ExtensionKey {
            scope: InstallScope::Project,
            extension_id: id,
            version: "0.1.0",
        }
    }

    fn activate(&self, fixture_json: &str, id: &str) -> String {
        let mut orch = self.orch();
        let clock = self.clock();
        let redactor = Redactor::empty();
        let snapshot = parse_package_snapshot(fixture_json).expect("snapshot");
        orch.install_extension_package(
            &ExtensionInstallRequest {
                target: InstallTarget::Project(PROJECT),
                snapshot: &snapshot,
                actor: "owner",
            },
            &clock,
            &redactor,
        )
        .expect("install");
        let digest = orch
            .get_extension_install(PROJECT, &Self::key(id))
            .expect("install record")
            .permission_digest;
        let review = self.approval_id(&review_approval_binding(
            PROJECT, id, "0.1.0", "project", &digest,
        ));
        let activation = self.approval_id(&activation_approval_binding(
            PROJECT, id, "0.1.0", "project", "project", PROJECT, &digest,
        ));
        let store = self.store();
        let authority = ExtensionAuthority::new(&store);
        orch.review_extension_permissions(
            &ExtensionReviewRequest {
                project_id: PROJECT,
                key: Self::key(id),
                permission_digest: &digest,
                approval_ref: &review,
                actor: "owner",
            },
            &authority,
            &clock,
            &redactor,
        )
        .expect("review");
        orch.activate_extension(
            &ExtensionActivationRequest {
                project_id: PROJECT,
                key: Self::key(id),
                scope: ScopeRef::project(PROJECT),
                approval_ref: Some(&activation),
                actor: "owner",
            },
            &authority,
            &clock,
            &redactor,
        )
        .expect("activate");
        digest
    }

    fn worker_digest(&self) -> String {
        self.activate(
            include_str!("../../../fixtures/extensions/tool_alpha_worker.json"),
            "alpha-runner",
        )
    }

    fn worker_approval(&self, digest: &str) -> String {
        let inputs: Vec<WorkerInput> = Vec::new();
        self.approval_id(&worker_run_approval_binding(WorkerRunApprovalInput {
            project_id: PROJECT,
            extension_id: "alpha-runner",
            version: "0.1.0",
            install_scope: "project",
            scope_kind: "project",
            scope_id: PROJECT,
            permission_digest: digest,
            entry_point_kind: "executable",
            entry_point_path: "bin/run",
            input_digest: &worker_input_digest(&inputs),
            env_names: &[],
            credential_names: &[],
            config_keys: &[],
            timeout_seconds: 30,
        }))
    }

    fn mcp_digest(&self) -> String {
        self.activate(
            include_str!("../../../fixtures/extensions/mcp_alpha.json"),
            "alpha-mcp",
        )
    }

    fn register_mcp(&self, kind: &str, reference: &str) -> String {
        let mut orch = self.orch();
        let clock = self.clock();
        let approval = self.approval_id(&mcp_register_approval_binding(McpRegisterApprovalInput {
            project_id: PROJECT,
            extension_id: "alpha-mcp",
            version: "0.1.0",
            install_scope: "project",
            server_id: "alpha-mcp",
            transport_kind: kind,
            transport_ref: reference,
            timeout_seconds: 10,
        }));
        let store = self.store();
        orch.register_extension_mcp_server(
            &ExtensionMcpRegisterRequest {
                project_id: PROJECT,
                key: Self::key("alpha-mcp"),
                actor: "owner",
                approval_ref: &approval,
                transport_kind: kind,
                transport_ref: reference,
                timeout_seconds: 10,
            },
            &ExtensionAuthority::new(&store),
            &clock,
            &Redactor::empty(),
        )
        .expect("register mcp");
        approval
    }

    fn mcp_call_approval(&self, digest: &str, kind: &str, reference: &str) -> String {
        let arguments = r#"{"project":"alpha"}"#;
        let parsed: Value = serde_json::from_str(arguments).unwrap();
        self.approval_id(&mcp_call_approval_binding(McpCallApprovalInput {
            project_id: PROJECT,
            extension_id: "alpha-mcp",
            version: "0.1.0",
            install_scope: "project",
            permission_digest: digest,
            server_id: "alpha-mcp",
            transport_kind: kind,
            transport_ref: reference,
            timeout_seconds: 10,
            tool_name: "report_lookup",
            arguments_digest: &content_sha256(canonical_json(&parsed).as_bytes()),
        }))
    }

    fn steer(&self, invalidated_steps: Vec<i64>, invalidated_approvals: Vec<String>) {
        let clock = FixedClock::new(self.now);
        let mut orch = self.orch();
        let version = orch.database().get_task(PROJECT, TASK).unwrap().version;
        orch.steer(
            PROJECT,
            TASK,
            version,
            &SteerUpdate {
                from_step: 1,
                invalidated_steps,
                invalidated_approvals,
                note: None,
            },
            None,
            &clock,
            &Redactor::empty(),
        )
        .expect("steer");
    }

    fn register_project(&self, level: &str) {
        let mut database = impkeeper_storage::Database::open(&self.db).expect("open db");
        database
            .create_agent_profile(
                &AgentProfileDraft {
                    name: "Helper".into(),
                    slug: Some("helper".into()),
                    instructions: None,
                    preferred_model: None,
                    autonomy_level: Some(level.into()),
                },
                self.now,
            )
            .expect("profile");
        database
            .create_project(
                &ProjectDraft {
                    name: "Alpha".into(),
                    slug: Some(PROJECT.into()),
                    root: self.root_str(),
                    policy_preset: "standard".into(),
                    agent_profile: "helper".into(),
                    adopt: true,
                    indexing: None,
                },
                self.now,
                &[],
            )
            .expect("project");
    }

    fn set_override(&self, level: Option<&str>) {
        let mut database = impkeeper_storage::Database::open(&self.db).expect("open db");
        let previous = database
            .autonomy_override(AutonomyScope::Project, PROJECT)
            .expect("override")
            .level;
        database
            .set_autonomy_override(AutonomyScope::Project, PROJECT, level, previous, self.now)
            .expect("set override");
    }

    fn sentinel_worker(&self) -> (PathBuf, PathBuf) {
        let sentinel = self.dir.path().join("spawned");
        let script = self.dir.path().join("touch-sentinel.sh");
        fs::write(
            &script,
            format!("#!/bin/sh\ntouch '{}'\n", sentinel.display()),
        )
        .expect("script");
        let mut permissions = fs::metadata(&script).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&script, permissions).unwrap();
        (script, sentinel)
    }

    fn scope_args(&self, steps: &str, action_id: &str, epoch: u32) -> Vec<String> {
        vec![
            "--db".into(),
            self.db_str(),
            "--project".into(),
            PROJECT.into(),
            "--task".into(),
            TASK.into(),
            "--owner".into(),
            "worker".into(),
            "--lease-epoch".into(),
            epoch.to_string(),
            "--steps".into(),
            steps.into(),
            "--action-id".into(),
            action_id.into(),
        ]
    }

    fn shell_args(&self, program: &Path, steps: &str, action_id: &str, epoch: u32) -> Vec<String> {
        let mut args = vec!["task-dispatch".into(), "shell".into()];
        args.extend(self.scope_args(steps, action_id, epoch));
        args.extend([
            "--worker-program".into(),
            program.display().to_string(),
            "--project-root".into(),
            self.root_str(),
            "--outside-probe".into(),
            self.probe.display().to_string(),
            "--command".into(),
            "fixture-status".into(),
            "--isolation-satisfied".into(),
        ]);
        args
    }

    fn worker_args(
        &self,
        program: &Path,
        approval_ref: &str,
        steps: &str,
        action_id: &str,
        epoch: u32,
    ) -> Vec<String> {
        let mut args = vec!["task-dispatch".into(), "extension-worker".into()];
        args.extend(self.scope_args(steps, action_id, epoch));
        args.extend([
            "--extension".into(),
            "alpha-runner".into(),
            "--version".into(),
            "0.1.0".into(),
            "--approval-ref".into(),
            approval_ref.into(),
            "--entry-point".into(),
            "bin/run".into(),
            "--project-root".into(),
            self.dir_str(),
            "--worker-program".into(),
            program.display().to_string(),
        ]);
        args
    }

    fn browser_args(
        &self,
        program: &Path,
        steps: &str,
        action_id: &str,
        epoch: u32,
    ) -> Vec<String> {
        let mut args = vec!["task-dispatch".into(), "browser".into()];
        args.extend(self.scope_args(steps, action_id, epoch));
        args.extend([
            "--worker-program".into(),
            program.display().to_string(),
            "--project-root".into(),
            self.root_str(),
            "--outside-probe".into(),
            self.probe.display().to_string(),
            "--host".into(),
            "bank.test".into(),
            "--page".into(),
            "pages/bank.json".into(),
            "--downloads".into(),
            self.dir.path().join("downloads").display().to_string(),
            "--isolation-satisfied".into(),
        ]);
        args
    }

    fn dry_run_args(
        &self,
        program: &Path,
        steps: &str,
        action_id: &str,
        epoch: u32,
    ) -> Vec<String> {
        let mut args = vec!["task-dispatch".into(), "dry-run".into()];
        args.extend(self.scope_args(steps, action_id, epoch));
        args.extend([
            "--worker-program".into(),
            program.display().to_string(),
            "--project-root".into(),
            self.root_str(),
            "--outside-probe".into(),
            self.probe.display().to_string(),
            "--operation".into(),
            "read_file".into(),
            "--mode".into(),
            "read".into(),
            "--file".into(),
            "src/lib.rs".into(),
            "--isolation-satisfied".into(),
        ]);
        args
    }

    fn mcp_args(
        &self,
        approval_ref: &str,
        steps: &str,
        action_id: &str,
        epoch: u32,
    ) -> Vec<String> {
        let mut args = vec!["task-dispatch".into(), "extension-mcp-call".into()];
        args.extend(self.scope_args(steps, action_id, epoch));
        args.extend([
            "--server-id".into(),
            "alpha-mcp".into(),
            "--approval-ref".into(),
            approval_ref.into(),
            "--tool-name".into(),
            "report_lookup".into(),
            "--arguments".into(),
            r#"{"project":"alpha"}"#.into(),
        ]);
        args
    }
}

fn run(args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .args(args)
        .output()
        .expect("run impkeeper")
}

fn json_stdout(out: &Output) -> Value {
    assert!(
        out.status.success(),
        "command failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("JSON stdout")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn assert_refused(out: &Output, label: &str) {
    assert!(
        !out.status.success(),
        "expected refusal {label}, got success: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(
        stderr(out).contains(&format!("task-dispatch refused: {label}")),
        "expected {label}, stderr: {}",
        stderr(out)
    );
}

struct HttpServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    steer: Arc<AtomicBool>,
    oversize: Arc<AtomicBool>,
    requests: Arc<std::sync::Mutex<Vec<String>>>,
    heads: Arc<std::sync::Mutex<Vec<String>>>,
    calls: Arc<AtomicUsize>,
    handle: Option<JoinHandle<()>>,
}

impl HttpServer {
    fn start(db: PathBuf, now: i64) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("addr");
        let stop = Arc::new(AtomicBool::new(false));
        let steer = Arc::new(AtomicBool::new(false));
        let oversize = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        let heads = Arc::new(std::sync::Mutex::new(Vec::new()));
        let calls = Arc::new(AtomicUsize::new(0));
        let thread_stop = stop.clone();
        let thread_steer = steer.clone();
        let thread_oversize = oversize.clone();
        let thread_requests = requests.clone();
        let thread_heads = heads.clone();
        let thread_calls = calls.clone();
        let handle = std::thread::spawn(move || {
            loop {
                let (mut stream, _) = listener.accept().expect("accept");
                if thread_stop.load(Ordering::SeqCst) {
                    break;
                }
                let Some((head, request)) = read_http_request(&mut stream) else {
                    break;
                };
                thread_heads.lock().unwrap().push(head);
                if thread_oversize.load(Ordering::SeqCst) {
                    let response = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100000\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(response.as_bytes());
                    let _ = stream.flush();
                    continue;
                }
                let method = request["method"].as_str().unwrap_or_default().to_string();
                thread_requests.lock().unwrap().push(method.clone());
                let result = match method.as_str() {
                    "server/discover" => json!({
                        "resultType": "complete",
                        "supportedVersions": ["2026-07-28"],
                        "capabilities": {"tools": {}},
                    }),
                    "tools/list" => {
                        if thread_steer.load(Ordering::SeqCst) {
                            let clock = FixedClock::new(now);
                            let mut orch =
                                Orchestrator::open(&db, &clock, &mut DeterministicRandom::new(11))
                                    .expect("steer open");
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
                                &clock,
                                &Redactor::empty(),
                            )
                            .expect("late steer");
                        }
                        json!({"resultType": "complete", "tools": [{
                            "name": "report_lookup",
                            "inputSchema": {
                                "type": "object",
                                "properties": {"project": {"type": "string"}},
                            },
                        }]})
                    }
                    "tools/call" => {
                        thread_calls.fetch_add(1, Ordering::SeqCst);
                        json!({"resultType": "complete", "content": [], "isError": false})
                    }
                    other => panic!("unexpected method {other}"),
                };
                let body = json!({
                    "jsonrpc": "2.0",
                    "id": request["id"],
                    "result": result,
                })
                .to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        Self {
            addr,
            stop,
            steer,
            oversize,
            requests,
            heads,
            calls,
            handle: Some(handle),
        }
    }

    fn set_steer(&self, steer: bool) {
        self.steer.store(steer, Ordering::SeqCst);
    }

    fn set_oversize(&self, oversize: bool) {
        self.oversize.store(oversize, Ordering::SeqCst);
    }

    fn reference(&self) -> String {
        format!("http://{}/mcp", self.addr)
    }

    fn stop(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_http_request(stream: &mut TcpStream) -> Option<(String, Value)> {
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .ok()?;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        if let Some(split) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buffer[..split]).into_owned();
            let length = head
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            let start = split + 4;
            while buffer.len() < start + length {
                let n = stream.read(&mut chunk).ok()?;
                if n == 0 {
                    break;
                }
                buffer.extend_from_slice(&chunk[..n]);
            }
            let body = buffer.get(start..start + length)?;
            return Some((head, serde_json::from_slice(body).ok()?));
        }
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..n]);
    }
}

#[test]
fn refusals_through_the_cli_yield_fixed_labels_and_zero_effect() {
    // Positive sentinel control: the sentinel worker does run when the command
    // is permitted, so an absent sentinel after a refusal is non-vacuous.
    let f = Fixture::new();
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    let positive = run(&f.shell_args(&script, "1", "sentinel-control", f.epoch));
    assert_refused(&positive, "shell_failed");
    assert!(sentinel.exists());

    // Stale lease on the shell path: the sentinel worker must not start.
    let f = Fixture::new();
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    let stale = run(&f.shell_args(&script, "1,2", "stale", f.epoch + 1));
    assert_refused(&stale, "stale_lease");
    assert!(!sentinel.exists());

    // Steering-invalidated step refuses shell, extension worker and MCP call
    // before any process or server start.
    let f = Fixture::new();
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    let worker_digest = f.worker_digest();
    let worker_approval = f.worker_approval(&worker_digest);
    let mcp_digest = f.mcp_digest();
    let reference = "impkeeper-mcp-fixture-server";
    f.register_mcp("stdio", reference);
    let mcp_approval = f.mcp_call_approval(&mcp_digest, "stdio", reference);
    f.steer(vec![2], Vec::new());

    let shell = run(&f.shell_args(&script, "1,2", "steer-shell", f.epoch));
    assert_refused(&shell, "steering_invalidated");
    assert!(!sentinel.exists());
    let worker = run(&f.worker_args(&script, &worker_approval, "1,2", "steer-worker", f.epoch));
    assert_refused(&worker, "steering_invalidated");
    assert!(!sentinel.exists());
    assert_eq!(f.count("extension_worker_runs"), 0);
    let mut mcp = f.mcp_args(&mcp_approval, "1,2", "steer-mcp", f.epoch);
    let log = f.dir.path().join("mcp.log");
    mcp.extend([
        "--mcp-program".into(),
        env!("CARGO_BIN_EXE_impkeeper-mcp-fixture-server").into(),
        "--project-root".into(),
        f.dir_str(),
        "--mcp-arg".into(),
        "--mode".into(),
        "--mcp-arg".into(),
        "normal".into(),
        "--mcp-arg".into(),
        "--project-root".into(),
        "--mcp-arg".into(),
        f.dir_str(),
        "--mcp-arg".into(),
        "--log".into(),
        "--mcp-arg".into(),
        log.display().to_string(),
    ]);
    let mcp = run(&mcp);
    assert_refused(&mcp, "steering_invalidated");
    assert!(!log.exists());

    // A steering record invalidating the presented shell approval refuses it.
    let f = Fixture::new();
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    let approval_id = f.shell_approval_id();
    f.steer(Vec::new(), vec![approval_id.clone()]);
    let mut approved = f.shell_args(&script, "1", "approval-invalidated", f.epoch);
    approved.extend(["--approval-id".into(), approval_id]);
    let out = run(&approved);
    assert_refused(&out, "approval_invalidated");
    assert!(!sentinel.exists());

    // Expired lease refuses without a start.
    let f = Fixture::with_clock_shift(-601);
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    let out = run(&f.shell_args(&script, "1", "expired", f.epoch));
    assert_refused(&out, "lease_expired");
    assert!(!sentinel.exists());

    // Emergency stop refuses the shell dispatch without a start.
    let f = Fixture::new();
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    let clock = f.clock();
    f.orch()
        .activate_emergency_stop("owner", None, &clock)
        .expect("stop");
    let out = run(&f.shell_args(&script, "1", "stopped", f.epoch));
    assert_refused(&out, "emergency_stop_active");
    assert!(!sentinel.exists());

    // A missing approval id refuses approval_invalid, but the gate's stop,
    // lease and steering labels keep precedence without a start.
    let f = Fixture::new();
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    let mut missing = f.shell_args(&script, "1", "missing-approval", f.epoch);
    missing.extend(["--approval-id".into(), "approval-000099".into()]);
    assert_refused(&run(&missing), "approval_invalid");
    assert!(!sentinel.exists());
    let f = Fixture::new();
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    let clock = f.clock();
    f.orch()
        .activate_emergency_stop("owner", None, &clock)
        .expect("stop");
    let mut stopped_missing = f.shell_args(&script, "1", "stopped-missing", f.epoch);
    stopped_missing.extend(["--approval-id".into(), "approval-000099".into()]);
    assert_refused(&run(&stopped_missing), "emergency_stop_active");
    assert!(!sentinel.exists());
    let f = Fixture::new();
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    f.steer(vec![1], Vec::new());
    let mut steered_missing = f.shell_args(&script, "1", "steered-missing", f.epoch);
    steered_missing.extend(["--approval-id".into(), "approval-000099".into()]);
    assert_refused(&run(&steered_missing), "steering_invalidated");
    assert!(!sentinel.exists());

    // Stored autonomy governs: a stored observer level refuses the shell call
    // even though the CLI passes the widest ignored caller profile, and an
    // autonomous override allows the next call.
    let f = Fixture::new();
    f.register_project("observer");
    let (script, sentinel) = f.sentinel_worker();
    let out = run(&f.shell_args(&script, "1", "observer", f.epoch));
    assert_refused(&out, "observer_read_only");
    assert!(!sentinel.exists());
    f.set_override(Some("autonomous"));
    let real_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-shell-worker"));
    let out = run(&f.shell_args(&real_worker, "1", "autonomous", f.epoch));
    let report = json_stdout(&out);
    assert_eq!(report["outcome"], "completed");
    assert_eq!(report["dispatched"], true);
    assert_eq!(report["evidence"]["status"], "ready");
    assert!(!sentinel.exists());
}

#[test]
fn permitted_controls_run_once_through_the_cli() {
    let f = Fixture::new();
    f.register_project("assistant");
    let real_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-shell-worker"));
    let report = json_stdout(&run(&f.shell_args(&real_worker, "1", "shell", f.epoch)));
    assert_eq!(report["tool"], SHELL_TOOL);
    assert_eq!(report["outcome"], "completed");
    assert_eq!(report["dispatched"], true);
    assert_eq!(report["worker_started"], true);
    assert_eq!(report["evidence"]["status"], "ready");

    let worker_digest = f.worker_digest();
    let worker_approval = f.worker_approval(&worker_digest);
    let worker_program = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-extension-worker"));
    let run_record = json_stdout(&run(&f.worker_args(
        &worker_program,
        &worker_approval,
        "1",
        "worker",
        f.epoch,
    )));
    assert_eq!(run_record["outcome"], "ok");
    assert_eq!(run_record["worker_started"], true);
    assert_eq!(f.count("extension_worker_runs"), 1);

    let mcp_digest = f.mcp_digest();
    let reference = "impkeeper-mcp-fixture-server";
    f.register_mcp("stdio", reference);
    let mcp_approval = f.mcp_call_approval(&mcp_digest, "stdio", reference);
    let mut mcp = f.mcp_args(&mcp_approval, "1", "mcp", f.epoch);
    let log = f.dir.path().join("mcp.log");
    mcp.extend([
        "--mcp-program".into(),
        env!("CARGO_BIN_EXE_impkeeper-mcp-fixture-server").into(),
        "--project-root".into(),
        f.dir_str(),
        "--mcp-arg".into(),
        "--mode".into(),
        "--mcp-arg".into(),
        "normal".into(),
        "--mcp-arg".into(),
        "--project-root".into(),
        "--mcp-arg".into(),
        f.dir_str(),
        "--mcp-arg".into(),
        "--log".into(),
        "--mcp-arg".into(),
        log.display().to_string(),
    ]);
    let call = json_stdout(&run(&mcp));
    assert_eq!(call["outcome"], "ok");
    assert_eq!(call["reason"], "ok");
    assert!(log.exists());
    assert_eq!(f.count("extension_mcp_calls"), 1);
}

#[test]
fn mcp_steering_record_after_discovery_prevents_the_tool_call() {
    let f = Fixture::new();
    let digest = f.mcp_digest();

    // Permitted control over the loopback HTTP transport.
    let server = HttpServer::start(f.db.clone(), f.now);
    let reference = server.reference();
    f.register_mcp("streamable_http", &reference);
    let approval = f.mcp_call_approval(&digest, "streamable_http", &reference);
    let mut control = f.mcp_args(&approval, "1,2", "control", f.epoch);
    control.extend(["--mcp-endpoint".into(), reference.clone()]);
    let call = json_stdout(&run(&control));
    assert_eq!(
        (call["outcome"].as_str(), call["reason"].as_str()),
        (Some("ok"), Some("ok"))
    );
    assert_eq!(server.calls.load(Ordering::SeqCst), 1);

    // A steering record that lands while the server answers discovery
    // prevents `tools/call` and records the call as cancelled.
    server.set_steer(true);
    let mut late = f.mcp_args(&approval, "1,2", "late", f.epoch);
    late.extend(["--mcp-endpoint".into(), reference]);
    let out = run(&late);
    assert_refused(&out, "steering_invalidated");
    assert_eq!(server.calls.load(Ordering::SeqCst), 1);
    let seen = server.requests.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![
            "server/discover",
            "tools/list",
            "tools/call",
            "server/discover",
            "tools/list"
        ]
    );
    // Exactly one Host header on every loopback request the client sent.
    let heads = server.heads.lock().unwrap().clone();
    assert!(!heads.is_empty());
    for head in &heads {
        let hosts = head
            .lines()
            .filter(|line| line.to_ascii_lowercase().starts_with("host:"))
            .count();
        assert_eq!(hosts, 1, "expected one Host header in:\n{head}");
    }
    server.stop();
    let calls = f
        .orch()
        .list_extension_mcp_calls(PROJECT, "alpha-mcp", 8)
        .unwrap();
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().any(|call| call.outcome == "cancelled"));
}

#[test]
fn over_budget_parks_and_the_approved_dispatch_runs_once_then_replays() {
    let f = Fixture::new();
    let clock = f.clock();
    f.orch()
        .checkpoint(
            PROJECT,
            TASK,
            &CheckpointDraft::minimal(1, "goal", "dispatch the shell action"),
            &clock,
            &Redactor::empty(),
        )
        .expect("checkpoint");
    let (script, sentinel) = f.sentinel_worker();

    let mut over = f.shell_args(&script, "1", "effect", f.epoch);
    over.extend(["--impact-budget".into(), BUDGET_JSON.into()]);
    let out = run(&over);
    assert_refused(&out, "task_dispatch_impact_wait");
    assert!(!sentinel.exists());
    let task = f.orch().database().get_task(PROJECT, TASK).unwrap();
    assert_eq!(task.status.as_str(), "waiting");
    assert_eq!(task.wait_reason.as_deref(), Some("budget"));
    assert_eq!(f.count("extension_worker_runs"), 0);

    // Approve the parked impact request, resume and claim a fresh lease.
    let store = f.store();
    let pending = store.list_pending();
    assert_eq!(pending.len(), 1);
    store
        .approve(&pending[0].id, &pending[0].scope, "owner", None)
        .expect("approve impact");
    let version = f.orch().database().get_task(PROJECT, TASK).unwrap().version;
    f.orch()
        .resume(PROJECT, TASK, version, &clock, &Redactor::empty())
        .expect("resume");
    let claimed = f
        .orch()
        .claim_next(PROJECT, "worker", 600, &clock, &Redactor::empty())
        .expect("claim")
        .expect("claimed");
    let epoch = claimed.lease.lease_epoch;
    assert_ne!(epoch, f.epoch);

    // The approved dispatch runs exactly once.
    let real_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-shell-worker"));
    let mut permitted = f.shell_args(&real_worker, "1", "effect", epoch);
    permitted.extend(["--impact-budget".into(), BUDGET_JSON.into()]);
    let report = json_stdout(&run(&permitted));
    assert_eq!(report["outcome"], "completed");
    assert_eq!(report["dispatched"], true);

    // The same action id is refused as a replay and spawns nothing.
    let mut replay = f.shell_args(&script, "1", "effect", epoch);
    replay.extend(["--impact-budget".into(), BUDGET_JSON.into()]);
    let out = run(&replay);
    assert_refused(&out, "task_dispatch_replayed");
    assert!(!sentinel.exists());
}

#[test]
fn loopback_oversized_reply_is_bounded_and_fails_without_a_tool_call() {
    let f = Fixture::new();
    let digest = f.mcp_digest();
    let server = HttpServer::start(f.db.clone(), f.now);
    let reference = server.reference();
    f.register_mcp("streamable_http", &reference);
    let approval = f.mcp_call_approval(&digest, "streamable_http", &reference);
    let mut args = f.mcp_args(&approval, "1", "oversize", f.epoch);
    args.extend(["--mcp-endpoint".into(), reference]);
    server.set_oversize(true);
    let call = json_stdout(&run(&args));
    assert_eq!(
        (call["outcome"].as_str(), call["reason"].as_str()),
        (Some("failed"), Some("mcp_oversize"))
    );
    assert_eq!(server.calls.load(Ordering::SeqCst), 0);
    assert!(server.requests.lock().unwrap().is_empty());
    server.stop();
}

#[test]
fn shell_missing_or_pending_approval_maps_to_approval_required() {
    // An R2 command at the assistant level asks for approval; without an
    // approval id the wait maps to `approval_required`.
    let f = Fixture::new();
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    let mut missing = f.shell_args(&script, "1", "ask-missing", f.epoch);
    missing.extend(["--risk".into(), "r2".into()]);
    assert_refused(&run(&missing), "approval_required");
    assert!(!sentinel.exists());

    // A pending durable approval of the exact scope refuses the same label.
    let store = f.store();
    let scope = ApprovalScope {
        project_id: PROJECT.into(),
        task_id: TASK.into(),
        tool: SHELL_TOOL.into(),
        operation: SHELL_TOOL.into(),
        target: "fixture-status".into(),
        parameters: json!({"command": "fixture-status", "args": []}),
        credential_scope: vec![],
        risk: RiskTier::R2Modify,
    };
    let id = store.submit(scope, None, true).expect("submit");
    let mut pending = f.shell_args(&script, "1", "ask-pending", f.epoch);
    pending.extend(["--risk".into(), "r2".into(), "--approval-id".into(), id]);
    assert_refused(&run(&pending), "approval_required");
    assert!(!sentinel.exists());
}

#[test]
fn help_lists_the_task_dispatch_command() {
    let out = run(&["--help".into()]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("task-dispatch"), "{text}");
    let out = run(&["task-dispatch".into(), "--help".into()]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("browser"), "{text}");
    assert!(text.contains("dry-run"), "{text}");
}

#[test]
fn browser_and_dry_run_cli_refuse_with_fixed_labels_and_zero_effect() {
    // Stale lease refuses both paths without a start.
    let f = Fixture::new();
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    assert_refused(
        &run(&f.browser_args(&script, "1", "stale", f.epoch + 1)),
        "stale_lease",
    );
    assert_refused(
        &run(&f.dry_run_args(&script, "1", "stale", f.epoch + 1)),
        "stale_lease",
    );
    assert!(!sentinel.exists());

    // Steering-invalidated step refuses both paths.
    let f = Fixture::new();
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    f.steer(vec![2], Vec::new());
    assert_refused(
        &run(&f.browser_args(&script, "1,2", "steer", f.epoch)),
        "steering_invalidated",
    );
    assert_refused(
        &run(&f.dry_run_args(&script, "1,2", "steer", f.epoch)),
        "steering_invalidated",
    );
    assert!(!sentinel.exists());

    // Expired lease refuses both paths.
    let f = Fixture::with_clock_shift(-601);
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    assert_refused(
        &run(&f.browser_args(&script, "1", "expired", f.epoch)),
        "lease_expired",
    );
    assert_refused(
        &run(&f.dry_run_args(&script, "1", "expired", f.epoch)),
        "lease_expired",
    );
    assert!(!sentinel.exists());

    // Emergency stop refuses both paths.
    let f = Fixture::new();
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    let clock = f.clock();
    f.orch()
        .activate_emergency_stop("owner", None, &clock)
        .expect("stop");
    assert_refused(
        &run(&f.browser_args(&script, "1", "stopped", f.epoch)),
        "emergency_stop_active",
    );
    assert_refused(
        &run(&f.dry_run_args(&script, "1", "stopped", f.epoch)),
        "emergency_stop_active",
    );
    assert!(!sentinel.exists());

    // Stored autonomy governs: a stored observer level refuses both paths at
    // r1 even though the CLI passes the widest ignored caller profile.
    let f = Fixture::new();
    f.register_project("observer");
    let (script, sentinel) = f.sentinel_worker();
    let mut browser = f.browser_args(&script, "1", "observer", f.epoch);
    browser.extend(["--risk".into(), "r1".into()]);
    assert_refused(&run(&browser), "observer_read_only");
    let mut dry_run = f.dry_run_args(&script, "1", "observer", f.epoch);
    dry_run.extend(["--risk".into(), "r1".into()]);
    assert_refused(&run(&dry_run), "observer_read_only");
    assert!(!sentinel.exists());
}

#[test]
fn browser_and_dry_run_cli_permitted_controls_run_once() {
    let f = Fixture::new();
    f.register_project("assistant");
    let browser_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-browser-worker"));
    let report = json_stdout(&run(&f.browser_args(
        &browser_worker,
        "1",
        "browser",
        f.epoch,
    )));
    assert_eq!(report["outcome"], "completed");
    assert_eq!(report["steps"][0]["dispatched"], true);
    assert_eq!(report["steps"][0]["worker_started"], true);
    assert_eq!(report["steps"][0]["evidence"]["host"], "bank.test");

    let dryrun_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-dryrun-worker"));
    let report = json_stdout(&run(&f.dry_run_args(
        &dryrun_worker,
        "1",
        "dry-run",
        f.epoch,
    )));
    assert_eq!(report["outcome"], "completed");
    assert_eq!(report["steps"][0]["dispatched"], true);
    assert_eq!(report["steps"][0]["worker_started"], true);
    assert_eq!(report["steps"][0]["action"], "read_file");
}

#[test]
fn browser_and_dry_run_cli_over_budget_parks_and_the_approved_dispatch_runs_once() {
    let f = Fixture::new();
    f.register_project("assistant");
    let clock = f.clock();
    f.orch()
        .checkpoint(
            PROJECT,
            TASK,
            &CheckpointDraft::minimal(1, "goal", "dispatch the browser plan"),
            &clock,
            &Redactor::empty(),
        )
        .expect("checkpoint");
    let (script, sentinel) = f.sentinel_worker();
    let mut over = f.browser_args(&script, "1", "effect", f.epoch);
    over.extend(["--impact-budget".into(), BUDGET_JSON.into()]);
    assert_refused(&run(&over), "task_dispatch_impact_wait");
    assert!(!sentinel.exists());
    let task = f.orch().database().get_task(PROJECT, TASK).unwrap();
    assert_eq!(task.status.as_str(), "waiting");
    assert_eq!(task.wait_reason.as_deref(), Some("budget"));

    // Approve the parked impact request, resume and claim a fresh lease.
    let store = f.store();
    let pending = store.list_pending();
    assert_eq!(pending.len(), 1);
    store
        .approve(&pending[0].id, &pending[0].scope, "owner", None)
        .expect("approve impact");
    let version = f.orch().database().get_task(PROJECT, TASK).unwrap().version;
    f.orch()
        .resume(PROJECT, TASK, version, &clock, &Redactor::empty())
        .expect("resume");
    let claimed = f
        .orch()
        .claim_next(PROJECT, "worker", 600, &clock, &Redactor::empty())
        .expect("claim")
        .expect("claimed");
    let epoch = claimed.lease.lease_epoch;
    assert_ne!(epoch, f.epoch);

    let browser_worker = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-browser-worker"));
    let mut permitted = f.browser_args(&browser_worker, "1", "effect", epoch);
    permitted.extend(["--impact-budget".into(), BUDGET_JSON.into()]);
    let report = json_stdout(&run(&permitted));
    assert_eq!(report["outcome"], "completed");
    assert_eq!(report["steps"][0]["dispatched"], true);

    let mut replay = f.browser_args(&script, "1", "effect", epoch);
    replay.extend(["--impact-budget".into(), BUDGET_JSON.into()]);
    assert_refused(&run(&replay), "task_dispatch_replayed");
    assert!(!sentinel.exists());

    // The dry-run plan parks the same way.
    let f = Fixture::new();
    f.register_project("assistant");
    let clock = f.clock();
    f.orch()
        .checkpoint(
            PROJECT,
            TASK,
            &CheckpointDraft::minimal(1, "goal", "dispatch the dry-run plan"),
            &clock,
            &Redactor::empty(),
        )
        .expect("checkpoint");
    let (script, sentinel) = f.sentinel_worker();
    let mut over = f.dry_run_args(&script, "1", "dry-effect", f.epoch);
    over.extend(["--impact-budget".into(), BUDGET_JSON.into()]);
    assert_refused(&run(&over), "task_dispatch_impact_wait");
    assert!(!sentinel.exists());
    assert_eq!(
        f.orch()
            .database()
            .get_task(PROJECT, TASK)
            .unwrap()
            .status
            .as_str(),
        "waiting"
    );
}

#[test]
fn dry_run_cli_requires_the_mode_operation_and_a_minimum_risk_tier() {
    // --operation that contradicts --mode is refused before any dispatch.
    let f = Fixture::new();
    f.register_project("assistant");
    let (script, sentinel) = f.sentinel_worker();
    let mut mismatch = f.dry_run_args(&script, "1", "mismatch", f.epoch);
    let index = mismatch
        .iter()
        .position(|arg| arg == "--operation")
        .expect("--operation");
    mismatch[index + 1] = "edit_file".into();
    let out = run(&mismatch);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("--operation must match --mode"),
        "{}",
        stderr(&out)
    );
    assert!(!sentinel.exists());

    // An edit mode declared at r0 is evaluated at least at r2, so a stored
    // observer profile refuses it even though the caller lowered the tier.
    let f = Fixture::new();
    f.register_project("observer");
    let (script, sentinel) = f.sentinel_worker();
    let mut edit: Vec<String> = vec!["task-dispatch".into(), "dry-run".into()];
    edit.extend(f.scope_args("1", "edit-r0", f.epoch));
    edit.extend([
        "--worker-program".into(),
        script.display().to_string(),
        "--project-root".into(),
        f.root_str(),
        "--outside-probe".into(),
        f.probe.display().to_string(),
        "--operation".into(),
        "edit_file".into(),
        "--mode".into(),
        "edit".into(),
        "--file".into(),
        "src/lib.rs".into(),
        "--find".into(),
        "return 42".into(),
        "--replace".into(),
        "return 43".into(),
        "--risk".into(),
        "r0".into(),
        "--isolation-satisfied".into(),
    ]);
    assert_refused(&run(&edit), "observer_read_only");
    assert!(!sentinel.exists());
}
