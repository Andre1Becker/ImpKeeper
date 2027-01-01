//! Sandboxed fixture-only browser worker. Applies the WP02 browser sandbox
//! profile (read-only Landlock confinement plus seccomp), requires observed
//! kernel denial of an outside read and a loopback connect, then reads one
//! bounded saved fixture page and emits counts after the `started` handshake.
//! Raw page text never leaves the worker.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use impkeeper_security::sandbox::{SandboxProfile, apply_sandbox};
use serde::Deserialize;
use serde_json::json;

const MAX_PAGE_BYTES: usize = 4096;

struct Args {
    host: String,
    project_root: PathBuf,
    page: String,
    outside_probe: PathBuf,
    block: bool,
    burn: bool,
    allocate_mb: Option<usize>,
    resident_mb: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    host: String,
    title: String,
    text: String,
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

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 128
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn parse_args() -> Option<Args> {
    let mut args = std::env::args_os().skip(1);
    let mut mode: Option<String> = None;
    let mut host: Option<String> = None;
    let mut project_root: Option<PathBuf> = None;
    let mut page: Option<String> = None;
    let mut outside_probe: Option<PathBuf> = None;
    let mut block = false;
    let mut burn = false;
    let mut allocate_mb = None;
    let mut resident_mb = None;
    while let Some(flag) = args.next() {
        match flag.to_str()? {
            "--mode" => {
                if mode.is_some() {
                    return None;
                }
                mode = Some(args.next()?.into_string().ok()?);
            }
            "--host" => {
                if host.is_some() {
                    return None;
                }
                host = Some(args.next()?.into_string().ok()?);
            }
            "--project-root" => {
                if project_root.is_some() {
                    return None;
                }
                project_root = Some(PathBuf::from(args.next()?));
            }
            "--page" => {
                if page.is_some() {
                    return None;
                }
                page = Some(args.next()?.into_string().ok()?);
            }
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
    if mode?.as_str() != "navigate" {
        return None;
    }
    let host = host?;
    let page = page?;
    if !valid_host(&host) || !safe_relative_path(&page) {
        return None;
    }
    Some(Args {
        host,
        project_root: project_root?,
        page,
        outside_probe: outside_probe?,
        block,
        burn,
        allocate_mb,
        resident_mb,
    })
}

fn navigate_payload(args: &Args) -> serde_json::Value {
    let path = args.project_root.join(&args.page);
    let Ok(file) = File::open(&path) else {
        return json!({"ok": false, "action": "browser_navigate", "error": "page_unavailable"});
    };
    let mut bytes = Vec::new();
    if file
        .take((MAX_PAGE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return json!({"ok": false, "action": "browser_navigate", "error": "page_unavailable"});
    }
    if bytes.len() > MAX_PAGE_BYTES {
        return json!({"ok": false, "action": "browser_navigate", "error": "page_oversized"});
    }
    let Ok(page) = serde_json::from_slice::<Page>(&bytes) else {
        return json!({"ok": false, "action": "browser_navigate", "error": "page_invalid"});
    };
    if !valid_host(&page.host) || page.title.len() > 256 || page.text.len() > MAX_PAGE_BYTES {
        return json!({"ok": false, "action": "browser_navigate", "error": "page_invalid"});
    }
    if page.host != args.host {
        return json!({
            "ok": false,
            "action": "browser_navigate",
            "error": "host_identity_mismatch"
        });
    }
    json!({
        "ok": true,
        "action": "browser_navigate",
        "host": page.host,
        "page_bytes": bytes.len(),
        "page_lines": page.text.lines().count(),
        "outside_denied": true,
        "network_denied": true
    })
}

fn main() -> ExitCode {
    let Some(args) = parse_args() else {
        eprintln!(
            "usage: impkeeper-browser-worker --project-root <dir> --mode navigate --host <host> --page <rel> --outside-probe <file> [--block]"
        );
        return ExitCode::from(2);
    };
    if let Err(err) = apply_sandbox(SandboxProfile::Browser, &args.project_root) {
        eprintln!("browser worker: refusing to start: {err}");
        return ExitCode::from(2);
    }
    // The probe must observe the kernel denying the read; an allowed read, a
    // missing path or any other outcome fails closed.
    match fs::read(&args.outside_probe) {
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {}
        _ => {
            eprintln!("browser worker: outside probe was not denied");
            return ExitCode::from(3);
        }
    }
    // With seccomp installed, socket/connect fail with EPERM/EACCES. A
    // connection or any other error means denial was not observed.
    match TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], 9)),
        Duration::from_millis(20),
    ) {
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {}
        _ => {
            eprintln!("browser worker: network probe was not denied");
            return ExitCode::from(3);
        }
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
    let payload = navigate_payload(&args);
    println!("{payload}");
    if io::stdout().flush().is_err() {
        return ExitCode::from(4);
    }
    ExitCode::SUCCESS
}
