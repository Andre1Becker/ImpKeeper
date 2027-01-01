//! Sandboxed fixture-only shell worker. Validates its own structure, applies
//! the WP02 `build-test` profile, probes observed kernel denial for outside
//! reads and loopback connects, measures environment isolation, then emits one
//! bounded JSON payload after the `started` handshake. It never starts a shell
//! interpreter or a host toolchain.

use std::fs::File;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use impkeeper_security::sandbox::{SandboxProfile, apply_sandbox};
use serde_json::{Map, Value, json};

const SHELL_TOOL: &str = "run_shell_command";
const ALLOWLIST: [&str; 3] = ["fixture-tests", "fixture-inspect", "fixture-status"];
const MAX_ARGS: usize = 8;
const MAX_ARG_BYTES: usize = 64;
const MAX_FILE_BYTES: usize = 8192;
const ORIGINAL_LINE: &str = "return 0;";
const FIXED_LINE: &str = "return 42;";

struct Args {
    project_root: PathBuf,
    command: String,
    args: Vec<String>,
    outside_probe: PathBuf,
    block: bool,
    burn: bool,
    allocate_mb: Option<usize>,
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
    })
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

fn handle(args: &Args, env_isolated: bool) -> Value {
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
    if let Err(err) = apply_sandbox(SandboxProfile::BuildTest, &args.project_root) {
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
    if args.block {
        loop {
            std::thread::park();
        }
    }
    let payload = handle(&args, env_isolated);
    println!("{payload}");
    if io::stdout().flush().is_err() {
        return ExitCode::from(4);
    }
    ExitCode::SUCCESS
}
