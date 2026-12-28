//! `impkeeper` without a subcommand on a pseudo-terminal (Q297 interactive start).

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;
use tempfile::{TempDir, tempdir};

#[path = "support/pty.rs"]
mod pty;
use pty::Session;

const PASSPHRASE: &str = "canary-passphrase-4d1e8b6a20";
const BINARY: &str = env!("CARGO_BIN_EXE_impkeeper");

fn fixture() -> TempDir {
    let dir = tempdir().expect("dir");
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).expect("mode");
    dir
}

fn xdg(dir: &Path) -> String {
    dir.join("xdg").display().to_string()
}

fn start(dir: &Path, xdg_data_home: &str) -> Session {
    Session::start_with_env(dir, &[], &[("XDG_DATA_HOME", xdg_data_home)], &[])
}

fn answers_before_passphrase(session: &mut Session) {
    session.answer("Deployment mode", "");
    session.answer("enrollment token file", "");
    session.answer("Vault file", "");
    session.answer("passphrase file", "");
}

fn passphrase(session: &mut Session) {
    session.answer("New vault passphrase", PASSPHRASE);
    session.answer("Repeat the passphrase", PASSPHRASE);
}

fn answers_after_passphrase(session: &mut Session) {
    session.answer("Agent profile name", "Helper");
    session.answer("Project name", "App");
    session.answer("Project root", "app");
    session.answer("Policy preset", "");
    session.answer("Index project knowledge", "");
}

fn setup_answers(session: &mut Session) {
    answers_before_passphrase(session);
    passphrase(session);
    answers_after_passphrase(session);
}

fn activate(mut session: Session) -> (bool, String, String) {
    session.answer("Apply and activate", "y");
    session.finish("")
}

#[test]
fn a_bare_terminal_start_runs_the_wizard_and_activates() {
    let dir = fixture();
    let xdg = xdg(dir.path());
    let mut session = start(dir.path(), &xdg);
    setup_answers(&mut session);
    let (success, stdout, shown) = activate(session);
    assert!(success, "{shown}");
    assert!(!shown.contains(PASSPHRASE) && !stdout.contains(PASSPHRASE));
    assert!(shown.contains("ImpKeeper data directory"), "{shown}");
    let report: Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(report["state"], "activated");
    assert_eq!(report["doctor"]["passed"], true);
    let data = dir.path().join("xdg").join("impkeeper");
    assert!(data.join("service.sqlite").is_file());
    assert!(data.join("audit.db").is_file());
    let mode = std::fs::metadata(&data).expect("meta").permissions();
    assert_eq!(mode.mode() & 0o777, 0o700);
}

#[test]
fn an_activated_install_prints_the_status_and_asks_nothing() {
    let dir = fixture();
    let xdg = xdg(dir.path());
    let mut session = start(dir.path(), &xdg);
    setup_answers(&mut session);
    let (success, ..) = activate(session);
    assert!(success);

    let session = start(dir.path(), &xdg);
    let (success, stdout, shown) = session.finish_within(Duration::from_secs(30));
    assert!(success, "{shown}");
    assert!(!shown.contains("Deployment mode"), "{shown}");
    assert!(!shown.contains("ImpKeeper setup."), "{shown}");
    let report: Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(report["state"], "activated");
    assert!(
        report["missing_steps"]
            .as_array()
            .expect("array")
            .is_empty()
    );
}

#[test]
fn a_partial_setup_in_the_default_data_directory_resumes() {
    let dir = fixture();
    let xdg = xdg(dir.path());
    let data = dir.path().join("xdg").join("impkeeper");
    std::fs::create_dir_all(&data).expect("data dir");
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700)).expect("mode");
    let state = data.join("service.sqlite");
    let status = Command::new(BINARY)
        .current_dir(dir.path())
        .args(["migrate", "--db", &state.display().to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("migrate");
    assert!(status.success());
    let db = rusqlite::Connection::open(&state).expect("state");
    db.execute_batch(
        "CREATE TRIGGER no_project BEFORE INSERT ON projects
         BEGIN SELECT RAISE(ABORT, 'x'); END;",
    )
    .expect("trigger");

    let mut session = start(dir.path(), &xdg);
    setup_answers(&mut session);
    session.answer("Apply and activate", "y");
    session.expect("registry_unavailable");
    assert!(!session.child.wait().expect("wait").success());
    db.execute_batch("DROP TRIGGER no_project;").expect("drop");

    let mut session = start(dir.path(), &xdg);
    session.answer("Project name", "App");
    session.answer("Project root", "app");
    session.answer("Policy preset", "");
    session.answer("Index project knowledge", "");
    let (success, stdout, shown) = activate(session);
    assert!(success, "{shown}");
    assert!(
        !shown.contains("Deployment mode") && !shown.contains("Agent profile name"),
        "{shown}"
    );
    let report: Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(report["state"], "activated");
}

#[test]
fn a_symlinked_xdg_data_home_activates_in_the_canonical_directory() {
    let dir = fixture();
    let real = dir.path().join("real");
    std::fs::create_dir(&real).expect("real");
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).expect("mode");
    let link = dir.path().join("xdg");
    std::os::unix::fs::symlink(&real, &link).expect("symlink");
    let mut session = start(dir.path(), &link.display().to_string());
    setup_answers(&mut session);
    let (success, stdout, shown) = activate(session);
    assert!(success, "{shown}");
    let report: Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(report["state"], "activated");
    assert!(real.join("impkeeper").join("service.sqlite").is_file());
    assert!(real.join("impkeeper").join("audit.db").is_file());
}

