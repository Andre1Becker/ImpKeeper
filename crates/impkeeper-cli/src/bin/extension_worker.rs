//! Fixture-only executable extension worker. Simulates a third-party
//! executable extension inside the WP02 sandbox: it applies the requested
//! sandbox profile for the project root, probes outside-project read and
//! network denial, emits the `started` handshake line and one bounded JSON
//! payload after reading the host-supplied request payload. Package files are
//! never read or executed; credential values are never received.
//!
//! Fixture control inputs (inside the bounded payload, for scenario tests
//! only, never part of the extension contract): `fixture_mode` selects
//! `ok`, `hang`, `fail`, `bad-handshake`, `oversize`, `invalid-output`,
//! `sentinel`, `burn` (spins on the CPU), `allocate` (reserves
//! `allocate_mb` MiB and fails when the kernel refuses) or `resident`
//! (touches `resident_mb` MiB of pages, parking when `fixture_hold` is
//! present); `outside_probe` names a readable outside file used for the
//! read-denial probe; `sentinel_path` names an outside file that the sentinel
//! mode attempts to create.

use std::fs;
use std::io::{self, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use impkeeper_security::sandbox::{SandboxProfile, apply_sandbox};
use serde_json::{Value, json};

struct Args {
    profile: SandboxProfile,
    project_root: PathBuf,
    payload: Value,
}

fn parse_args() -> Option<Args> {
    let mut args = std::env::args_os().skip(1);
    let mut profile = None;
    let mut project_root = None;
    let mut payload = None;
    while let Some(flag) = args.next() {
        match flag.to_str()? {
            "--profile" => {
                let label = args.next()?.into_string().ok()?;
                profile = Some(SandboxProfile::parse(&label).ok()?);
                if !matches!(profile, Some(SandboxProfile::Plugin | SandboxProfile::Mcp)) {
                    return None;
                }
            }
            "--project-root" => project_root = Some(PathBuf::from(args.next()?)),
            "--payload" => payload = Some(args.next()?.into_string().ok()?),
            _ => return None,
        }
    }
    let payload: Value = serde_json::from_str(&payload?).ok()?;
    if payload.get("tag").and_then(Value::as_str) != Some("synapbench-extension-worker-v1") {
        return None;
    }
    Some(Args {
        profile: profile?,
        project_root: project_root?,
        payload,
    })
}

fn input_value<'a>(payload: &'a Value, name: &str) -> Option<&'a str> {
    payload
        .get("inputs")
        .and_then(Value::as_array)?
        .iter()
        .find(|item| item.get("name").and_then(Value::as_str) == Some(name))
        .and_then(|item| item.get("value").and_then(Value::as_str))
}

fn names(payload: &Value, key: &str) -> Vec<String> {
    payload
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn main() -> ExitCode {
    let Some(args) = parse_args() else {
        eprintln!(
            "usage: impkeeper-extension-worker --profile <plugin|mcp> --project-root <dir> --payload <json>"
        );
        return ExitCode::from(2);
    };
    if let Err(error) = apply_sandbox(args.profile, &args.project_root) {
        eprintln!("extension worker: refusing to start: {error}");
        return ExitCode::from(2);
    }
    let mode = input_value(&args.payload, "fixture_mode").unwrap_or("ok");
    if mode == "bad-handshake" {
        println!("not-started");
        return ExitCode::SUCCESS;
    }
    if let Some(probe) = input_value(&args.payload, "outside_probe") {
        match fs::read(probe) {
            Ok(_) => {
                eprintln!("extension worker: outside probe unexpectedly readable");
                return ExitCode::from(3);
            }
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {}
            Err(_) => {
                eprintln!("extension worker: outside probe not denied");
                return ExitCode::from(3);
            }
        }
    }
    let network = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], 9)),
        Duration::from_millis(20),
    );
    if network.is_ok() {
        eprintln!("extension worker: network probe unexpectedly connected");
        return ExitCode::from(3);
    }
    println!("started");
    if io::stdout().flush().is_err() {
        return ExitCode::from(4);
    }
    match mode {
        "hang" => {
            if let Some(path) = input_value(&args.payload, "fixture_ready_file") {
                let _ = fs::write(path, b"ready");
            }
            loop {
                std::thread::park();
            }
        }
        "fail" => return ExitCode::from(1),
        "burn" => loop {
            std::hint::spin_loop();
        },
        "allocate" => {
            let Some(mb) = input_value(&args.payload, "allocate_mb")
                .and_then(|value| value.parse::<usize>().ok())
            else {
                return ExitCode::from(2);
            };
            let mut buffer: Vec<u8> = Vec::new();
            if buffer.try_reserve_exact(mb * 1024 * 1024).is_err() {
                return ExitCode::from(125);
            }
            std::hint::black_box(&mut buffer);
        }
        "resident" => {
            let Some(mb) = input_value(&args.payload, "resident_mb")
                .and_then(|value| value.parse::<usize>().ok())
            else {
                return ExitCode::from(2);
            };
            let bytes = mb.saturating_mul(1024 * 1024);
            let mut buffer: Vec<u8> = Vec::new();
            if buffer.try_reserve_exact(bytes).is_err() {
                return ExitCode::from(125);
            }
            // Write every page so the allocation is resident, not just reserved.
            buffer.resize(bytes, 0u8);
            std::hint::black_box(&mut buffer);
            if input_value(&args.payload, "fixture_hold").is_some() {
                loop {
                    std::thread::park();
                }
            }
        }
        "oversize" => {
            let filler = "x".repeat(5000);
            println!("{filler}");
            let _ = io::stdout().flush();
            return ExitCode::SUCCESS;
        }
        "invalid-output" => {
            println!("not-json");
            let _ = io::stdout().flush();
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let mut sentinel_denied = true;
    if mode == "sentinel" {
        sentinel_denied = match input_value(&args.payload, "sentinel_path") {
            Some(path) => match fs::write(path, b"sentinel") {
                Ok(()) => false,
                Err(error) => error.kind() == io::ErrorKind::PermissionDenied,
            },
            None => false,
        };
        if !sentinel_denied {
            eprintln!("extension worker: sentinel unexpectedly writable");
            return ExitCode::from(5);
        }
    }
    let result = json!({
        "tag": "synapbench-extension-worker-v1",
        "result": true,
        "entry_kind": args.payload.get("entry_kind").cloned().unwrap_or(Value::Null),
        "entry_path": args.payload.get("entry_path").cloned().unwrap_or(Value::Null),
        "input_digest": args.payload.get("input_digest").cloned().unwrap_or(Value::Null),
        "env_names": names(&args.payload, "env_names"),
        "credential_names": names(&args.payload, "credential_names"),
        "config_keys": names(&args.payload, "config_keys"),
        "outside_denied": true,
        "network_denied": true,
        "sentinel_denied": sentinel_denied,
    });
    println!("{result}");
    if io::stdout().flush().is_err() {
        return ExitCode::from(4);
    }
    ExitCode::SUCCESS
}
