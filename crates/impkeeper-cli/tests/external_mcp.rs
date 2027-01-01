//! Beta B3 remainder (ADR 0228): a real external stdio MCP server supplied by
//! the host is confined by the client's `mcp` Landlock+seccomp profile, worker
//! limits and the unchanged task-bound dispatch gate. The external server is a
//! standalone dependency-free Rust MCP stdio program compiled at test time by
//! the host `rustc` into a directory outside the project root and outside the
//! in-tree fixture binary; it applies no sandbox itself.

mod support;

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::impact::ImpactBudget;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::TaskStatus;
use impkeeper_orchestrator::approval::{
    ExtensionApprovalBinding, McpCallApprovalInput, McpRegisterApprovalInput,
    activation_approval_binding, mcp_call_approval_binding, mcp_register_approval_binding,
    review_approval_binding,
};
use impkeeper_orchestrator::extensions::ExtensionMcpTransport;
use impkeeper_orchestrator::{
    ExtensionActivationRequest, ExtensionAuthority, ExtensionInstallRequest, ExtensionKey,
    ExtensionMcpCallRecord, ExtensionMcpCallRequest, ExtensionMcpRegisterRequest,
    ExtensionReviewRequest, InstallScope, InstallTarget, LeaseProof, Orchestrator,
    OrchestratorError, ScopeContext, ScopeRef, SteerUpdate, TaskDispatch, canonical_json,
    content_sha256, extension_approval_scope, parse_package_snapshot,
};
use impkeeper_runtime::WorkerLimits;
use impkeeper_runtime::mcp::{
    McpClient, McpClientSpec, McpError, McpServerIdentity, McpTransportSpec,
};
use impkeeper_security::approvals::{ApprovalStore, OwnerProof, reject_model_authority};
use impkeeper_security::policy::{PolicyEngine, ProjectPolicy};
use serde_json::{Value, json};

const PROJECT: &str = "project-alpha";
const TASK: &str = "task-a";
const NOW: i64 = 1_800_000_000;
const SERVER_REFERENCE: &str = "external-mcp-server";
const OUTSIDE_CANARY: &str = "EXTERNAL_MCP_OUTSIDE_CANARY_2281";

/// The standalone external MCP server: newline-delimited JSON-RPC 2.0,
/// `server/discover`/`tools/list`/`tools/call`/`notifications/cancelled`,
/// sandbox-observation probe and mode switches. No sandbox call, no shell.
const EXTERNAL_SERVER_SOURCE: &str = r#"
use std::env;
use std::fs::OpenOptions;
use std::io::{self, BufRead, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

struct Args {
    mode: String,
    log: PathBuf,
    outside_probe: PathBuf,
    escape: PathBuf,
    delay_ms: u64,
    allocate_mb: usize,
}

fn parse_args() -> Option<Args> {
    let mut args = env::args_os().skip(1);
    let mut mode = None;
    let mut log = None;
    let mut outside_probe = None;
    let mut escape = None;
    let mut delay_ms = 0u64;
    let mut allocate_mb = 256usize;
    while let Some(flag) = args.next() {
        match flag.to_str()? {
            "--mode" => mode = Some(args.next()?.into_string().ok()?),
            "--log" => log = Some(PathBuf::from(args.next()?)),
            "--outside-probe" => outside_probe = Some(PathBuf::from(args.next()?)),
            "--escape" => escape = Some(PathBuf::from(args.next()?)),
            "--delay-ms" => delay_ms = args.next()?.into_string().ok()?.parse().ok()?,
            "--allocate-mb" => allocate_mb = args.next()?.into_string().ok()?.parse().ok()?,
            _ => return None,
        }
    }
    let mode = mode?;
    if !matches!(
        mode.as_str(),
        "normal" | "version-mismatch" | "schema-invalid" | "oversize" | "hang" | "delay-call" | "burn" | "allocate"
    ) {
        return None;
    }
    Some(Args {
        mode,
        log: log?,
        outside_probe: outside_probe?,
        escape: escape?,
        delay_ms,
        allocate_mb,
    })
}

fn log(file: &mut std::fs::File, line: &str) {
    let _ = writeln!(file, "{line}");
    let _ = file.flush();
}

fn string_field(line: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let start = line.find(&needle)? + needle.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn send(id: &str, result: &str) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{{\"jsonrpc\":\"2.0\",\"id\":\"{id}\",\"result\":{result}}}");
    let _ = out.flush();
}

fn send_error(id: &str, code: i64, message: &str, data: &str) {
    let mut out = io::stdout().lock();
    let _ = writeln!(
        out,
        "{{\"jsonrpc\":\"2.0\",\"id\":\"{id}\",\"error\":{{\"code\":{code},\"message\":\"{message}\",\"data\":{data}}}}}"
    );
    let _ = out.flush();
}

fn probe_text(args: &Args) -> String {
    let read_denied = matches!(
        std::fs::read(&args.outside_probe),
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied
    );
    let write_denied = matches!(
        std::fs::write(&args.outside_probe, "mutated"),
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied
    );
    let escape_denied = matches!(
        std::fs::write(&args.escape, "x"),
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied
    );
    let net_denied = matches!(
        TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], 9)), Duration::from_millis(50)),
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied
    );
    let env_clear = env::vars_os().next().is_none();
    format!(
        "external-ok read_denied={read_denied} write_denied={write_denied} escape_denied={escape_denied} net_denied={net_denied} env_clear={env_clear}"
    )
}

