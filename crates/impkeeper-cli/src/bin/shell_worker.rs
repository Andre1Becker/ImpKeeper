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

use impkeeper_security::sandbox::{
    SandboxProfile, apply_sandbox, apply_sandbox_with_read_exec,
    apply_sandbox_with_read_exec_and_null,
};
use serde_json::{Map, Value, json};

const SHELL_TOOL: &str = "run_shell_command";
const ALLOWLIST: [&str; 6] = [
    "fixture-tests",
    "fixture-inspect",
    "fixture-status",
    "toolchain-run",
    "cargo-build",
    "cargo-test",
];
const TOOLCHAIN_TOOL: &str = "rustc";
const CARGO_TOOL: &str = "cargo";
const CARGO_COMMANDS: [&str; 2] = ["cargo-build", "cargo-test"];
const MAX_ARGS: usize = 8;
const MAX_ARG_BYTES: usize = 64;
const MAX_FILE_BYTES: usize = 8192;
const MAX_OUTPUT_BYTES: usize = 256;
const CAPTURE_BYTES: usize = MAX_OUTPUT_BYTES + 1;
const MAX_CARGO_DIAGNOSTICS_BYTES: usize = 2048;
const MAX_CARGO_CAPTURE_BYTES: usize = MAX_CARGO_DIAGNOSTICS_BYTES + 1;
const MAX_CARGO_OUTPUT_HARD_BYTES: u64 = 262_144;
/// Serialized JSON payload bound: the supervisor accepts `MAX_REPORT_BYTES`
/// (4096) bytes of stdout after the `started` handshake *including* the
/// trailing newline `println!` adds, so the JSON itself is capped at 4095 and
/// the cargo result payload is trimmed (with an honest truncation flag) to
/// stay within it.
const MAX_PAYLOAD_BYTES: usize = 4095;
const COMPILE_TIMEOUT: Duration = Duration::from_secs(30);
const RUN_TIMEOUT: Duration = Duration::from_secs(10);
const CARGO_COMPILE_TIMEOUT: Duration = Duration::from_secs(60);
const CARGO_TEST_TIMEOUT: Duration = Duration::from_secs(30);
const ORIGINAL_LINE: &str = "return 0;";
const FIXED_LINE: &str = "return 42;";
/// Test hook simulating a host without an allowlisted toolchain. Read and
/// removed before isolation and the environment measurement.
const TOOLCHAIN_MISSING_HOOK: &str = "IMPKEEPER_TEST_TOOLCHAIN_UNAVAILABLE";
/// Test hook overriding the cargo compile/test wall bounds (milliseconds).
/// Read and removed before isolation and the environment measurement.
const CARGO_TIMEOUT_HOOK: &str = "IMPKEEPER_TEST_CARGO_TIMEOUT_MS";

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
    cargo: Option<PathBuf>,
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
                let cargo = root.join("bin/cargo");
                let cargo = cargo.is_file().then_some(cargo);
                return Some(Toolchain { rustc, root, cargo });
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
                let cargo = root.join("bin/cargo");
                let cargo = cargo.is_file().then_some(cargo);
                return Some(Toolchain {
                    rustc: root.join("bin/rustc"),
                    root: root.clone(),
                    cargo,
                });
            }
        }
    }
    let system = PathBuf::from("/usr/bin/rustc");
    if system.is_file() {
        let cargo = PathBuf::from("/usr/bin/cargo");
        let cargo = cargo.is_file().then_some(cargo);
        return Some(Toolchain {
            rustc: system,
            root: PathBuf::from("/usr"),
            cargo,
        });
    }
    None
}

/// Read and remove the cargo wall-time test hook before isolation.
fn test_cargo_timeout() -> Option<Duration> {
    let raw = std::env::var_os(CARGO_TIMEOUT_HOOK)?;
    // SAFETY: single-threaded startup; the hook is removed before the
    // environment isolation measurement.
    unsafe { std::env::remove_var(CARGO_TIMEOUT_HOOK) };
    let millis: u64 = raw.to_string_lossy().parse().ok()?;
    Some(Duration::from_millis(millis.max(1)))
}

/// Host dependency cache directory `<passwd home>/.cargo`: the cargo commands
/// use it as `CARGO_HOME` and grant read+execute-only Landlock access (never
/// write) only to its `registry`/`git` cache subdirectories, never to the
/// cargo home itself (see `cargo_cache_roots`).
fn resolve_cargo_home() -> Option<PathBuf> {
    let home = home_dir()?;
    let cargo_home = home.join(".cargo");
    cargo_home.is_dir().then_some(cargo_home)
}

