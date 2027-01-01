//! Sandboxed read-only report worker. Applies the WP02 read profile (Landlock
//! and seccomp) before opening the bound report, verifies that the cited
//! source file inside the project root declares the cited test on the cited
//! line (runner contract 6), then prints `started` followed by the raw
//! citation bytes. Any read or verification failure exits non-zero without
//! printing citation bytes. It never receives credentials or report paths
//! other than the project root and relative report name supplied by the parent.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use impkeeper_runtime::{Citation, MAX_REPORT_BYTES, MAX_SOURCE_BYTES, citation_declared_in};
use impkeeper_security::sandbox::{SandboxProfile, apply_sandbox};

struct Args {
    project_root: PathBuf,
    report: String,
    outside_probe: Option<PathBuf>,
    mode: String,
    allocate_mb: usize,
    resident_mb: Option<usize>,
}

fn safe_report_name(name: &str) -> bool {
    let components: Vec<&str> = name.split('/').collect();
    !name.is_empty()
        && name.len() <= 160
        && components.iter().all(|component| {
            !component.is_empty()
                && *component != "."
                && *component != ".."
                && component
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
        })
}

fn parse_args() -> Option<Args> {
    let mut args = std::env::args_os().skip(1);
    let mut project_root = None;
    let mut report = None;
    let mut outside_probe = None;
    let mut mode = "read".to_string();
    let mut allocate_mb = 256usize;
    let mut resident_mb = None;
    while let Some(flag) = args.next() {
        match flag.to_str()? {
            "--project-root" => project_root = Some(PathBuf::from(args.next()?)),
            "--report" => report = Some(args.next()?.into_string().ok()?),
            "--outside-probe" => outside_probe = Some(PathBuf::from(args.next()?)),
            "--allocate-mb" => {
                allocate_mb = args.next()?.into_string().ok()?.parse().ok()?;
            }
            "--resident-mb" => {
                resident_mb = Some(args.next()?.into_string().ok()?.parse().ok()?);
            }
            "--mode" => {
                let value = args.next()?.into_string().ok()?;
                match value.as_str() {
                    "read" | "block" | "silent-block" | "flood" | "burn" | "allocate" => {
                        mode = value;
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
    Some(Args {
        project_root: project_root?,
        report: report?,
        outside_probe,
        mode,
        allocate_mb,
        resident_mb,
    })
}

/// Reads the cited source file (bounded, UTF-8, inside the sandboxed project
/// root) and checks the cited declaration line. Fails closed on every error.
fn citation_verified(project_root: &std::path::Path, report: &[u8]) -> bool {
    let Some(citation) = Citation::parse(report) else {
        return false;
    };
    if !safe_report_name(&citation.file) {
        return false;
    }
    let Ok(file) = std::fs::File::open(project_root.join(&citation.file)) else {
        return false;
    };
    let mut source = Vec::new();
    if file
        .take((MAX_SOURCE_BYTES + 1) as u64)
        .read_to_end(&mut source)
        .is_err()
        || source.len() > MAX_SOURCE_BYTES
    {
        return false;
    }
    let Ok(source) = String::from_utf8(source) else {
        return false;
    };
    citation_declared_in(&source, &citation)
}

fn main() -> ExitCode {
    let Some(args) = parse_args() else {
        eprintln!(
            "usage: impkeeper-report-worker --project-root <dir> --report <name> [--outside-probe <path>] [--mode read|block|silent-block|flood]"
        );
        return ExitCode::from(2);
    };
    if !safe_report_name(&args.report) {
        eprintln!("report worker: invalid report name");
        return ExitCode::from(2);
    }
    // Capability refusal and sandbox application happen before any report I/O.
    if let Err(err) = apply_sandbox(SandboxProfile::Read, &args.project_root) {
        eprintln!("report worker: refusing to start: {err}");
        return ExitCode::from(2);
    }
    if let Some(probe) = &args.outside_probe
        && std::fs::read(probe).is_ok()
    {
        eprintln!("report worker: outside probe unexpectedly readable");
        return ExitCode::from(3);
    }
    if args.mode == "silent-block" {
        loop {
            std::thread::park();
        }
    }
    println!("started");
    if std::io::stdout().flush().is_err() {
        return ExitCode::from(4);
    }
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
    if args.mode == "block" {
        loop {
            std::thread::park();
        }
    }
    if args.mode == "flood" {
        let flood = vec![b'x'; MAX_REPORT_BYTES + 64];
        let mut stdout = std::io::stdout();
        let _ = stdout.write_all(&flood);
        let _ = stdout.flush();
        loop {
            std::thread::park();
        }
    }
    let path = args.project_root.join(&args.report);
    let Ok(file) = std::fs::File::open(path) else {
        return ExitCode::from(4);
    };
    let mut bytes = Vec::new();
    if file
        .take((MAX_REPORT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_REPORT_BYTES
    {
        return ExitCode::from(4);
    }
    if !citation_verified(&args.project_root, &bytes) {
        return ExitCode::from(5);
    }
    let mut stdout = std::io::stdout();
    if stdout.write_all(&bytes).is_err() || stdout.flush().is_err() {
        return ExitCode::from(4);
    }
    ExitCode::SUCCESS
}