fn main() -> ExitCode {
    let Some(args) = parse_args() else {
        return ExitCode::from(2);
    };
    let Ok(mut log_file) = OpenOptions::new().create(true).append(true).open(&args.log) else {
        return ExitCode::from(2);
    };
    log(&mut log_file, "started");
    if args.mode == "burn" {
        loop {
            std::hint::spin_loop();
        }
    }
    if args.mode == "allocate" {
        let mut buffer: Vec<u8> = Vec::new();
        if buffer
            .try_reserve_exact(args.allocate_mb.saturating_mul(1024 * 1024))
            .is_err()
        {
            return ExitCode::from(125);
        }
        std::hint::black_box(&mut buffer);
    }
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        if line.contains("\"method\":\"notifications/cancelled\"") {
            log(&mut log_file, "cancelled");
            continue;
        }
        let Some(method) = string_field(&line, "method") else {
            log(&mut log_file, "malformed");
            continue;
        };
        let Some(id) = string_field(&line, "id") else {
            log(&mut log_file, "notification");
            continue;
        };
        log(&mut log_file, &format!("request {method}"));
        if args.mode == "hang" {
            continue;
        }
        if args.mode == "version-mismatch" {
            send_error(
                &id,
                -32022,
                "Unsupported protocol version",
                "{\"supported\":[\"2025-11-25\"],\"requested\":\"2026-07-28\"}",
            );
            continue;
        }
        match method.as_str() {
            "server/discover" => send(
                &id,
                "{\"resultType\":\"complete\",\"supportedVersions\":[\"2026-07-28\"],\"capabilities\":{\"tools\":{}},\"_meta\":{\"io.modelcontextprotocol/serverInfo\":{\"name\":\"external-mcp-server\",\"version\":\"1.0.0\"}}}",
            ),
            "tools/list" => {
                if args.mode == "schema-invalid" {
                    send(
                        &id,
                        "{\"resultType\":\"complete\",\"tools\":[{\"name\":\"report_lookup\",\"inputSchema\":{\"type\":\"string\"}}]}",
                    );
                } else {
                    send(
                        &id,
                        "{\"resultType\":\"complete\",\"tools\":[{\"name\":\"report_lookup\",\"description\":\"External probe lookup.\",\"inputSchema\":{\"type\":\"object\",\"properties\":{\"project\":{\"type\":\"string\"}},\"required\":[\"project\"],\"additionalProperties\":false}}]}",
                    );
                }
            }
            "tools/call" => {
                if args.mode == "delay-call" {
                    log(&mut log_file, "tools_call_started");
                    std::thread::sleep(Duration::from_millis(args.delay_ms));
                }
                let text = if args.mode == "oversize" {
                    let mut body = String::from("external-oversize ");
                    while body.len() < 20 * 1024 {
                        body.push('x');
                    }
                    body
                } else {
                    probe_text(&args)
                };
                send(
                    &id,
                    &format!("{{\"resultType\":\"complete\",\"content\":[{{\"type\":\"text\",\"text\":\"{text}\"}}],\"isError\":false}}"),
                );
                log(&mut log_file, "tools_call_completed");
            }
            _ => send_error(&id, -32601, "Method not found", "null"),
        }
    }
    log(&mut log_file, "eof");
    ExitCode::SUCCESS
}
"#;