/// Read and execute Landlock roots of the host dependency cache for the cargo
/// commands: only the `registry` and `git` cache subdirectories, never the
/// cargo home itself, so cargo credential/config files (`credentials.toml`,
/// `config.toml`) stay outside every granted read root and are denied to
/// sandboxed model code and its child processes.
fn cargo_cache_roots(cargo_home: &Path) -> Vec<PathBuf> {
    ["registry", "git"]
        .iter()
        .map(|name| cargo_home.join(name))
        .filter(|path| path.is_dir())
        .collect()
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

fn sanitize_diagnostics(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| {
            if (0x20..=0x7e).contains(byte) || *byte == b'\n' || *byte == b'\t' {
                *byte as char
            } else {
                '?'
            }
        })
        .collect()
}

enum BoundedRun {
    Ok {
        status: std::process::ExitStatus,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
        total: u64,
    },
    Timeout,
    Spawn,
    Oversize,
}

/// Captured result of one bounded cargo phase: exit status, captured stdout,
/// captured stderr and the total raw byte count of both streams.
type BoundedCargoOutput = (std::process::ExitStatus, Vec<u8>, Vec<u8>, u64);

fn read_bounded_stream(mut stream: impl Read, cap: usize, hard: u64) -> (Vec<u8>, u64) {
    let mut captured = Vec::new();
    let mut total = 0u64;
    let mut buffer = [0u8; 4096];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                total = total.saturating_add(read as u64).min(hard + 1);
                let room = (cap + 1).saturating_sub(captured.len());
                if room > 0 {
                    let take = read.min(room);
                    captured.extend_from_slice(&buffer[..take]);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    (captured, total)
}

/// Kill the whole cargo process group of `child` (cargo and every `rustc` /
/// test-binary descendant it started) so no orphan keeps the capture pipes
/// open; then reap the direct child. On timeout or error the reader threads
/// are deliberately detached instead of joined: a descendant that escaped the
/// process group could otherwise hold the pipes and block the join forever.
fn kill_cargo_group(child: &mut Child) {
    let pid = child.id();
    if let Ok(pgid) = i32::try_from(pid) {
        // SAFETY: negative pid addresses the process group created below.
        unsafe {
            libc::kill(-pgid, libc::SIGKILL);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Combined stdout+stderr capture for the cargo commands: keeps at most
/// `MAX_CARGO_CAPTURE_BYTES` per stream, keeps draining both pipes so the
/// child never sees EPIPE, counts total bytes and refuses output beyond the
/// hard bound with `Oversize`.
fn run_bounded_combined(mut command: Command, timeout: Duration) -> BoundedRun {
    command
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: pre_exec only calls async-signal-safe prctl/setpgid in the child
    // so the cargo process group dies if the worker is killed by the
    // supervisor and can be killed as one group on timeout.
    unsafe {
        command.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::setpgid(0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child: Child = match command.spawn() {
        Ok(child) => child,
        Err(_) => return BoundedRun::Spawn,
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return BoundedRun::Spawn;
    };
    let Some(stderr) = child.stderr.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return BoundedRun::Spawn;
    };
    let stdout_reader = std::thread::spawn(move || {
        read_bounded_stream(stdout, MAX_CARGO_CAPTURE_BYTES, MAX_CARGO_OUTPUT_HARD_BYTES)
    });
    let stderr_reader = std::thread::spawn(move || {
        read_bounded_stream(stderr, MAX_CARGO_CAPTURE_BYTES, MAX_CARGO_OUTPUT_HARD_BYTES)
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    kill_cargo_group(&mut child);
                    std::mem::drop(stdout_reader);
                    std::mem::drop(stderr_reader);
                    return BoundedRun::Timeout;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => {
                kill_cargo_group(&mut child);
                std::mem::drop(stdout_reader);
                std::mem::drop(stderr_reader);
                return BoundedRun::Spawn;
            }
        }
    };
    let (stdout, stdout_total) = stdout_reader.join().unwrap_or_default();
    let (stderr, stderr_total) = stderr_reader.join().unwrap_or_default();
    let total = stdout_total.saturating_add(stderr_total);
    if total > MAX_CARGO_OUTPUT_HARD_BYTES {
        return BoundedRun::Oversize;
    }
    BoundedRun::Ok {
        status,
        stdout,
        stderr,
        total,
    }
}

/// Absorb one captured phase into the bounded diagnostics excerpt: `total`
/// counts every byte of every phase, the excerpt takes the preferred stream
/// first (compile/build errors from stderr; the `cargo-test` test harness
/// output from stdout) and only then the other stream, so replayed compile
/// warnings cannot crowd out the failing test output.
fn absorb_cargo_capture(
    excerpt: &mut Vec<u8>,
    total: &mut u64,
    stdout: &[u8],
    stderr: &[u8],
    bytes: u64,
    stdout_first: bool,
) -> Result<(), &'static str> {
    *total = total
        .saturating_add(bytes)
        .min(MAX_CARGO_OUTPUT_HARD_BYTES + 1);
    if *total > MAX_CARGO_OUTPUT_HARD_BYTES {
        return Err("output_oversize");
    }
    let (first, second) = if stdout_first {
        (stdout, stderr)
    } else {
        (stderr, stdout)
    };
    for stream in [first, second] {
        let room = MAX_CARGO_DIAGNOSTICS_BYTES.saturating_sub(excerpt.len());
        if room > 0 {
            let take = stream.len().min(room);
            excerpt.extend_from_slice(&stream[..take]);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn cargo_result_payload(
    command: &str,
    env_isolated: bool,
    status: &str,
    compiled: bool,
    passed: bool,
    exit_code: i64,
    excerpt: &str,
    total: u64,
) -> Value {
    let mut payload = base_payload(command, 0, env_isolated);
    payload.insert("toolchain".into(), json!(CARGO_TOOL));
    payload.insert("compiled".into(), json!(compiled));
    payload.insert("passed".into(), json!(passed));
    payload.insert("status".into(), json!(status));
    payload.insert("exit_code".into(), json!(exit_code));
    payload.insert("diagnostics".into(), json!(excerpt));
    payload.insert("diagnostics_bytes".into(), json!(total));
    payload.insert(
        "diagnostics_truncated".into(),
        json!((excerpt.len() as u64) < total),
    );
    Value::Object(payload)
}

/// Build the cargo result payload, trimming the diagnostics excerpt when JSON
/// escaping would push the payload over the supervisor report cap (the
/// truncation flag stays honest).
#[allow(clippy::too_many_arguments)]
fn finish_cargo_payload(
    command: &str,
    env_isolated: bool,
    status: &str,
    compiled: bool,
    passed: bool,
    exit_code: i64,
    excerpt: String,
    total: u64,
) -> Value {
    let mut keep = excerpt.len();
    loop {
        let candidate = cargo_result_payload(
            command,
            env_isolated,
            status,
            compiled,
            passed,
            exit_code,
            &excerpt[..keep],
            total,
        );
        let size = serde_json::to_string(&candidate)
            .map(|text| text.len())
            .unwrap_or(usize::MAX);
        if size <= MAX_PAYLOAD_BYTES || keep == 0 {
            return candidate;
        }
        keep = keep.saturating_sub(64).min(keep - 1);
    }
}

fn configure_cargo_command(
    command: &mut Command,
    args: &Args,
    toolchain: &Toolchain,
    cargo_home: &Path,
    tmp_dir: &Path,
    target_dir: &Path,
) {
    let toolchain_bin = toolchain
        .rustc
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let path = format!("{}:/usr/bin:/bin", toolchain_bin.display());
    let rustdoc = toolchain_bin.join("rustdoc");
    command
        .current_dir(&args.project_root)
        .env_clear()
        .env("PATH", path)
        .env("RUSTC", &toolchain.rustc)
        .env("RUSTDOC", rustdoc)
        .env("CARGO_HOME", cargo_home)
        .env("CARGO_TARGET_DIR", target_dir)
        .env("CARGO_NET_OFFLINE", "true")
        .env("CARGO_TERM_COLOR", "never")
        .env("CARGO_BUILD_JOBS", "2")
        .env("TMPDIR", tmp_dir);
}

fn run_cargo(
    args: &Args,
    env_isolated: bool,
    toolchain: &Toolchain,
    cargo_home: &Path,
    compile_timeout: Duration,
    test_timeout: Duration,
) -> Value {
    let Some(cargo) = toolchain.cargo.as_ref() else {
        return error_payload(&args.command, "toolchain_unavailable");
    };
    let work_dir = args.project_root.join(".impkeeper-toolchain");
    let tmp_dir = work_dir.join("tmp");
    let target_dir = args.project_root.join(".impkeeper-cargo-target");
    if std::fs::create_dir_all(&tmp_dir).is_err() {
        return error_payload(&args.command, "toolchain_unavailable");
    }
    let mut excerpt: Vec<u8> = Vec::new();
    let mut total = 0u64;
    let is_test = args.command == "cargo-test";
    let run_phase =
        |extra: &[&str], timeout: Duration| -> Result<BoundedCargoOutput, &'static str> {
            let mut command = Command::new(cargo);
            configure_cargo_command(
                &mut command,
                args,
                toolchain,
                cargo_home,
                &tmp_dir,
                &target_dir,
            );
            command.args(extra);
            match run_bounded_combined(command, timeout) {
                BoundedRun::Ok {
                    status,
                    stdout,
                    stderr,
                    total,
                } => Ok((status, stdout, stderr, total)),
                BoundedRun::Timeout => Err("toolchain_timeout"),
                BoundedRun::Spawn => Err("toolchain_unavailable"),
                BoundedRun::Oversize => Err("output_oversize"),
            }
        };
    let mut status_label = "passed";
    let mut compiled = true;
    let mut passed = true;
    let mut exit_code = 0i64;
    if is_test {
        let (status, stdout, stderr, bytes) = match run_phase(
            &["test", "--offline", "--locked", "--no-run"],
            compile_timeout,
        ) {
            Ok(phase) => phase,
            Err(label) => return error_payload(&args.command, label),
        };
        if let Err(label) =
            absorb_cargo_capture(&mut excerpt, &mut total, &stdout, &stderr, bytes, false)
        {
            return error_payload(&args.command, label);
        }
        if !status.success() {
            status_label = "compile_failed";
            compiled = false;
            passed = false;
            exit_code = status.code().map(i64::from).unwrap_or(-1);
            let sanitized =
                sanitize_diagnostics(&excerpt[..excerpt.len().min(MAX_CARGO_DIAGNOSTICS_BYTES)]);
            return finish_cargo_payload(
                &args.command,
                env_isolated,
                status_label,
                compiled,
                passed,
                exit_code,
                sanitized,
                total,
            );
        }
        // Compile succeeded: start the test-phase excerpt fresh and prefer the
        // test harness stdout, so compile warnings that cargo replays on
        // stderr cannot crowd the failing test output out of the excerpt.
        // `total` keeps counting every byte of both phases, so the truncation
        // flag stays honest when compile emitted output.
        excerpt.clear();
        let (status, stdout, stderr, bytes) = match run_phase(
            &["test", "--offline", "--locked", "--", "--test-threads=1"],
            test_timeout,
        ) {
            Ok(phase) => phase,
            Err(label) => return error_payload(&args.command, label),
        };
        if let Err(label) =
            absorb_cargo_capture(&mut excerpt, &mut total, &stdout, &stderr, bytes, true)
        {
            return error_payload(&args.command, label);
        }
        if !status.success() {
            status_label = "test_failed";
            passed = false;
            exit_code = status.code().map(i64::from).unwrap_or(-1);
        }
    } else {
        let (status, stdout, stderr, bytes) =
            match run_phase(&["build", "--offline", "--locked"], compile_timeout) {
                Ok(phase) => phase,
                Err(label) => return error_payload(&args.command, label),
            };
        if let Err(label) =
            absorb_cargo_capture(&mut excerpt, &mut total, &stdout, &stderr, bytes, false)
        {
            return error_payload(&args.command, label);
        }
        if !status.success() {
            status_label = "compile_failed";
            compiled = false;
            passed = false;
            exit_code = status.code().map(i64::from).unwrap_or(-1);
        }
    }
    let sanitized =
        sanitize_diagnostics(&excerpt[..excerpt.len().min(MAX_CARGO_DIAGNOSTICS_BYTES)]);
    finish_cargo_payload(
        &args.command,
        env_isolated,
        status_label,
        compiled,
        passed,
        exit_code,
        sanitized,
        total,
    )
}

fn handle(
    args: &Args,
    env_isolated: bool,
    toolchain: Option<&Toolchain>,
    cargo_home: Option<&Path>,
    compile_timeout: Duration,
    test_timeout: Duration,
) -> Value {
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
        "cargo-build" | "cargo-test" => {
            if !args.args.is_empty() {
                return error_payload(&args.command, "argument_invalid");
            }
            match (toolchain, cargo_home) {
                (Some(toolchain), Some(cargo_home)) if toolchain.cargo.is_some() => run_cargo(
                    args,
                    env_isolated,
                    toolchain,
                    cargo_home,
                    compile_timeout,
                    test_timeout,
                ),
                _ => error_payload(&args.command, "toolchain_unavailable"),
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
    let cargo_home = resolve_cargo_home();
    let timeout_override = test_cargo_timeout();
    let compile_timeout = timeout_override.unwrap_or(CARGO_COMPILE_TIMEOUT);
    let test_timeout = timeout_override.unwrap_or(CARGO_TEST_TIMEOUT);
    // Only the real host toolchain commands may read+execute beneath reviewed
    // toolchain/runtime roots; fixture commands keep the project-root-only
    // build-test ruleset so a project symlink cannot reach `/usr` and friends.
    let sandbox = if args.command == "toolchain-run"
        || CARGO_COMMANDS.contains(&args.command.as_str())
    {
        let mut roots: Vec<PathBuf> = Vec::new();
        if let Some(toolchain) = &toolchain {
            roots.push(toolchain.root.clone());
        }
        if CARGO_COMMANDS.contains(&args.command.as_str())
            && let Some(cargo_home) = &cargo_home
        {
            roots.extend(cargo_cache_roots(cargo_home));
        }
        for root in ["/usr", "/lib", "/lib64", "/bin"] {
            roots.push(PathBuf::from(root));
        }
        roots.sort();
        roots.dedup();
        roots.retain(|root| root.exists());
        let root_refs: Vec<&Path> = roots.iter().map(PathBuf::as_path).collect();
        if CARGO_COMMANDS.contains(&args.command.as_str()) {
            apply_sandbox_with_read_exec_and_null(
                SandboxProfile::BuildTest,
                &args.project_root,
                &root_refs,
            )
        } else {
            apply_sandbox_with_read_exec(SandboxProfile::BuildTest, &args.project_root, &root_refs)
        }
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
    let payload = handle(
        &args,
        env_isolated,
        toolchain.as_ref(),
        cargo_home.as_deref(),
        compile_timeout,
        test_timeout,
    );
    println!("{payload}");
    if io::stdout().flush().is_err() {
        return ExitCode::from(4);
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_cache_roots_never_grant_the_cargo_home_itself() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path();
        std::fs::create_dir_all(home.join("registry/cache")).expect("registry");
        std::fs::create_dir_all(home.join("git/db")).expect("git");
        std::fs::create_dir_all(home.join("bin")).expect("bin");
        std::fs::write(home.join("credentials.toml"), "token = \"secret\"\n").expect("credentials");
        std::fs::write(home.join("config.toml"), "[net]\noffline = true\n").expect("config");

        let roots = cargo_cache_roots(home);
        assert_eq!(roots, vec![home.join("registry"), home.join("git")]);
        for secret in ["credentials.toml", "config.toml", "bin"] {
            let path = home.join(secret);
            assert!(
                roots.iter().all(|root| !path.starts_with(root)),
                "{secret} must stay outside every granted read root: {roots:?}"
            );
        }
        // The cache subdirectories themselves are granted.
        assert!(
            roots
                .iter()
                .any(|root| home.join("registry/cache").starts_with(root))
        );
        assert!(
            roots
                .iter()
                .any(|root| home.join("git/db").starts_with(root))
        );

        // A cargo home without cache subdirectories grants nothing.
        let empty = tempfile::tempdir().expect("empty home");
        std::fs::write(
            empty.path().join("credentials.toml"),
            "token = \"secret\"\n",
        )
        .expect("credentials");
        assert!(cargo_cache_roots(empty.path()).is_empty());
    }

    #[test]
    fn cargo_payload_stays_within_the_supervisor_report_cap_with_newline() {
        // 2048 double quotes escape to 4096 JSON bytes: the untrimmed payload
        // is well over the supervisor cap, so the trimmer must shorten the
        // excerpt until payload + the println! newline fits MAX_REPORT_BYTES.
        let excerpt = "\"".repeat(MAX_CARGO_DIAGNOSTICS_BYTES);
        let payload = finish_cargo_payload(
            "cargo-build",
            true,
            "passed",
            true,
            true,
            0,
            excerpt,
            MAX_CARGO_DIAGNOSTICS_BYTES as u64,
        );
        let text = serde_json::to_string(&payload).expect("json");
        assert_eq!(MAX_PAYLOAD_BYTES, 4095);
        assert!(
            text.len() <= MAX_PAYLOAD_BYTES,
            "payload bytes {}",
            text.len()
        );
        assert!(
            text.len() < impkeeper_runtime::MAX_REPORT_BYTES,
            "payload plus newline {} exceeds MAX_REPORT_BYTES",
            text.len() + 1
        );
        let trimmed = payload["diagnostics"].as_str().expect("diagnostics");
        assert!(trimmed.len() < MAX_CARGO_DIAGNOSTICS_BYTES);
        assert!(payload["diagnostics_bytes"].as_u64().expect("bytes") > trimmed.len() as u64);
        assert_eq!(payload["diagnostics_truncated"], true);
    }
}
