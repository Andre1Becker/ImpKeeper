//! `impkeeper setup` without a manifest, on a pseudo-terminal.

mod support;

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
    session.answer("Index project knowledge", "");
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
    session.answer("Index project knowledge", "");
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

const MANIFEST: &str = r#"version = 1
deployment_mode = "local"
activate = true

[owner_authentication]
enrollment_token_file = "owner.token"

[vault]
file = "vault.bin"
passphrase_file = "vault.pass"
unlock_mode = "manual"

[[agent_profiles]]
name = "Helper"

[[projects]]
name = "App"
root = "app"
policy_preset = "standard"
agent_profile = "helper"

[projects.indexing]
include = ["src/**", "docs/**"]
exclude = ["**/*.snap"]
"#;

/// The JSON without creation times, the only values that differ between runs.
fn timeless(text: &[u8]) -> Value {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.remove("created_at");
                map.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut value = serde_json::from_slice(text).expect("json");
    strip(&mut value);
    value
}

fn manifest_run(dir: &Path, args: &[&str]) -> Value {
    let output = Command::new(BINARY)
        .current_dir(dir)
        .args(args)
        .output()
        .expect("spawn");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    timeless(&output.stdout)
}

fn answer_indexing(session: &mut Session) {
    session.answer("Index project knowledge", "y");
    session.answer("Include patterns", "src/**, docs/**");
    session.answer("Exclude patterns", "**/*.snap");
}

fn answer_project(session: &mut Session) {
    session.answer("Project name", "App");
    session.answer("Project root", "app");
    session.answer("Policy preset", "");
    answer_indexing(session);
}

const MANIFEST_DRY_RUN: [&str; 8] = [
    "setup",
    "--manifest",
    "setup.toml",
    "--db",
    "state.db",
    "--audit-db",
    "audit.db",
    "--dry-run",
];

#[test]
fn manifest_and_wizard_agree_on_fresh_partial_and_activated_installations() {
    let dir = fixture();
    let dir = dir.path();
    std::fs::write(dir.join("setup.toml"), MANIFEST).expect("manifest");
    let dry = [ARGS.as_slice(), &["--dry-run"]].concat();

    // Fresh: the passphrase file exists for both, so neither asks for it.
    let pass = dir.join("vault.pass");
    std::fs::write(&pass, PASSPHRASE).expect("pass");
    std::fs::set_permissions(&pass, std::fs::Permissions::from_mode(0o600)).expect("mode");
    let mut session = Session::start(dir, &dry);
    answers_before_passphrase(&mut session);
    session.answer("Agent profile name", "Helper");
    answer_project(&mut session);
    let (success, stdout, shown) = finish(session, "");
    assert!(success, "{shown}");
    let manifest = manifest_run(dir, &MANIFEST_DRY_RUN);
    assert_eq!(timeless(stdout.as_bytes()), manifest);
    assert_eq!(
        manifest["create"]["projects"][0]["indexing"]["exclude"][0],
        "**/*.snap"
    );

    // Partial: the profile is recorded, the project is not.
    manifest_run(dir, &["migrate", "--db", "state.db"]);
    let db = rusqlite::Connection::open(dir.join("state.db")).expect("state");
    db.execute_batch(
        "CREATE TRIGGER no_project BEFORE INSERT ON projects
         BEGIN SELECT RAISE(ABORT, 'x'); END;",
    )
    .expect("trigger");
    let apply = &MANIFEST_DRY_RUN[..7];
    let output = Command::new(BINARY)
        .current_dir(dir)
        .args(apply)
        .output()
        .expect("spawn");
    assert!(!output.status.success());
    db.execute_batch("DROP TRIGGER no_project;").expect("drop");
    let mut session = Session::start(dir, &dry);
    answer_project(&mut session);
    let (success, stdout, shown) = finish(session, "");
    assert!(success, "{shown}");
    assert_eq!(
        timeless(stdout.as_bytes()),
        manifest_run(dir, &MANIFEST_DRY_RUN)
    );

    // Activated: `project new` agrees with its manifest form, and a copied
    // profile equals its source.
    manifest_run(dir, apply);
    let manifest = "version = 1\n[[projects]]\nname = 'Web'\nroot = 'web'\n\
                    policy_preset = 'standard'\nagent_profile = 'helper'\n\
                    [projects.indexing]\ninclude = ['src/**', 'docs/**']\n\
                    exclude = ['**/*.snap']\n";
    std::fs::write(dir.join("web.toml"), manifest).expect("manifest");
    let project = [
        "project",
        "new",
        "--db",
        "state.db",
        "--audit-db",
        "audit.db",
        "--dry-run",
    ];
    let mut session = Session::start(dir, &project);
    session.answer("Project name", "Web");
    session.answer("Project root", "web");
    session.answer("Policy preset", "");
    session.answer("Agent profile (", "");
    session.answer("Agent profile", "helper");
    answer_indexing(&mut session);
    let (success, stdout, shown) = session.finish("");
    assert!(success, "{shown}");
    assert_eq!(
        timeless(stdout.as_bytes()),
        manifest_run(dir, &[&project[..], &["--manifest", "web.toml"]].concat())
    );

    let profile = [
        "profile",
        "new",
        "--db",
        "state.db",
        "--audit-db",
        "audit.db",
        "--dry-run",
    ];
    // Non-default values, so a copy that drops a field differs.
    db.execute(
        "UPDATE agent_profiles SET instructions = 'Ask first.',
             preferred_model = 'model-x', autonomy_level = 'observer'
         WHERE slug = 'helper'",
        [],
    )
    .expect("source");
    let mut session = Session::start(dir, &profile);
    session.answer("Agent profile (", "copy");
    session.answer("Copy which profile", "helper");
    session.answer("New agent profile name", "Second");
    let (success, stdout, shown) = session.finish("");
    assert!(success, "{shown}");
    let listed = manifest_run(dir, &["profile", "list", "--db", "state.db"]);
    let mut wanted = listed["agent_profiles"][0].clone();
    wanted["name"] = "Second".into();
    wanted["slug"] = "second".into();
    assert_eq!(wanted["preferred_model"], "model-x");
    assert_eq!(
        timeless(stdout.as_bytes())["create"]["agent_profiles"][0],
        wanted
    );
}

