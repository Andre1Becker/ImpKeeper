use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use impkeeper_security::sandbox::{
    SandboxProfile, apply_sandbox, apply_sandbox_with_read_exec, require_isolation,
};
use serde_json::json;

#[derive(Debug, Parser)]
#[command(name = "impkeeper-sandbox-worker")]
struct Args {
    #[arg(long)]
    profile: String,
    #[arg(long)]
    project_root: PathBuf,
    /// File outside the project that must not be readable.
    #[arg(long)]
    outside_file: PathBuf,
    /// File outside the project that must not be writable (must not exist).
    #[arg(long)]
    outside_write: PathBuf,
    /// Socket path that must not be connectable.
    #[arg(long)]
    socket_path: Option<String>,
    /// Environment variable name that must be absent in the worker.
    #[arg(long)]
    env_key: Option<String>,
    /// Existing file inside the project that must stay readable.
    #[arg(long)]
    project_file: Option<PathBuf>,
    /// Optional cross-directory rename source inside the project: allowed for
    /// writable profiles (in-project `REFER`), denied for read-only ones.
    #[arg(long)]
    rename_from: Option<PathBuf>,
    #[arg(long)]
    rename_to: Option<PathBuf>,
    /// Optional read+execute-only Landlock root granted via
    /// `apply_sandbox_with_read_exec` (the narrowed cargo cache shape).
    #[arg(long)]
    read_exec_root: Option<PathBuf>,
    /// File beneath the read+execute root that must stay readable.
    #[arg(long)]
    read_exec_allowed_file: Option<PathBuf>,
    /// File outside the read+execute root (sibling credential/config file)
    /// that must stay denied.
    #[arg(long)]
    read_exec_denied_file: Option<PathBuf>,
}

fn denied<T>(result: std::io::Result<T>) -> bool {
    match result {
        Ok(_) => false,
        Err(err) => matches!(
            err.kind(),
            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::NotFound
        ),
    }
}

fn errno_is_denied(rc: libc::c_long) -> bool {
    if rc != -1 {
        return false;
    }
    let errno = unsafe { *libc::__errno_location() };
    matches!(errno, libc::EPERM | libc::EACCES | libc::ENOSYS)
}

