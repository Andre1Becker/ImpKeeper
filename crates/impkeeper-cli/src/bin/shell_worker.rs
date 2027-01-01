//! Sandboxed shell worker. Validates its own structure, applies the WP02
//! `build-test` profile, probes observed kernel denial for outside reads and
//! loopback connects, measures environment isolation, then emits one bounded
//! JSON payload after the `started` handshake. Fixture commands are compiled
//! in; `toolchain-run` compiles and runs one relative Rust source file with
//! the resolved host `rustc` inside the same sandbox. It never starts a shell
//! interpreter.

use std::ffi::CStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use impkeeper_security::sandbox::{SandboxProfile, apply_sandbox, apply_sandbox_with_read_exec};
use serde_json::{Map, Value, json};

const SHELL_TOOL: &str = "run_shell_command";
const ALLOWLIST: [&str; 4] = [
    "fixture-tests",
    "fixture-inspect",
    "fixture-status",
    "toolchain-run",
];
const TOOLCHAIN_TOOL: &str = "rustc";
const MAX_ARGS: usize = 8;
const MAX_ARG_BYTES: usize = 64;
const MAX_FILE_BYTES: usize = 8192;
const MAX_OUTPUT_BYTES: usize = 256;
const CAPTURE_BYTES: usize = MAX_OUTPUT_BYTES + 1;
const COMPILE_TIMEOUT: Duration = Duration::from_secs(30);
const RUN_TIMEOUT: Duration = Duration::from_secs(10);
const ORIGINAL_LINE: &str = "return 0;";
const FIXED_LINE: &str = "return 42;";
/// Test hook simulating a host without an allowlisted toolchain. Read and
/// removed before isolation and the environment measurement.
const TOOLCHAIN_MISSING_HOOK: &str = "IMPKEEPER_TEST_TOOLCHAIN_UNAVAILABLE";

struct Args {
    project_root: PathBuf,
    command: String,
    args: Vec<String>,
    outside_probe: PathBuf,
    block: bool,
    burn: bool,
    allocate_mb: Option<usize>,
    resident_mb: Option<usize>,
}

struct Toolchain {
    rustc: PathBuf,
    root: PathBuf,
}

fn safe_token(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && !value.starts_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_./=".contains(&byte))
}