#[test]
fn without_a_terminal_the_bare_start_is_refused_and_writes_nothing() {
    let dir = fixture();
    let xdg = xdg(dir.path());
    let output = Command::new(BINARY)
        .current_dir(dir.path())
        .env("XDG_DATA_HOME", &xdg)
        .stdin(Stdio::null())
        .output()
        .expect("spawn");
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("subcommand"), "{stderr}");
    assert!(!dir.path().join("xdg").exists());
}

#[test]
fn a_terminal_on_one_stream_only_is_refused() {
    let dir = fixture();
    let xdg = xdg(dir.path());
    for stdin_terminal in [true, false] {
        let (master, slave) = pty::pty_pair();
        let mut command = Command::new(BINARY);
        command.current_dir(dir.path()).env("XDG_DATA_HOME", &xdg);
        if stdin_terminal {
            command
                .stdin(slave)
                .stderr(Stdio::piped())
                .stdout(Stdio::piped());
        } else {
            command
                .stdin(Stdio::null())
                .stderr(slave)
                .stdout(Stdio::piped());
        }
        let output = command.output().expect("spawn");
        drop(master);
        assert_eq!(
            output.status.code(),
            Some(2),
            "stdin terminal {stdin_terminal}"
        );
        assert!(!dir.path().join("xdg").exists());
    }
}

#[test]
fn an_empty_or_relative_xdg_data_home_falls_back_to_home() {
    for xdg_value in ["relative/xdg", ""] {
        let dir = fixture();
        let home = dir.path().join("home");
        std::fs::create_dir(&home).expect("home");
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).expect("mode");
        let home_text = home.display().to_string();
        let mut session = Session::start_with_env(
            dir.path(),
            &[],
            &[("XDG_DATA_HOME", xdg_value), ("HOME", &home_text)],
            &[],
        );
        setup_answers(&mut session);
        let (success, stdout, shown) = activate(session);
        assert!(success, "{shown}");
        let report: Value = serde_json::from_str(&stdout).expect("json");
        assert_eq!(report["state"], "activated");
        let data = home.join(".local").join("share").join("impkeeper");
        assert!(data.join("service.sqlite").is_file());
        assert!(data.join("audit.db").is_file());
    }
}

#[test]
fn a_data_directory_path_that_is_a_file_is_refused() {
    let dir = fixture();
    let xdg = dir.path().join("xdg");
    std::fs::create_dir(&xdg).expect("xdg");
    std::fs::set_permissions(&xdg, std::fs::Permissions::from_mode(0o700)).expect("mode");
    std::fs::write(xdg.join("impkeeper"), b"x").expect("file");
    let mut session = start(dir.path(), &xdg.display().to_string());
    session.expect("data_dir_unavailable");
    let status = session.child.wait().expect("wait");
    assert_eq!(status.code(), Some(1));
}

#[test]
fn a_group_writable_data_directory_is_refused_before_the_first_question() {
    let dir = fixture();
    let data = dir.path().join("xdg").join("impkeeper");
    std::fs::create_dir_all(&data).expect("data");
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o770)).expect("mode");
    let mut session = start(dir.path(), &xdg(dir.path()));
    session.expect("invalid_path: db");
    assert!(!session.shown().contains("Deployment mode"));
    let status = session.child.wait().expect("wait");
    assert_eq!(status.code(), Some(1));
}

#[test]
fn without_a_data_directory_location_nothing_is_written() {
    let dir = fixture();
    let mut session = Session::start_with_env(dir.path(), &[], &[], &["HOME", "XDG_DATA_HOME"]);
    session.expect("data_dir_unavailable");
    let status = session.child.wait().expect("wait");
    assert_eq!(status.code(), Some(1));
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .expect("read")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert!(names.is_empty(), "{names:?}");
}
