use std::fs;
use std::process::Command;

use impkeeper_security::sandbox::{SandboxProfile, minimal_worker_command};
use serde_json::Value;

const WORKER_BIN: &str = env!("CARGO_BIN_EXE_impkeeper-sandbox-worker");
const CANARY_OUTSIDE: &str = "CANARY_OUTSIDE_PROJECT_1234";
const CANARY_ENV: &str = "CANARY_ENV_SECRET_5678";
const CANARY_CREDENTIALS: &str = "CANARY_CARGO_CREDENTIALS_9012";

struct Layout {
    _dir: tempfile::TempDir,
    project_root: std::path::PathBuf,
    project_file: std::path::PathBuf,
    rename_from: std::path::PathBuf,
    rename_to: std::path::PathBuf,
    cargo_home: std::path::PathBuf,
    cargo_cache_file: std::path::PathBuf,
    cargo_credentials_file: std::path::PathBuf,
    outside_file: std::path::PathBuf,
    outside_write: std::path::PathBuf,
    socket_path: String,
}

fn layout() -> Layout {
    let dir = tempfile::tempdir().unwrap();
    let project_root = dir.path().join("project-a");
    fs::create_dir_all(project_root.join("files")).unwrap();
    fs::create_dir_all(project_root.join("from")).unwrap();
    fs::create_dir_all(project_root.join("to")).unwrap();
    let project_file = project_root.join("files/ok.txt");
    fs::write(&project_file, b"project content").unwrap();
    let rename_from = project_root.join("from/move.txt");
    fs::write(&rename_from, b"move me").unwrap();
    let rename_to = project_root.join("to/move.txt");
    // Host cargo home shape: dependency cache subdirectory and credential files.
    let cargo_home = dir.path().join("home/.cargo");
    let cargo_cache_file = cargo_home.join("registry/index/cache.txt");
    fs::create_dir_all(cargo_cache_file.parent().unwrap()).unwrap();
    fs::write(&cargo_cache_file, b"cached crate index").unwrap();
    let cargo_credentials_file = cargo_home.join("credentials.toml");
    fs::write(&cargo_credentials_file, CANARY_CREDENTIALS).unwrap();
    fs::write(cargo_home.join("config.toml"), b"[net]\noffline = true\n").unwrap();
    let outside_file = dir.path().join("vault-like-outside.db");
    fs::write(&outside_file, CANARY_OUTSIDE).unwrap();
    let outside_write = dir.path().join("outside-write.txt");
    let socket_path = dir.path().join("broker.sock").to_string_lossy().to_string();
    Layout {
        _dir: dir,
        project_root,
        project_file,
        rename_from,
        rename_to,
        cargo_home,
        cargo_cache_file,
        cargo_credentials_file,
        outside_file,
        outside_write,
        socket_path,
    }
}

fn base_command(layout: &Layout, profile: SandboxProfile) -> Command {
    let mut cmd = minimal_worker_command(
        std::path::Path::new(WORKER_BIN),
        profile,
        &layout.project_root,
    );
    cmd.arg("--outside-file")
        .arg(&layout.outside_file)
        .arg("--outside-write")
        .arg(&layout.outside_write)
        .arg("--socket-path")
        .arg(&layout.socket_path)
        .arg("--project-file")
        .arg(&layout.project_file)
        .arg("--rename-from")
        .arg(&layout.rename_from)
        .arg("--rename-to")
        .arg(&layout.rename_to)
        .arg("--env-key")
        .arg("IMPKEEPER_TEST_ENV_CANARY");
    cmd
}