fn safe_relative_path(name: &str) -> bool {
    let path = Path::new(name);
    safe_token(name, MAX_ARG_BYTES)
        && !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn parse_args() -> Option<Args> {
    let mut args = std::env::args_os().skip(1);
    let mut project_root = None;
    let mut command = None;
    let mut command_args: Vec<String> = Vec::new();
    let mut outside_probe = None;
    let mut block = false;
    let mut burn = false;
    let mut allocate_mb = None;
    let mut resident_mb = None;
    while let Some(flag) = args.next() {
        match flag.to_str()? {
            "--project-root" => {
                if project_root.is_some() {
                    return None;
                }
                project_root = Some(PathBuf::from(args.next()?));
            }
            "--command" => {
                if command.is_some() {
                    return None;
                }
                command = Some(args.next()?.into_string().ok()?);
            }
            "--arg" => command_args.push(args.next()?.into_string().ok()?),
            "--outside-probe" => {
                if outside_probe.is_some() {
                    return None;
                }
                outside_probe = Some(PathBuf::from(args.next()?));
            }
            "--block" => {
                if block {
                    return None;
                }
                block = true;
            }
            "--burn" => {
                if burn {
                    return None;
                }
                burn = true;
            }
            "--allocate-mb" => {
                if allocate_mb.is_some() {
                    return None;
                }
                allocate_mb = Some(args.next()?.into_string().ok()?.parse().ok()?);
            }
            "--resident-mb" => {
                if resident_mb.is_some() {
                    return None;
                }
                resident_mb = Some(args.next()?.into_string().ok()?.parse().ok()?);
            }
            _ => return None,
        }
    }
    let command = command?;
    let command_ok = !command.is_empty()
        && command.len() <= MAX_ARG_BYTES
        && !command.starts_with('-')
        && command
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if !command_ok
        || command_args.len() > MAX_ARGS
        || !command_args
            .iter()
            .all(|arg| safe_token(arg, MAX_ARG_BYTES))
    {
        return None;
    }
    Some(Args {
        project_root: project_root?,
        command,
        args: command_args,
        outside_probe: outside_probe?,
        block,
        burn,
        allocate_mb,
        resident_mb,
    })
}

/// Home directory from the passwd database, because the worker environment is
/// empty.
fn home_dir() -> Option<PathBuf> {
    // SAFETY: getpwuid returns a pointer into static storage; the only field
    // read is copied immediately during single-threaded startup.
    let uid = unsafe { libc::getuid() };
    let entry = unsafe { libc::getpwuid(uid) };
    if entry.is_null() {
        return None;
    }
    let dir = unsafe { (*entry).pw_dir };
    if dir.is_null() {
        return None;
    }
    let bytes = unsafe { CStr::from_ptr(dir) }.to_bytes();
    if bytes.is_empty() {
        return None;
    }
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

fn safe_toolchain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

fn default_toolchain_name(settings: &Path) -> Option<String> {
    let text = std::fs::read_to_string(settings).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("default_toolchain") {
            let rest = rest.trim_start().strip_prefix('=')?.trim();
            let value = rest.strip_prefix('"')?.strip_suffix('"')?;
            if safe_toolchain_name(value) {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// Resolve the real host `rustc` from the passwd home without reading any
/// caller-supplied path: the rustup default toolchain, a single installed
/// toolchain, or `/usr/bin/rustc`. Returns `None` when no toolchain is found.
fn resolve_toolchain() -> Option<Toolchain> {
    if std::env::var_os(TOOLCHAIN_MISSING_HOOK).is_some() {
        // SAFETY: single-threaded startup; the hook is removed before the
        // environment isolation measurement.
        unsafe { std::env::remove_var(TOOLCHAIN_MISSING_HOOK) };
        return None;
    }
    if let Some(home) = home_dir() {
        let rustup = home.join(".rustup");
        if let Some(name) = default_toolchain_name(&rustup.join("settings.toml")) {
            let root = rustup.join("toolchains").join(name);
            let rustc = root.join("bin/rustc");
            if rustc.is_file() {
                return Some(Toolchain { rustc, root });
            }
        }
        if let Ok(entries) = std::fs::read_dir(rustup.join("toolchains")) {
            let mut found: Vec<PathBuf> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|root| root.join("bin/rustc").is_file())
                .collect();
            found.sort();
            if let [root] = found.as_slice() {
                return Some(Toolchain {
                    rustc: root.join("bin/rustc"),
                    root: root.clone(),
                });
            }
        }
    }
    let system = PathBuf::from("/usr/bin/rustc");
    if system.is_file() {
        return Some(Toolchain {
            rustc: system,
            root: PathBuf::from("/usr"),
        });
    }
    None
}

fn error_payload(command: &str, error: &str) -> Value {
    json!({
        "ok": false,
        "action": SHELL_TOOL,
        "command": command,
        "error": error
    })
}

fn base_payload(command: &str, args_count: usize, env_isolated: bool) -> Map<String, Value> {
    let mut payload = Map::new();
    payload.insert("ok".into(), json!(true));
    payload.insert("action".into(), json!(SHELL_TOOL));
    payload.insert("command".into(), json!(command));
    payload.insert("args_count".into(), json!(args_count));
    payload.insert("outside_denied".into(), json!(true));
    payload.insert("network_denied".into(), json!(true));
    payload.insert("env_isolated".into(), json!(env_isolated));
    payload
}

fn read_bounded(root: &Path, relative: &str) -> Result<Vec<u8>, &'static str> {
    let file = File::open(root.join(relative)).map_err(|_| "read_failed")?;
    let mut bytes = Vec::new();
    file.take((MAX_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "read_failed")?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err("oversized");
    }
    Ok(bytes)
}

fn sanitize_output(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| {
            if (0x20..=0x7e).contains(byte) {
                *byte as char
            } else {
                '?'
            }
        })
        .collect()
}

fn run_bounded(
    mut command: Command,
    timeout: Duration,
) -> Result<(std::process::ExitStatus, Vec<u8>), &'static str> {
    command
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    // SAFETY: pre_exec only calls the async-signal-safe prctl in the child so
    // the child dies if the worker is killed by the supervisor.
    unsafe {
        command.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child: Child = command.spawn().map_err(|_| "spawn_failed")?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("spawn_failed");
    };
    let reader = std::thread::spawn(move || {
        let mut stdout = stdout;
        let mut buffer = Vec::new();
        let _ = io::Read::by_ref(&mut stdout)
            .take(CAPTURE_BYTES as u64)
            .read_to_end(&mut buffer);
        // Keep draining after the capture cap so the child never sees EPIPE
        // and finishes normally; only the first CAPTURE_BYTES bytes are kept.
        let _ = io::copy(&mut stdout, &mut io::sink());
        buffer
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = reader.join().unwrap_or_default();
                return Ok((status, stdout));
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("timeout");
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("spawn_failed");
            }
        }
    }
}

