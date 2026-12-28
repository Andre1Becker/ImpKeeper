//! `impkeeper setup` without a manifest, on a pseudo-terminal.

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;
use tempfile::{TempDir, tempdir};

#[path = "support/pty.rs"]
mod pty;
use pty::Session;

const PASSPHRASE: &str = "canary-passphrase-7f3a9c1e5b";
const BINARY: &str = env!("CARGO_BIN_EXE_impkeeper");
const ARGS: [&str; 5] = ["setup", "--db", "state.db", "--audit-db", "audit.db"];

fn fixture() -> TempDir {
    let dir = tempdir().expect("dir");
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).expect("mode");
    dir
}

fn start(dir: &Path) -> Session {
    Session::start(dir, &ARGS)
}

fn finish(session: Session, last: &str) -> (bool, String, String) {
    let (success, stdout, shown) = session.finish(last);
    assert!(!shown.contains(PASSPHRASE), "{shown}");
    assert!(!stdout.contains(PASSPHRASE));
    (success, stdout, shown)
}

fn answers_before_passphrase(session: &mut Session) {
    session.answer("Deployment mode", "");
    session.answer("enrollment token file", "");
    session.answer("Vault file", "");
    session.answer("passphrase file", "");
}

fn answers_after_passphrase(session: &mut Session) {
    session.answer("Agent profile name", "Helper");
    session.answer("Project name", "App");
    session.answer("Project root", "app");
    session.answer("Policy preset", "");
}

fn passphrase(session: &mut Session) {
    session.answer("New vault passphrase", PASSPHRASE);
    session.answer("Repeat the passphrase", PASSPHRASE);
}

fn names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .expect("read")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_declined_or_abandoned_wizard_writes_nothing() {
    let dir = fixture();
    let mut session = start(dir.path());
    answers_before_passphrase(&mut session);
    session.answer("New vault passphrase", PASSPHRASE);
    session.answer("Repeat the passphrase", "something else");
    passphrase(&mut session);
    answers_after_passphrase(&mut session);
    session.answer("Apply and activate", "");
    let (success, ..) = finish(session, "activation_not_confirmed");
    assert!(!success);
    assert!(names(dir.path()).is_empty());

    // Interrupt and end of input, both while the passphrase is hidden.
    for byte in [0x03, 0x04] {
        let mut session = start(dir.path());
        answers_before_passphrase(&mut session);
        session.expect("New vault passphrase");
        assert!(!session.echoes());
        session.master.write_all(&[byte]).expect("control");
        session.expect("setup_aborted");
        assert!(session.echoes());
        assert!(!session.child.wait().expect("wait").success());
        assert!(names(dir.path()).is_empty());
    }
}

#[test]
fn a_partial_setup_resumes_without_asking_recorded_steps_and_activates() {
    let dir = fixture();
    let dir = dir.path();
    let status = Command::new(BINARY)
        .current_dir(dir)
        .args(["migrate", "--db", "state.db"])
        .status()
        .expect("migrate");
    assert!(status.success());
    let db = rusqlite::Connection::open(dir.join("state.db")).expect("state");
    db.execute_batch(
        "CREATE TRIGGER no_project BEFORE INSERT ON projects
         BEGIN SELECT RAISE(ABORT, 'x'); END;",
    )
    .expect("trigger");
    let mut session = start(dir);
    answers_before_passphrase(&mut session);
    passphrase(&mut session);
    answers_after_passphrase(&mut session);
    session.answer("Apply and activate", "y");
    session.expect("registry_unavailable");
    assert!(!session.child.wait().expect("wait").success());
    db.execute_batch("DROP TRIGGER no_project;").expect("drop");
    let written = dir.join("vault.pass");
    assert_eq!(std::fs::read_to_string(&written).expect("file"), PASSPHRASE);
    let mode = std::fs::metadata(&written).expect("meta").permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);

    let mut session = start(dir);
    session.answer("Project name", "App");
    session.answer("Project root", "app");
    session.answer("Policy preset", "");
    session.answer("Apply and activate", "y");
    let (success, stdout, shown) = finish(session, "");
    assert!(success, "{shown}");
    assert!(!shown.contains("Deployment mode") && !shown.contains("Agent profile name"));
    let report: Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(report["state"], "activated");
    assert_eq!(report["doctor"]["passed"], true);
    for name in names(dir) {
        if name != "vault.pass" && dir.join(&name).is_file() {
            let bytes = std::fs::read(dir.join(&name)).expect("read");
            let holds = bytes
                .windows(PASSPHRASE.len())
                .any(|w| w == PASSPHRASE.as_bytes());
            assert!(!holds, "{name}");
        }
    }
}

#[test]
fn an_invalid_passphrase_path_creates_no_file() {
    let dir = fixture();
    let mut session = start(dir.path());
    session.answer("Deployment mode", "");
    session.answer("enrollment token file", "");
    session.answer("Vault file", "");
    session.answer("passphrase file", "vault.pas\x1b[Ds");
    passphrase(&mut session);
    answers_after_passphrase(&mut session);
    let (success, ..) = finish(session, "invalid_path: passphrase_file");
    assert!(!success);
    assert!(names(dir.path()).is_empty());
}

#[test]
fn without_a_terminal_the_wizard_is_refused() {
    let dir = fixture();
    let output = Command::new(BINARY)
        .current_dir(dir.path())
        .args(ARGS)
        .stdin(Stdio::null())
        .output()
        .expect("spawn");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("terminal_required"));
    assert!(names(dir.path()).is_empty());
}