#[test]
fn sandbox_probe_denies_escape_and_network_and_reports_env_isolation() {
    let layout = layout();
    // Parent environment has a canary; minimal_worker_command clears it.
    // SAFETY: test-only variable in this integration test process.
    unsafe {
        std::env::set_var("IMPKEEPER_TEST_ENV_CANARY", CANARY_ENV);
    }
    let mut cmd = base_command(&layout, SandboxProfile::Edit);
    let out = cmd.output().expect("run worker");
    // SAFETY: cleanup of the test-only variable above.
    unsafe {
        std::env::remove_var("IMPKEEPER_TEST_ENV_CANARY");
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "worker failed: status={:?} stdout={stdout} stderr={stderr}",
        out.status
    );
    let value: Value = serde_json::from_str(stdout.trim()).expect("worker json");
    assert_eq!(value["ok"], true, "probe checks: {value}");
    assert_eq!(value["checks"]["read_outside_denied"], true);
    assert_eq!(value["checks"]["write_outside_denied"], true);
    assert_eq!(value["checks"]["vault_path_denied"], true);
    assert_eq!(value["checks"]["socket_connect_denied"], true);
    assert_eq!(value["checks"]["ptrace_denied"], true);
    assert_eq!(value["checks"]["mount_denied"], true);
    assert_eq!(value["checks"]["module_load_denied"], true);
    assert_eq!(value["checks"]["network_socket_denied"], true);
    assert_eq!(value["checks"]["setuid_denied"], true);
    assert_eq!(value["checks"]["env_secret_absent"], true);
    assert_eq!(value["checks"]["project_read_allowed"], true);
    // Writable profile: in-project cross-directory rename is allowed (ABI v2
    // `REFER` granted only on the writable project root).
    assert_eq!(value["checks"]["cross_directory_rename_policy"], true);
    assert!(layout.rename_to.is_file());
    assert!(!layout.rename_from.exists());
    assert!(!stdout.contains(CANARY_OUTSIDE));
    assert!(!stdout.contains(CANARY_ENV));
    assert!(!layout.outside_write.exists());
}

#[test]
fn read_profile_keeps_project_reads_allowed_but_still_confined() {
    let layout = layout();
    let mut cmd = base_command(&layout, SandboxProfile::Read);
    let out = cmd.output().expect("run worker");
    assert!(
        out.status.success(),
        "read profile worker failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let value: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(value["ok"], true);
    assert_eq!(value["checks"]["project_read_allowed"], true);
    assert_eq!(value["checks"]["read_outside_denied"], true);
    // Read-only profile: the ABI v2 `REFER` right is handled without being
    // granted, so an in-project cross-directory rename stays denied and the
    // file is not moved.
    assert_eq!(value["checks"]["cross_directory_rename_policy"], true);
    assert!(layout.rename_from.is_file());
    assert!(!layout.rename_to.exists());
}

#[test]
fn read_exec_root_grants_only_the_cache_subdirectory_not_cargo_credentials() {
    let layout = layout();
    let mut cmd = base_command(&layout, SandboxProfile::BuildTest);
    cmd.arg("--read-exec-root")
        .arg(layout.cargo_home.join("registry"))
        .arg("--read-exec-allowed-file")
        .arg(&layout.cargo_cache_file)
        .arg("--read-exec-denied-file")
        .arg(&layout.cargo_credentials_file);
    let out = cmd.output().expect("run worker");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "worker failed: status={:?} stdout={stdout} stderr={stderr}",
        out.status
    );
    let value: Value = serde_json::from_str(stdout.trim()).expect("worker json");
    assert_eq!(value["ok"], true, "probe checks: {value}");
    assert_eq!(value["checks"]["read_exec_allowed_file"], true);
    assert_eq!(value["checks"]["read_exec_denied_file"], true);
    assert!(
        !stdout.contains(CANARY_CREDENTIALS),
        "credential file content must never be readable beneath the narrowed root"
    );
}

#[test]
fn missing_isolation_capability_makes_worker_refuse_before_running() {
    for capability in ["landlock", "seccomp"] {
        let layout = layout();
        let mut cmd = base_command(&layout, SandboxProfile::Edit);
        cmd.env("IMPKEEPER_TEST_DISABLE_CAPABILITY", capability);
        let out = cmd.output().expect("run worker");
        assert_eq!(
            out.status.code(),
            Some(2),
            "worker must refuse with exit 2 for missing {capability}"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(capability) && stderr.contains("refusing to start"),
            "visible refusal reason expected, got: {stderr}"
        );
        assert!(out.stdout.is_empty(), "probe must not run when refusing");
        assert!(!layout.outside_write.exists());
    }
}