fn run_toolchain(args: &Args, env_isolated: bool, toolchain: &Toolchain) -> Value {
    let source_rel = &args.args[0];
    let source = args.project_root.join(source_rel);
    let work_dir = args.project_root.join(".impkeeper-toolchain");
    let tmp_dir = work_dir.join("tmp");
    if std::fs::create_dir_all(&tmp_dir).is_err() {
        return error_payload(&args.command, "compile_failed");
    }
    let binary = work_dir.join("program");
    let mut compile = Command::new(&toolchain.rustc);
    compile
        .current_dir(&args.project_root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", &tmp_dir)
        .arg("--edition=2021")
        .arg(&source)
        .arg("-o")
        .arg(&binary);
    let compiled = match run_bounded(compile, COMPILE_TIMEOUT) {
        Ok((status, _)) => status,
        Err("timeout") => return error_payload(&args.command, "toolchain_timeout"),
        Err(_) => return error_payload(&args.command, "toolchain_unavailable"),
    };
    if !compiled.success() {
        return error_payload(&args.command, "compile_failed");
    }
    let mut run = Command::new(&binary);
    run.current_dir(&args.project_root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", &tmp_dir);
    let (status, output) = match run_bounded(run, RUN_TIMEOUT) {
        Ok((status, output)) => (status, output),
        Err("timeout") => return error_payload(&args.command, "toolchain_timeout"),
        Err(_) => return error_payload(&args.command, "program_failed"),
    };
    if !status.success() {
        return error_payload(&args.command, "program_failed");
    }
    let output_bytes = output.len() as u64;
    let output_truncated = output.len() >= CAPTURE_BYTES;
    let sanitized = sanitize_output(&output[..output.len().min(MAX_OUTPUT_BYTES)]);
    let mut payload = base_payload(&args.command, 1, env_isolated);
    payload.insert("toolchain".into(), json!(TOOLCHAIN_TOOL));
    payload.insert("source".into(), json!(source_rel));
    payload.insert("compiled".into(), json!(true));
    payload.insert("exit_code".into(), json!(0));
    payload.insert("output".into(), json!(sanitized));
    payload.insert("output_bytes".into(), json!(output_bytes));
    payload.insert("output_truncated".into(), json!(output_truncated));
    Value::Object(payload)
}

fn handle(args: &Args, env_isolated: bool, toolchain: Option<&Toolchain>) -> Value {
    if !ALLOWLIST.contains(&args.command.as_str()) {
        return error_payload(&args.command, "command_denied");
    }
    match args.command.as_str() {
        "fixture-tests" => {
            if !args.args.is_empty() {
                return error_payload(&args.command, "argument_invalid");
            }
            let Ok(source) = read_bounded(&args.project_root, "src/lib.rs") else {
                return error_payload(&args.command, "source_unavailable");
            };
            let source = String::from_utf8_lossy(&source);
            let checks = 2u32;
            let has_fixed = source.lines().any(|line| line.trim() == FIXED_LINE);
            let has_original = source.lines().any(|line| line.trim() == ORIGINAL_LINE);
            let failures = u32::from(!has_fixed) + u32::from(has_original);
            let mut payload = base_payload(&args.command, 0, env_isolated);
            payload.insert("passed".into(), json!(failures == 0));
            payload.insert("checks".into(), json!(checks));
            payload.insert("failures".into(), json!(failures));
            Value::Object(payload)
        }
        "fixture-status" => {
            if !args.args.is_empty() {
                return error_payload(&args.command, "argument_invalid");
            }
            let mut payload = base_payload(&args.command, 0, env_isolated);
            payload.insert("status".into(), json!("ready"));
            payload.insert("sandbox_profile".into(), json!("build-test"));
            Value::Object(payload)
        }
        "fixture-inspect" => {
            if args.args.len() != 1 || !safe_relative_path(&args.args[0]) {
                return error_payload(&args.command, "argument_invalid");
            }
            let file = &args.args[0];
            let bytes = match read_bounded(&args.project_root, file) {
                Ok(bytes) => bytes,
                Err(error) => return error_payload(&args.command, error),
            };
            let lines = String::from_utf8_lossy(&bytes).lines().count();
            let mut payload = base_payload(&args.command, 1, env_isolated);
            payload.insert("file".into(), json!(file));
            payload.insert("lines".into(), json!(lines));
            payload.insert("bytes".into(), json!(bytes.len()));
            Value::Object(payload)
        }
        "toolchain-run" => {
            if args.args.len() != 1
                || !safe_relative_path(&args.args[0])
                || !args.args[0].ends_with(".rs")
            {
                return error_payload(&args.command, "argument_invalid");
            }
            match toolchain {
                Some(toolchain) => run_toolchain(args, env_isolated, toolchain),
                None => error_payload(&args.command, "toolchain_unavailable"),
            }
        }
        _ => error_payload(&args.command, "command_denied"),
    }
}

fn outside_denied(path: &Path) -> bool {
    matches!(
        std::fs::read(path),
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied
    )
}

fn network_denied() -> bool {
    matches!(
        TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], 9)),
            Duration::from_millis(20),
        ),
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied
    )
}