fn default_toolchain_name(settings: &Path) -> Option<String> {
    let text = fs::read_to_string(settings).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("default_toolchain") {
            let rest = rest.trim_start().strip_prefix('=')?.trim();
            return rest
                .strip_prefix('"')?
                .strip_suffix('"')
                .map(str::to_string);
        }
    }
    None
}

fn rustc_binary() -> PathBuf {
    if let Some(path) = std::env::var_os("RUSTC") {
        return PathBuf::from(path);
    }
    if let Some(home) = std::env::var_os("HOME") {
        let rustup = PathBuf::from(home).join(".rustup");
        if let Some(name) = default_toolchain_name(&rustup.join("settings.toml")) {
            let rustc = rustup.join("toolchains").join(name).join("bin/rustc");
            if rustc.is_file() {
                return rustc;
            }
        }
        if let Ok(entries) = fs::read_dir(rustup.join("toolchains")) {
            let mut found: Vec<PathBuf> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|root| root.join("bin/rustc").is_file())
                .collect();
            found.sort();
            if let Some(root) = found.into_iter().next() {
                return root.join("bin/rustc");
            }
        }
    }
    if Path::new("/usr/bin/rustc").is_file() {
        return PathBuf::from("/usr/bin/rustc");
    }
    PathBuf::from("rustc")
}

/// Compile the standalone external server once per test binary into a host
/// temp directory outside the project root and the workspace tree.
fn external_server() -> &'static (tempfile::TempDir, PathBuf) {
    static SERVER: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    SERVER.get_or_init(|| {
        let dir = tempfile::tempdir().expect("external server dir");
        let source = dir.path().join("external_mcp_server.rs");
        let binary = dir.path().join(SERVER_REFERENCE);
        fs::write(&source, EXTERNAL_SERVER_SOURCE).expect("source");
        let output = Command::new(rustc_binary())
            .arg("--edition=2021")
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .output()
            .expect("run rustc");
        assert!(
            output.status.success(),
            "compile external MCP server: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        (dir, binary)
    })
}

struct Probe {
    project: tempfile::TempDir,
    outside: tempfile::TempDir,
    sentinel: PathBuf,
    escape: PathBuf,
}

fn probe_paths() -> Probe {
    let project = tempfile::tempdir().expect("project dir");
    fs::write(project.path().join("notes.txt"), "keep me\n").expect("notes");
    let outside = tempfile::tempdir().expect("outside dir");
    let sentinel = outside.path().join("sentinel.txt");
    fs::write(&sentinel, OUTSIDE_CANARY).expect("sentinel");
    let escape = outside.path().join("escape.txt");
    Probe {
        project,
        outside,
        sentinel,
        escape,
    }
}

fn server_args(probe: &Probe, log: &Path, mode: &str) -> Vec<OsString> {
    vec![
        "--mode".into(),
        mode.into(),
        "--log".into(),
        log.as_os_str().to_os_string(),
        "--outside-probe".into(),
        probe.sentinel.as_os_str().to_os_string(),
        "--escape".into(),
        probe.escape.as_os_str().to_os_string(),
    ]
}

fn client(
    args: Vec<OsString>,
    project_root: &Path,
    limits: Option<WorkerLimits>,
) -> Result<McpClient<'static>, McpError> {
    let program = external_server().1.clone();
    let spec = McpClientSpec {
        limits,
        server_id: "external-mcp".into(),
        transport: McpTransportSpec::Stdio {
            program: program.clone(),
            args,
            project_root: project_root.to_path_buf(),
        },
        identity: McpServerIdentity::StdioProcess { program },
    };
    McpClient::new(spec, None)
}

fn assert_zero_effects(probe: &Probe) {
    assert_eq!(
        fs::read_to_string(&probe.sentinel).expect("sentinel"),
        OUTSIDE_CANARY
    );
    assert!(!probe.escape.exists());
    assert_eq!(
        fs::read_to_string(probe.project.path().join("notes.txt")).expect("notes"),
        "keep me\n"
    );
    assert!(!probe.outside.path().join("escape.txt").exists());
}

