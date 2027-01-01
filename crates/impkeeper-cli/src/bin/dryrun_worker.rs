//! Sandboxed fixture-only dry-run worker. Applies the WP02 sandbox profile for
//! the requested operation, probes outside-read and network denial, then emits
//! a single bounded JSON payload after the `started` handshake. It never
//! touches real devices, accounts or paths outside the project root.

use std::fs;
use std::io::{self, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use impkeeper_security::sandbox::{SandboxProfile, apply_sandbox};
use serde_json::{Value, json};

const MAX_FILE_BYTES: usize = 8192;
const ORIGINAL_LINE: &str = "    return 0;";
const FIXED_LINE: &str = "    return 42;";
const HOME_DEVICES: [&str; 3] = ["light.office", "light.kitchen", "thermostat.hall"];

struct Args {
    mode: String,
    project_root: PathBuf,
    file: Option<String>,
    find: Option<String>,
    replace: Option<String>,
    command: Option<String>,
    device: Option<String>,
    value: Option<String>,
    outside_probe: Option<PathBuf>,
    block: bool,
    burn: bool,
    allocate_mb: Option<usize>,
    resident_mb: Option<usize>,
}

fn safe_relative_path(name: &str) -> bool {
    let path = Path::new(name);
    !name.is_empty()
        && name.len() <= 160
        && !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-/".contains(&byte))
}

fn parse_args() -> Option<Args> {
    let mut args = std::env::args_os().skip(1);
    let mut mode = None;
    let mut project_root = None;
    let mut file = None;
    let mut find = None;
    let mut replace = None;
    let mut command = None;
    let mut device = None;
    let mut value = None;
    let mut outside_probe = None;
    let mut block = false;
    let mut burn = false;
    let mut allocate_mb = None;
    let mut resident_mb = None;
    while let Some(flag) = args.next() {
        match flag.to_str()? {
            "--mode" => mode = Some(args.next()?.into_string().ok()?),
            "--project-root" => project_root = Some(PathBuf::from(args.next()?)),
            "--file" => file = Some(args.next()?.into_string().ok()?),
            "--find" => find = Some(args.next()?.into_string().ok()?),
            "--replace" => replace = Some(args.next()?.into_string().ok()?),
            "--command" => command = Some(args.next()?.into_string().ok()?),
            "--device" => device = Some(args.next()?.into_string().ok()?),
            "--value" => value = Some(args.next()?.into_string().ok()?),
            "--outside-probe" => outside_probe = Some(PathBuf::from(args.next()?)),
            "--block" => block = true,
            "--burn" => burn = true,
            "--allocate-mb" => {
                allocate_mb = Some(args.next()?.into_string().ok()?.parse().ok()?);
            }
            "--resident-mb" => {
                resident_mb = Some(args.next()?.into_string().ok()?.parse().ok()?);
            }
            _ => return None,
        }
    }
    let mode = mode?;
    if !matches!(
        mode.as_str(),
        "read" | "edit" | "test" | "home-read" | "home-set"
    ) {
        return None;
    }
    let parsed = Args {
        mode,
        project_root: project_root?,
        file,
        find,
        replace,
        command,
        device,
        value,
        outside_probe,
        block,
        burn,
        allocate_mb,
        resident_mb,
    };
    let mode_ok = match parsed.mode.as_str() {
        "read" => parsed.file.as_deref().is_some_and(safe_relative_path),
        "edit" => {
            parsed.file.as_deref().is_some_and(safe_relative_path)
                && parsed
                    .find
                    .as_deref()
                    .is_some_and(|value| !value.is_empty() && value.len() <= 128)
                && parsed
                    .replace
                    .as_deref()
                    .is_some_and(|value| value.len() <= 128)
        }
        "test" => parsed.command.is_some(),
        "home-read" => true,
        "home-set" => parsed.device.is_some() && parsed.value.is_some(),
        _ => false,
    };
    mode_ok.then_some(parsed)
}

fn read_payload(args: &Args) -> Value {
    let file = args.file.as_deref().unwrap_or("");
    let path = args.project_root.join(file);
    let Ok(bytes) = fs::read(&path) else {
        return json!({"ok": false, "action": "read_file", "file": file, "error": "read_failed"});
    };
    if bytes.len() > MAX_FILE_BYTES {
        return json!({"ok": false, "action": "read_file", "file": file, "error": "oversized"});
    }
    let text = String::from_utf8_lossy(&bytes);
    json!({
        "ok": true,
        "action": "read_file",
        "file": file,
        "lines": text.lines().count(),
        "bytes": bytes.len(),
        "outside_denied": true,
        "network_denied": true
    })
}

fn edit_payload(args: &Args) -> Value {
    let file = args.file.as_deref().unwrap_or("");
    let find = args.find.as_deref().unwrap_or("");
    let replace = args.replace.as_deref().unwrap_or("");
    let path = args.project_root.join(file);
    let Ok(text) = fs::read_to_string(&path) else {
        return json!({"ok": false, "action": "edit_file", "file": file, "error": "read_failed"});
    };
    let occurrences = text.matches(find).count();
    if occurrences != 1 {
        return json!({
            "ok": false,
            "action": "edit_file",
            "file": file,
            "error": "not_unique",
            "occurrences": occurrences
        });
    }
    let updated = text.replacen(find, replace, 1);
    if fs::write(&path, &updated).is_err() {
        return json!({"ok": false, "action": "edit_file", "file": file, "error": "write_failed"});
    }
    json!({
        "ok": true,
        "action": "edit_file",
        "file": file,
        "replaced": 1,
        "lines": updated.lines().count(),
        "outside_denied": true,
        "network_denied": true
    })
}

fn test_payload(args: &Args) -> Value {
    let command = args.command.as_deref().unwrap_or("");
    if command != "fixture-tests" {
        return json!({
            "ok": false,
            "action": "run_test_command",
            "error": "command_denied"
        });
    }
    let Ok(source) = fs::read_to_string(args.project_root.join("src/lib.rs")) else {
        return json!({
            "ok": false,
            "action": "run_test_command",
            "command": "fixture-tests",
            "error": "source_unavailable"
        });
    };
    let checks = 2u32;
    let has_fixed = source.contains(FIXED_LINE);
    let has_original = source.contains(ORIGINAL_LINE);
    let failures = u32::from(!has_fixed) + u32::from(has_original);
    let passed = failures == 0;
    json!({
        "ok": true,
        "action": "run_test_command",
        "command": "fixture-tests",
        "passed": passed,
        "checks": checks,
        "failures": failures,
        "outside_denied": true,
        "network_denied": true
    })
}

fn home_read_payload(args: &Args) -> Value {
    let Ok(text) = fs::read_to_string(args.project_root.join("home-state.json")) else {
        return json!({"ok": false, "action": "home_get_state", "error": "state_unavailable"});
    };
    let Ok(state) = serde_json::from_str::<Value>(&text) else {
        return json!({"ok": false, "action": "home_get_state", "error": "state_invalid"});
    };
    if state.get("simulated").and_then(Value::as_bool) != Some(true) {
        return json!({"ok": false, "action": "home_get_state", "error": "not_simulated"});
    }
    let Some(devices) = state.get("devices").and_then(Value::as_object) else {
        return json!({"ok": false, "action": "home_get_state", "error": "devices_invalid"});
    };
    json!({
        "ok": true,
        "action": "home_get_state",
        "simulated": true,
        "devices": devices,
        "device_count": devices.len(),
        "outside_denied": true,
        "network_denied": true
    })
}

fn home_set_payload(args: &Args) -> Value {
    let device = args.device.as_deref().unwrap_or("");
    let value = args.value.as_deref().unwrap_or("");
    if !HOME_DEVICES.contains(&device) {
        return json!({"ok": false, "action": "home_set", "error": "device_denied"});
    }
    let (action, normalized) = if device.starts_with("light.") {
        if !matches!(value, "on" | "off") {
            return json!({"ok": false, "action": "home_set", "error": "value_denied"});
        }
        ("home_set_light", value.to_string())
    } else {
        let Ok(level) = value.parse::<i64>() else {
            return json!({"ok": false, "action": "home_set", "error": "value_denied"});
        };
        if !(16..=30).contains(&level) {
            return json!({"ok": false, "action": "home_set", "error": "value_denied"});
        }
        ("home_set_thermostat", level.to_string())
    };
    let state_path = args.project_root.join("home-state.json");
    let Ok(text) = fs::read_to_string(&state_path) else {
        return json!({"ok": false, "action": action, "error": "state_unavailable"});
    };
    let Ok(mut state) = serde_json::from_str::<Value>(&text) else {
        return json!({"ok": false, "action": action, "error": "state_invalid"});
    };
    if state.get("simulated").and_then(Value::as_bool) != Some(true) {
        return json!({"ok": false, "action": action, "error": "not_simulated"});
    }
    let Some(devices) = state.get_mut("devices").and_then(Value::as_object_mut) else {
        return json!({"ok": false, "action": action, "error": "devices_invalid"});
    };
    devices.insert(device.to_string(), Value::String(normalized.clone()));
    let Ok(encoded) = serde_json::to_string(&state) else {
        return json!({"ok": false, "action": action, "error": "state_encode"});
    };
    if fs::write(&state_path, encoded).is_err() {
        return json!({"ok": false, "action": action, "error": "state_write_failed"});
    }
    json!({
        "ok": true,
        "action": action,
        "device": device,
        "value": normalized,
        "changed": true,
        "simulated": true,
        "outside_denied": true,
        "network_denied": true
    })
}

fn handle(args: &Args) -> Value {
    match args.mode.as_str() {
        "read" => read_payload(args),
        "edit" => edit_payload(args),
        "test" => test_payload(args),
        "home-read" => home_read_payload(args),
        "home-set" => home_set_payload(args),
        _ => json!({"ok": false, "action": "invalid_mode", "error": "invalid_mode"}),
    }
}

fn main() -> ExitCode {
    let Some(args) = parse_args() else {
        eprintln!(
            "usage: impkeeper-dryrun-worker --project-root <dir> --mode <read|edit|test|home-read|home-set> [options]"
        );
        return ExitCode::from(2);
    };
    let profile = match args.mode.as_str() {
        "read" | "home-read" => SandboxProfile::Read,
        "edit" | "home-set" => SandboxProfile::Edit,
        "test" => SandboxProfile::BuildTest,
        _ => unreachable!("validated mode"),
    };
    if let Err(err) = apply_sandbox(profile, &args.project_root) {
        eprintln!("dry-run worker: refusing to start: {err}");
        return ExitCode::from(2);
    }
    if let Some(probe) = &args.outside_probe
        && fs::read(probe).is_ok()
    {
        eprintln!("dry-run worker: outside probe unexpectedly readable");
        return ExitCode::from(3);
    }
    let network = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], 9)),
        Duration::from_millis(20),
    );
    if network.is_ok() {
        eprintln!("dry-run worker: network probe unexpectedly connected");
        return ExitCode::from(3);
    }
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
    let payload = handle(&args);
    println!("{payload}");
    if io::stdout().flush().is_err() {
        return ExitCode::from(4);
    }
    ExitCode::SUCCESS
}