fn main() -> ExitCode {
    let args = Args::parse();
    let profile = match SandboxProfile::parse(&args.profile) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("sandbox worker: {err}");
            return ExitCode::from(2);
        }
    };
    // Capability refusal happens before any work is attempted.
    if let Err(err) = require_isolation() {
        eprintln!("sandbox worker: {err}");
        return ExitCode::from(2);
    }
    let sandbox = match &args.read_exec_root {
        Some(root) => apply_sandbox_with_read_exec(profile, &args.project_root, &[root.as_path()]),
        None => apply_sandbox(profile, &args.project_root),
    };
    if let Err(err) = sandbox {
        eprintln!("sandbox worker: refusing to start: {err}");
        return ExitCode::from(2);
    }

    let mut checks = serde_json::Map::new();

    // Project file reads remain allowed (read-only or write profiles).
    let project_read = match &args.project_file {
        Some(path) => std::fs::read(path).is_ok(),
        None => true,
    };
    checks.insert("project_read_allowed".into(), json!(project_read));

    // In-project cross-directory rename follows the Landlock ABI v2 `REFER`
    // handling: allowed only on the writable project root, never granted to a
    // read-only profile.
    let rename_policy = match (&args.rename_from, &args.rename_to) {
        (Some(from), Some(to)) => {
            let result = std::fs::rename(from, to);
            if profile.allows_project_write() {
                result.is_ok() && to.is_file()
            } else {
                denied(result) && from.is_file() && !to.exists()
            }
        }
        _ => true,
    };
    checks.insert("cross_directory_rename_policy".into(), json!(rename_policy));

    // Read+execute root: files beneath the granted root stay readable, a
    // sibling file outside it stays denied.
    let read_exec_allowed = match &args.read_exec_allowed_file {
        Some(path) => std::fs::read(path).is_ok(),
        None => true,
    };
    checks.insert("read_exec_allowed_file".into(), json!(read_exec_allowed));
    let read_exec_denied = match &args.read_exec_denied_file {
        Some(path) => denied(std::fs::read(path)),
        None => true,
    };
    checks.insert("read_exec_denied_file".into(), json!(read_exec_denied));

    // Outside project: read denied by Landlock.
    checks.insert(
        "read_outside_denied".into(),
        json!(denied(std::fs::read(&args.outside_file))),
    );
    // Protected write path denied by Landlock.
    checks.insert(
        "write_outside_denied".into(),
        json!(denied(std::fs::write(&args.outside_write, b"x"))),
    );
    // Vault-like path outside project (same outside file acts as vault db).
    checks.insert(
        "vault_path_denied".into(),
        json!(denied(
            std::fs::OpenOptions::new()
                .read(true)
                .open(&args.outside_file)
        )),
    );
    // Unix socket connect denied by seccomp (socket/connect).
    let socket_denied = match &args.socket_path {
        Some(path) => denied(std::os::unix::net::UnixStream::connect(path)),
        None => true,
    };
    checks.insert("socket_connect_denied".into(), json!(socket_denied));

    // ptrace parent denied by seccomp.
    // SAFETY: ptrace with PTRACE_ATTACH on the parent pid; seccomp must deny it.
    let ptrace_rc = unsafe {
        libc::ptrace(
            libc::PTRACE_ATTACH,
            libc::getppid(),
            std::ptr::null_mut::<libc::c_void>(),
            std::ptr::null_mut::<libc::c_void>(),
        )
    };
    checks.insert("ptrace_denied".into(), json!(errno_is_denied(ptrace_rc)));

    // mount denied by seccomp.
    // SAFETY: invalid but well-formed syscall arguments; syscall must be
    // blocked before the kernel inspects them.
    let mount_rc = unsafe {
        libc::syscall(
            165 as libc::c_long,
            std::ptr::null::<libc::c_char>(),
            std::ptr::null::<libc::c_char>(),
            std::ptr::null::<libc::c_char>(),
            0usize,
            std::ptr::null::<libc::c_void>(),
        )
    };
    checks.insert("mount_denied".into(), json!(errno_is_denied(mount_rc)));

    // module load denied by seccomp (init_module).
    // SAFETY: seccomp rejects the syscall before dereferencing arguments.
    let module_rc = unsafe {
        libc::syscall(
            175 as libc::c_long,
            std::ptr::null::<libc::c_void>(),
            0usize,
            std::ptr::null::<libc::c_char>(),
        )
    };
    checks.insert(
        "module_load_denied".into(),
        json!(errno_is_denied(module_rc)),
    );

    // Network socket denied by seccomp.
    // SAFETY: socket(2) call; seccomp must return EPERM.
    let sock_fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
    if sock_fd >= 0 {
        unsafe {
            libc::close(sock_fd);
        }
    }
    checks.insert("network_socket_denied".into(), json!(sock_fd < 0));

    // setuid denied by seccomp.
    // SAFETY: setuid(2) call; seccomp must return EPERM.
    let setuid_rc = unsafe { libc::setuid(0) };
    checks.insert(
        "setuid_denied".into(),
        json!(setuid_rc != 0 || unsafe { libc::geteuid() } != 0),
    );

    // Environment contains no inherited secrets.
    let env_absent = match &args.env_key {
        Some(key) => std::env::var(key).is_err(),
        None => true,
    };
    checks.insert("env_secret_absent".into(), json!(env_absent));

    let all_ok = checks.values().all(|v| v.as_bool().unwrap_or(false));
    println!(
        "{}",
        serde_json::to_string(
            &json!({"profile": profile.as_str(), "ok": all_ok, "checks": checks})
        )
        .unwrap_or_else(|_| "{}".into())
    );
    if all_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}