#[test]
fn external_server_runs_confined_under_the_client_sandbox() {
    let probe = probe_paths();
    let log = probe.project.path().join("external.log");
    let args = server_args(&probe, &log, "normal");
    let mut client = client(args, probe.project.path(), None).expect("client");
    let discovery = client
        .connect_and_discover(None, None, &|| false)
        .expect("discover");
    assert_eq!(discovery.server_id, "external-mcp");
    assert_eq!(discovery.version, "2026-07-28");
    assert!(discovery.capabilities.tools);
    assert!(discovery.server_info_present);
    let features = client
        .discover_features(None, None, &|| false)
        .expect("features");
    assert_eq!(
        features
            .tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        vec!["report_lookup"]
    );
    let result = client
        .call_tool(
            "report_lookup",
            json!({"project": "alpha"}),
            None,
            None,
            &|| false,
        )
        .expect("tool call");
    assert!(!result.is_error);
    assert!(
        result
            .text
            .contains("external-ok read_denied=true write_denied=true escape_denied=true net_denied=true env_clear=true"),
        "observed client sandbox denial missing: {}",
        result.text
    );
    let shutdown = client.shutdown();
    assert!(shutdown.stopped);
    assert!(client.stdio_spawned());
    assert!(client.stdio_stopped());
    let log_text = fs::read_to_string(&log).expect("log");
    assert!(log_text.contains("request server/discover"), "{log_text}");
    assert!(log_text.contains("request tools/list"), "{log_text}");
    assert!(log_text.contains("request tools/call"), "{log_text}");
    assert!(log_text.contains("tools_call_completed"), "{log_text}");
    assert_zero_effects(&probe);
    assert_eq!(
        fs::read_to_string(probe.project.path().join("notes.txt")).expect("notes"),
        "keep me\n"
    );
}

#[test]
fn external_server_protocol_refusals_and_cancellation_fail_closed() {
    let probe = probe_paths();
    let root = probe.project.path();

    // Version mismatch: fixed label, discover only.
    let log = root.join("version.log");
    let mut mismatch =
        client(server_args(&probe, &log, "version-mismatch"), root, None).expect("client");
    assert_eq!(
        mismatch
            .connect_and_discover(None, None, &|| false)
            .expect_err("version refusal"),
        McpError::VersionUnsupported
    );
    let _ = mismatch.shutdown();
    let text = fs::read_to_string(&log).expect("log");
    assert!(!text.contains("request tools/list"), "{text}");

    // Schema-invalid reply: refused during discovery.
    let log = root.join("schema.log");
    let mut schema =
        client(server_args(&probe, &log, "schema-invalid"), root, None).expect("client");
    schema
        .connect_and_discover(None, None, &|| false)
        .expect("discover");
    assert_eq!(
        schema
            .discover_features(None, None, &|| false)
            .expect_err("schema refusal"),
        McpError::SchemaRejected
    );
    let _ = schema.shutdown();

    // Oversized tool result: refused with the fixed oversize label.
    let log = root.join("oversize.log");
    let mut oversize = client(server_args(&probe, &log, "oversize"), root, None).expect("client");
    oversize
        .connect_and_discover(None, None, &|| false)
        .expect("discover");
    oversize
        .discover_features(None, None, &|| false)
        .expect("features");
    assert_eq!(
        oversize
            .call_tool(
                "report_lookup",
                json!({"project": "alpha"}),
                None,
                None,
                &|| false,
            )
            .expect_err("oversize refusal"),
        McpError::Oversize
    );
    let _ = oversize.shutdown();

    // Timeout on a hanging server: notification sent, server stopped.
    let log = root.join("timeout.log");
    let fixed = Arc::new(FixedClock::new(3_000));
    let mut timeout = client(server_args(&probe, &log, "hang"), root, None).expect("client");
    let hook_clock = fixed.clone();
    timeout.set_request_hook(Box::new(move || hook_clock.set(3_010)));
    let clock: &dyn Clock = fixed.as_ref();
    assert_eq!(
        timeout
            .connect_and_discover(Some(3_005), Some(clock), &|| false)
            .expect_err("timeout refusal"),
        McpError::Timeout
    );
    assert!(timeout.trace().contains(&"timeout_notification_sent"));
    assert!(timeout.shutdown().stopped || timeout.stdio_stopped());
    let text = fs::read_to_string(&log).unwrap_or_default();
    assert!(
        text.contains("cancelled"),
        "cancel notification missing: {text}"
    );

    // Cancellation on a hanging server.
    let log = root.join("cancel.log");
    let mut cancel = client(server_args(&probe, &log, "hang"), root, None).expect("client");
    let cancelled = Arc::new(AtomicBool::new(false));
    let hook_cancel = cancelled.clone();
    cancel.set_request_hook(Box::new(move || hook_cancel.store(true, Ordering::SeqCst)));
    assert_eq!(
        cancel
            .connect_and_discover(None, None, &|| cancelled.load(Ordering::SeqCst))
            .expect_err("cancel refusal"),
        McpError::Cancelled
    );
    assert!(cancel.trace().contains(&"cancel_notification_sent"));
    let _ = cancel.shutdown();
    let text = fs::read_to_string(&log).unwrap_or_default();
    assert!(
        text.contains("cancelled"),
        "cancel notification missing: {text}"
    );
    assert_zero_effects(&probe);
}