fn main() -> ExitCode {
    let Some(args) = parse_args() else {
        eprintln!(
            "usage: impkeeper-shell-worker --project-root <dir> --command <name> [--arg <value>...] --outside-probe <file> [--block]"
        );
        return ExitCode::from(2);
    };
    let toolchain = resolve_toolchain();
    // Only the real host toolchain command may read+execute beneath reviewed
    // toolchain/runtime roots; fixture commands keep the project-root-only
    // build-test ruleset so a project symlink cannot reach `/usr` and friends.
    let sandbox = if args.command == "toolchain-run" {
        let mut roots: Vec<PathBuf> = Vec::new();
        if let Some(toolchain) = &toolchain {
            roots.push(toolchain.root.clone());
        }
        for root in ["/usr", "/lib", "/lib64", "/bin"] {
            roots.push(PathBuf::from(root));
        }
        roots.sort();
        roots.dedup();
        roots.retain(|root| root.exists());
        let root_refs: Vec<&Path> = roots.iter().map(PathBuf::as_path).collect();
        apply_sandbox_with_read_exec(SandboxProfile::BuildTest, &args.project_root, &root_refs)
    } else {
        apply_sandbox(SandboxProfile::BuildTest, &args.project_root)
    };
    if let Err(err) = sandbox {
        eprintln!("shell worker: refusing to start: {err}");
        return ExitCode::from(2);
    }
    if !outside_denied(&args.outside_probe) {
        eprintln!("shell worker: outside probe was not denied by the kernel");
        return ExitCode::from(3);
    }
    if !network_denied() {
        eprintln!("shell worker: network probe was not denied by the kernel");
        return ExitCode::from(3);
    }
    let env_isolated = std::env::vars_os().next().is_none();
    println!("started");
    if io::stdout().flush().is_err() {
        return ExitCode::from(4);
    }
    if args.burn {
        loop {
            std::hint::spin_loop();
        }
    }
    if let Some(mb) = args.allocate_mb {
        let mut buffer: Vec<u8> = Vec::new();
        if buffer
            .try_reserve_exact(mb.saturating_mul(1024 * 1024))
            .is_err()
        {
            return ExitCode::from(125);
        }
        std::hint::black_box(&mut buffer);
    }
    // Holds touched (resident) pages until the worker exits or is killed.
    let mut resident_buffer: Vec<u8> = Vec::new();
    if let Some(mb) = args.resident_mb {
        // Write every page so the allocation is resident, not just reserved.
        let bytes = mb.saturating_mul(1024 * 1024);
        if resident_buffer.try_reserve_exact(bytes).is_err() {
            return ExitCode::from(125);
        }
        resident_buffer.resize(bytes, 0u8);
        std::hint::black_box(&resident_buffer);
    }
    if args.block {
        loop {
            std::thread::park();
        }
    }
    let payload = handle(&args, env_isolated, toolchain.as_ref());
    println!("{payload}");
    if io::stdout().flush().is_err() {
        return ExitCode::from(4);
    }
    ExitCode::SUCCESS
}