#[test]
fn a_remote_root_is_refused_and_indexing_survives_a_resume() {
    let dir = fixture();
    let dir = dir.path();
    let mut session = start(dir);
    answers_before_passphrase(&mut session);
    passphrase(&mut session);
    session.answer("Agent profile name", "Helper");
    session.answer("Project name", "App");
    session.answer("Project root", "host:path");
    session.answer("Policy preset", "");
    session.answer("Index project knowledge", "");
    let (success, ..) = finish(session, "invalid_root");
    assert!(!success);
    assert!(names(dir).is_empty());

    let project = [
        "project",
        "new",
        "--db",
        "state.db",
        "--audit-db",
        "audit.db",
    ];
    let missing = Command::new(BINARY)
        .current_dir(dir)
        .args(project)
        .stdin(Stdio::null())
        .output()
        .expect("spawn project new");
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("setup.incomplete"),
        "{}",
        String::from_utf8_lossy(&missing.stderr)
    );
    assert!(dir.join("audit.db").is_file());
    assert!(
        names(dir)
            .iter()
            .all(|name| matches!(name.as_str(), "audit.db" | "audit.db-wal" | "audit.db-shm"))
    );

    // On an activated installation the wizard still refuses a remote root.
    let project_dir = tempfile::tempdir().expect("project dir");
    support::activation::activate_db(&project_dir.path().join("state.db"));
    let mut session = Session::start(project_dir.path(), &project);
    session.answer("Project name", "App");
    session.answer("Project root", "host:path");
    let (success, ..) = session.finish("invalid_root");
    assert!(!success);
    assert!(!project_dir.path().join("app").exists());
    assert!(!project_dir.path().join("audit.db").exists());

    manifest_run(dir, &["migrate", "--db", "state.db"]);
    let db = rusqlite::Connection::open(dir.join("state.db")).expect("state");
    db.execute_batch(
        "CREATE TRIGGER no_activation BEFORE UPDATE ON setup_record
         BEGIN SELECT RAISE(ABORT, 'x'); END;",
    )
    .expect("trigger");
    let mut session = start(dir);
    answers_before_passphrase(&mut session);
    passphrase(&mut session);
    session.answer("Agent profile name", "Helper");
    answer_project(&mut session);
    session.answer("Apply and activate", "y");
    let (success, ..) = finish(session, "");
    assert!(!success);
    db.execute_batch("DROP TRIGGER no_activation;")
        .expect("drop");
    // The recorded project is taken from the registry, filters included.
    let mut session = start(dir);
    session.answer("Apply and activate", "y");
    let (success, _, shown) = finish(session, "");
    assert!(success, "{shown}");
    let listed = manifest_run(dir, &["project", "list", "--db", "state.db"]);
    assert_eq!(listed["projects"][0]["indexing"]["include"][1], "docs/**");
}