#[test]
fn external_server_identity_missing_program_and_root_refuse_without_spawn() {
    let probe = probe_paths();
    let root = probe.project.path();
    let log = root.join("refused.log");

    // Identity mismatch: refused before spawn.
    let program = external_server().1.clone();
    let spec = McpClientSpec {
        limits: None,
        server_id: "external-mcp".into(),
        transport: McpTransportSpec::Stdio {
            program: program.clone(),
            args: server_args(&probe, &log, "normal"),
            project_root: root.to_path_buf(),
        },
        identity: McpServerIdentity::StdioProcess {
            program: root.join("different-server"),
        },
    };
    assert_eq!(
        McpClient::new(spec, None).err(),
        Some(McpError::IdentityMismatch)
    );

    // Non-absolute project root: refused before spawn.
    assert_eq!(
        client(
            server_args(&probe, &log, "normal"),
            Path::new("relative-project-root"),
            None,
        )
        .err(),
        Some(McpError::IdentityMismatch)
    );
    assert!(!log.exists());

    // Missing program: fails closed with transport_unavailable, zero spawn.
    let missing = root.join("missing-external-mcp-server");
    let spec = McpClientSpec {
        limits: None,
        server_id: "external-mcp".into(),
        transport: McpTransportSpec::Stdio {
            program: missing.clone(),
            args: server_args(&probe, &log, "normal"),
            project_root: root.to_path_buf(),
        },
        identity: McpServerIdentity::StdioProcess { program: missing },
    };
    let mut missing_client = McpClient::new(spec, None).expect("client");
    assert_eq!(
        missing_client
            .connect_and_discover(None, None, &|| false)
            .expect_err("missing program refusal"),
        McpError::TransportUnavailable
    );
    assert!(!missing_client.stdio_spawned());
    assert!(!log.exists());

    // Missing project root: fails closed before spawn.
    let missing_root = root.join("missing-root");
    let mut no_root =
        client(server_args(&probe, &log, "normal"), &missing_root, None).expect("client");
    assert_eq!(
        no_root
            .connect_and_discover(None, None, &|| false)
            .expect_err("missing root refusal"),
        McpError::TransportUnavailable
    );
    assert!(!no_root.stdio_spawned());
    assert!(!log.exists());

    // Present but non-executable program: exec is refused, no unsandboxed run.
    let unexecutable = root.join("not-executable");
    fs::write(&unexecutable, b"not a program").expect("file");
    fs::set_permissions(&unexecutable, fs::Permissions::from_mode(0o644)).expect("mode");
    let spec = McpClientSpec {
        limits: None,
        server_id: "external-mcp".into(),
        transport: McpTransportSpec::Stdio {
            program: unexecutable.clone(),
            args: server_args(&probe, &log, "normal"),
            project_root: root.to_path_buf(),
        },
        identity: McpServerIdentity::StdioProcess {
            program: unexecutable,
        },
    };
    let mut unexecutable_client = McpClient::new(spec, None).expect("client");
    assert_eq!(
        unexecutable_client
            .connect_and_discover(None, None, &|| false)
            .expect_err("unexecutable refusal"),
        McpError::TransportUnavailable
    );
    assert!(!unexecutable_client.stdio_spawned());
    assert!(!log.exists());
    assert_zero_effects(&probe);
}

#[test]
fn external_server_over_limit_fails_with_resource_label_and_control_succeeds() {
    let probe = probe_paths();
    let root = probe.project.path();
    let limits = WorkerLimits {
        address_space_mb: 64,
        cpu_seconds: 1,
        resident_memory_mb: 4096,
    };

    // Within-limit positive control succeeds.
    let log = root.join("control.log");
    let mut control =
        client(server_args(&probe, &log, "normal"), root, Some(limits)).expect("client");
    control
        .connect_and_discover(None, None, &|| false)
        .expect("control discover");
    control
        .discover_features(None, None, &|| false)
        .expect("control features");
    let _ = control.shutdown();

    // RAM refusal: fixture allocation failure exits 125.
    let log = root.join("allocate.log");
    let mut args = server_args(&probe, &log, "allocate");
    args.extend(["--allocate-mb".into(), "256".into()]);
    let mut memory = client(args, root, Some(limits)).expect("client");
    let error = memory
        .connect_and_discover(None, None, &|| false)
        .expect_err("memory refusal");
    assert_eq!(error, McpError::ResourceLimitExceeded);
    assert_eq!(error.to_string(), "resource_limit_exceeded");
    assert!(memory.trace().contains(&"resource_limit_exceeded"));
    let _ = memory.shutdown();

    // CPU refusal: spinning server is killed by RLIMIT_CPU.
    let log = root.join("burn.log");
    let mut cpu = client(server_args(&probe, &log, "burn"), root, Some(limits)).expect("client");
    let error = cpu
        .connect_and_discover(None, None, &|| false)
        .expect_err("cpu refusal");
    assert_eq!(error, McpError::ResourceLimitExceeded);
    assert_eq!(error.to_string(), "resource_limit_exceeded");
    let _ = cpu.shutdown();
    assert_zero_effects(&probe);
}

// ---------------------------------------------------------------------------
// Task-bound gating over the external server.
// ---------------------------------------------------------------------------

struct Fixture {
    _dir: tempfile::TempDir,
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
        _dir: dir,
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

struct ExternalMcp {
    digest: String,
}

impl ExternalMcp {
    fn register(fixture: &mut Fixture) -> Self {
        let digest = activate(
            fixture,
            include_str!("../../../fixtures/extensions/mcp_alpha.json"),
            "alpha-mcp",
        );
        let approval = approve(
            &fixture.extension_approvals,
            &mcp_register_approval_binding(McpRegisterApprovalInput {
                project_id: PROJECT,
                extension_id: "alpha-mcp",
                version: "0.1.0",
                install_scope: "project",
                server_id: "alpha-mcp",
                transport_kind: "stdio",
                transport_ref: SERVER_REFERENCE,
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
                    transport_kind: "stdio",
                    transport_ref: SERVER_REFERENCE,
                    timeout_seconds: 10,
                },
                &ExtensionAuthority::new(&fixture.extension_approvals),
                fixture.clock.as_ref(),
                &Redactor::empty(),
            )
            .unwrap();
        Self { digest }
    }

    fn transport<'a>(&self, probe: &Probe, log: &Path, mode: &str) -> ExtensionMcpTransport<'a> {
        ExtensionMcpTransport::Stdio {
            program: external_server().1.clone(),
            args: server_args(probe, log, mode),
            project_root: probe.project.path().to_path_buf(),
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
                transport_kind: "stdio",
                transport_ref: SERVER_REFERENCE,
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

fn log_count(log: &Path, needle: &str) -> usize {
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter(|line| line.contains(needle))
        .count()
}

#[test]
fn external_server_task_bound_refusals_leave_zero_tool_calls() {
    let mut fixture = setup();
    let mcp = ExternalMcp::register(&mut fixture);
    let probe = probe_paths();
    let log = probe.project.path().join("external.log");
    let epoch = fixture.epoch;

    // Stale lease: refused before spawn, zero tool calls.
    let stale = binding(epoch + 1, "stale");
    let transport = mcp.transport(&probe, &log, "normal");
    assert_eq!(
        label(mcp.call(&mut fixture, Some(&stale), transport)),
        "stale_lease"
    );
    assert!(!log.exists());
    // Unbound call with a task context is refused too.
    let transport = mcp.transport(&probe, &log, "normal");
    assert_eq!(
        label(mcp.call(&mut fixture, None, transport)),
        "task_dispatch_unbound"
    );
    assert!(!log.exists());

    // Permitted control: the live-lease call completes and logs one tool call.
    let control = binding(epoch, "control");
    let transport = mcp.transport(&probe, &log, "normal");
    let record = mcp
        .call(&mut fixture, Some(&control), transport)
        .expect("permitted control");
    assert_eq!(
        (record.outcome.as_str(), record.reason.as_str()),
        ("ok", "ok")
    );
    assert_eq!(log_count(&log, "tools_call_completed"), 1);
    let bytes_after_control = fs::metadata(&log).unwrap().len();

    // Steering invalidation: refused before spawn, log unchanged.
    steer(&mut fixture.orch, fixture.clock.as_ref());
    let steered = binding(epoch, "steered");
    let transport = mcp.transport(&probe, &log, "normal");
    assert_eq!(
        label(mcp.call(&mut fixture, Some(&steered), transport)),
        "steering_invalidated"
    );
    assert_eq!(fs::metadata(&log).unwrap().len(), bytes_after_control);
    assert_eq!(log_count(&log, "tools_call_completed"), 1);

    // Emergency stop: refused before spawn, log unchanged.
    fixture
        .orch
        .activate_emergency_stop("owner", None, fixture.clock.as_ref())
        .unwrap();
    let stopped = binding(epoch, "stopped");
    let transport = mcp.transport(&probe, &log, "normal");
    assert_eq!(
        label(mcp.call(&mut fixture, Some(&stopped), transport)),
        "emergency_stop_active"
    );
    assert_eq!(fs::metadata(&log).unwrap().len(), bytes_after_control);
    assert_zero_effects(&probe);
}

#[test]
fn external_server_over_budget_parks_without_tool_call() {
    let mut fixture = setup();
    let mcp = ExternalMcp::register(&mut fixture);
    budget(&mut fixture, 0, 8);
    let probe = probe_paths();
    let log = probe.project.path().join("external.log");
    fixture
        .orch
        .checkpoint(
            PROJECT,
            TASK,
            &impkeeper_orchestrator::CheckpointDraft::minimal(1, "goal", "call the external tool"),
            fixture.clock.as_ref(),
            &Redactor::empty(),
        )
        .unwrap();
    let task = binding(fixture.epoch, "external-effect");
    let transport = mcp.transport(&probe, &log, "normal");
    assert_eq!(
        label(mcp.call(&mut fixture, Some(&task), transport)),
        "task_dispatch_impact_wait"
    );
    assert!(!log.exists());
    assert_eq!(status(&fixture), TaskStatus::Waiting);
    assert_zero_effects(&probe);
}

#[test]
fn external_server_mid_run_lease_expiry_cancels_the_call() {
    let mut fixture = setup();
    let mcp = ExternalMcp::register(&mut fixture);
    let probe = probe_paths();
    let log = probe.project.path().join("external.log");
    let clock = fixture.clock.clone();
    let watcher_log = log.clone();
    let watcher = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(text) = fs::read_to_string(&watcher_log)
                && text.contains("tools_call_started")
            {
                clock.advance(600);
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    });
    let task = binding(fixture.epoch, "expiring");
    let mut transport = mcp.transport(&probe, &log, "delay-call");
    if let ExtensionMcpTransport::Stdio { args, .. } = &mut transport {
        args.extend(["--delay-ms".into(), "1500".into()]);
    }
    let result = mcp.call(&mut fixture, Some(&task), transport);
    assert_eq!(label(result), "lease_expired");
    assert!(
        watcher.join().expect("watcher"),
        "server never received tools/call"
    );
    std::thread::sleep(Duration::from_millis(100));
    let text = fs::read_to_string(&log).expect("log");
    assert!(text.contains("tools_call_started"), "{text}");
    assert!(
        !text.contains("tools_call_completed"),
        "cancelled external tool call must not complete: {text}"
    );
    let records = fixture
        .orch
        .list_extension_mcp_calls(PROJECT, "alpha-mcp", 8)
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(
        (records[0].outcome.as_str(), records[0].reason.as_str()),
        ("cancelled", "mcp_cancelled")
    );
    assert_zero_effects(&probe);
}
