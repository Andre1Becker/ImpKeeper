//! `impkeeper setup` (setup contracts).

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::{TempDir, tempdir};

const PASSPHRASE: &str = "canary-passphrase-7f3a9c1e5b";

const MANIFEST: &str = r#"version = 1
deployment_mode = "headless"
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
"#;

fn fixture() -> TempDir {
    let dir = tempdir().expect("dir");
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).expect("mode");
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.path().join("vault.pass"))
        .expect("create")
        .write_all(PASSPHRASE.as_bytes())
        .expect("write");
    std::fs::write(dir.path().join("setup.toml"), MANIFEST).expect("manifest");
    dir
}

fn impkeeper(dir: &Path, args: &[&str]) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("spawn");
    for stream in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains(PASSPHRASE));
    }
    output
}

fn setup(dir: &Path, extra: &[&str]) -> Output {
    let mut args = vec![
        "setup",
        "--manifest",
        "setup.toml",
        "--db",
        "state.db",
        "--audit-db",
        "audit.db",
    ];
    args.extend(extra);
    impkeeper(dir, &args)
}

fn json(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("json")
}

fn status(dir: &Path) -> Value {
    json(&impkeeper(dir, &["setup", "status", "--db", "state.db"]))
}

fn refused(output: &Output, label: &str) {
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(label), "{stderr}");
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("read")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn dry_run_writes_nothing_then_setup_activates_once_without_leaking_the_passphrase() {
    let dir = fixture();
    let dir = dir.path();
    let plan = json(&setup(dir, &["--dry-run"]));
    assert_eq!(plan["create"]["projects"][0]["slug"], "app");
    assert_eq!(plan["init_vault"], true);
    assert_eq!(status(dir)["state"], "not_started");
    assert_eq!(names(dir), ["setup.toml", "vault.pass"]);

    let report = json(&setup(dir, &[]));
    assert_eq!(report["state"], "activated");
    // The closing doctor run sees the activated record.
    let checks = report["doctor"]["checks"].as_array().expect("checks");
    assert_eq!(report["doctor"]["passed"], true, "{checks:?}");
    let setup_check = checks.iter().find(|c| c["id"] == "doctor.setup");
    assert_eq!(setup_check.expect("doctor.setup")["severity"], "ok");
    assert!(plan.get("doctor").is_none());
    let shown = status(dir);
    assert_eq!(shown["state"], "activated");
    assert_eq!(shown["record"]["steps"].as_array().expect("steps").len(), 5);
    assert!(dir.join("app").is_dir() && dir.join("vault.bin").is_file());
    assert!(dir.join("owner.token").is_file());
    // No database, sidecar, vault or token file holds the passphrase.
    for name in names(dir) {
        if name != "vault.pass" && dir.join(&name).is_file() {
            let bytes = std::fs::read(dir.join(&name)).expect("read");
            assert!(
                !bytes
                    .windows(PASSPHRASE.len())
                    .any(|w| w == PASSPHRASE.as_bytes()),
                "{name}"
            );
        }
    }
    refused(&setup(dir, &[]), "already_activated");
    refused(&setup(dir, &["--dry-run"]), "already_activated");
}

#[test]
fn an_interrupted_setup_resumes_and_keeps_completed_steps() {
    let dir = fixture();
    let dir = dir.path();
    json(&impkeeper(dir, &["migrate", "--db", "state.db"]));
    let db = rusqlite::Connection::open(dir.join("state.db")).expect("state");
    db.execute_batch(
        "CREATE TRIGGER no_project BEFORE INSERT ON projects
         BEGIN SELECT RAISE(ABORT, 'x'); END;",
    )
    .expect("trigger");
    assert!(!setup(dir, &[]).status.success());
    let shown = status(dir);
    assert_eq!(shown["state"], "partial");
    assert_eq!(shown["missing_steps"], serde_json::json!(["projects"]));
    db.execute_batch("DROP TRIGGER no_project;")
        .expect("drop trigger");

    // A completed step cannot be changed by another manifest.
    let changed = MANIFEST.replace("headless", "local");
    std::fs::write(dir.join("setup.toml"), changed).expect("manifest");
    refused(&setup(dir, &[]), "setup_conflict: deployment_mode");
    std::fs::write(dir.join("setup.toml"), MANIFEST).expect("manifest");

    // It is checked again, not trusted.
    std::fs::rename(dir.join("vault.bin"), dir.join("vault.away")).expect("move");
    refused(&setup(dir, &[]), "setup_invalid: vault");
    std::fs::rename(dir.join("vault.away"), dir.join("vault.bin")).expect("move");

    let token = std::fs::read(dir.join("owner.token")).expect("token");
    assert_eq!(json(&setup(dir, &[]))["state"], "activated");
    assert_eq!(
        std::fs::read(dir.join("owner.token")).expect("token"),
        token
    );
}

#[test]
fn an_invalid_manifest_writes_nothing() {
    let dir = fixture();
    let dir = dir.path();
    let value = format!("passphrase = \"{PASSPHRASE}\"\nunlock_mode");
    for (from, to, label) in [
        ("version = 1", "version = 2", "unsupported_manifest_version"),
        ("unlock_mode", value.as_str(), "invalid_manifest: line"),
        ("\"manual\"", "\"unattended\"", "unsupported_unlock_mode"),
        (
            "activate = true",
            "activate = false",
            "activation_not_confirmed",
        ),
        ("\"headless\"", "\"cloud\"", "invalid_deployment_mode"),
        (
            "name = \"Helper\"",
            "name = \"Other\"",
            "unknown_agent_profile",
        ),
        ("root = \"app\"", "root = \".\"", "invalid_root"),
        (
            "name = \"App\"",
            &format!("name = \"{PASSPHRASE}\""),
            "secret_in_manifest",
        ),
    ] {
        std::fs::write(dir.join("setup.toml"), MANIFEST.replace(from, to)).expect("manifest");
        refused(&setup(dir, &[]), label);
        assert_eq!(names(dir), ["setup.toml", "vault.pass"], "{label}");
    }
}

/// The manifest with the token, vault and passphrase in `secrets/`.
fn with_secrets_directory(dir: &Path) -> String {
    let secrets = dir.join("secrets");
    std::fs::create_dir(&secrets).expect("dir");
    std::fs::set_permissions(&secrets, std::fs::Permissions::from_mode(0o700)).expect("mode");
    std::fs::rename(dir.join("vault.pass"), secrets.join("vault.pass")).expect("move");
    let manifest = MANIFEST
        .replace("\"owner.token\"", "\"secrets/owner.token\"")
        .replace("\"vault.bin\"", "\"secrets/vault.bin\"")
        .replace("\"vault.pass\"", "\"secrets/vault.pass\"");
    std::fs::write(dir.join("setup.toml"), &manifest).expect("manifest");
    manifest
}

fn project_new(dir: &Path, slug: &str, root: &str) -> Output {
    impkeeper(
        dir,
        &[
            "project",
            "new",
            "--db",
            "state.db",
            "--audit-db",
            "audit.db",
            "--name",
            slug,
            "--root",
            root,
            "--policy-preset",
            "standard",
            "--agent-profile",
            "helper",
        ],
    )
}

#[test]
fn a_second_run_is_refused_while_the_setup_lock_is_held() {
    let dir = fixture();
    let dir = dir.path();
    let held = std::fs::File::create(dir.join("state.db.setup-lock")).expect("lock file");
    held.lock().expect("lock");
    refused(&setup(dir, &[]), "setup_in_progress");
    assert_eq!(
        names(dir),
        ["setup.toml", "state.db.setup-lock", "vault.pass"]
    );
    drop(held);
    assert_eq!(json(&setup(dir, &[]))["state"], "activated");
}

#[test]
fn a_stored_project_may_not_reach_the_secret_files_through_a_link() {
    let dir = fixture();
    let dir = dir.path();
    let manifest = with_secrets_directory(dir);
    json(&impkeeper(dir, &["migrate", "--db", "state.db"]));
    json(&impkeeper(
        dir,
        &[
            "profile",
            "new",
            "--db",
            "state.db",
            "--audit-db",
            "audit.db",
            "--name",
            "Helper",
        ],
    ));
    // Not listed in the manifest.
    std::fs::create_dir(dir.join("outer")).expect("dir");
    std::fs::rename(dir.join("secrets"), dir.join("outer/secrets")).expect("move");
    json(&project_new(dir, "other", "outer"));
    // A link above the parent directory, which the store path check accepts.
    std::os::unix::fs::symlink("outer", dir.join("link")).expect("link");
    let linked = manifest.replace("\"secrets/", "\"link/secrets/");
    std::fs::write(dir.join("setup.toml"), linked).expect("manifest");
    refused(&setup(dir, &[]), "invalid_root");
    assert!(!dir.join("outer/secrets/vault.bin").exists());
    assert_eq!(status(dir)["state"], "not_started");
}

#[test]
fn a_fresh_dry_run_refuses_the_session_store_as_a_root() {
    let dir = fixture();
    let dir = dir.path();
    let manifest = MANIFEST.replace("root = \"app\"", "root = \"state.db.sessions\"");
    std::fs::write(dir.join("setup.toml"), manifest).expect("manifest");
    refused(&setup(dir, &["--dry-run"]), "invalid_root");
    assert_eq!(names(dir), ["setup.toml", "vault.pass"]);
}

#[test]
fn an_escaped_secret_in_the_manifest_is_refused() {
    let dir = fixture();
    let dir = dir.path();
    let escaped = format!("name = \"\\u0063{}\"", &PASSPHRASE[1..]);
    let manifest = MANIFEST.replace("name = \"App\"", &escaped);
    assert!(!manifest.contains(PASSPHRASE));
    std::fs::write(dir.join("setup.toml"), manifest).expect("manifest");
    refused(&setup(dir, &[]), "secret_in_manifest");
    assert_eq!(names(dir), ["setup.toml", "vault.pass"]);
}

#[test]
fn an_existing_token_file_must_be_owner_only_and_unaliased() {
    let dir = fixture();
    let dir = dir.path();
    let token = dir.join("owner.token");
    std::fs::write(&token, format!("enroll-{}", "a".repeat(64))).expect("token");
    let mode = |mode| {
        std::fs::set_permissions(&token, std::fs::Permissions::from_mode(mode)).expect("mode");
    };
    mode(0o640);
    refused(&setup(dir, &[]), "invalid_path: enrollment_token_file");
    mode(0o600);
    std::fs::hard_link(&token, dir.join("alias")).expect("link");
    refused(&setup(dir, &[]), "invalid_path: enrollment_token_file");
    std::fs::remove_file(dir.join("alias")).expect("unlink");
    assert_eq!(json(&setup(dir, &["--dry-run"]))["dry_run"], true);
}

#[test]
fn project_new_refuses_a_root_holding_the_recorded_secret_files() {
    let dir = fixture();
    let dir = dir.path();
    with_secrets_directory(dir);
    json(&setup(dir, &[]));
    refused(&project_new(dir, "other", "secrets"), "invalid_root");
}

#[test]
fn reordered_entries_resume_a_partial_setup() {
    let dir = fixture();
    let dir = dir.path();
    let profile = |name: &str| format!("[[agent_profiles]]\nname = \"{name}\"\n\n");
    let project = |name: &str, root: &str| {
        format!(
            "[[projects]]\nname = \"{name}\"\nroot = \"{root}\"\n\
             policy_preset = \"standard\"\nagent_profile = \"helper\"\n\n"
        )
    };
    let head = &MANIFEST[..MANIFEST.find("[[agent_profiles]]").expect("head")];
    let first = [
        head.to_string(),
        profile("Helper"),
        profile("Second"),
        project("App", "app"),
        project("Web", "web"),
    ]
    .concat();
    let reordered = [
        head.to_string(),
        profile("Second"),
        profile("Helper"),
        project("Web", "web"),
        project("App", "app"),
    ]
    .concat();
    json(&impkeeper(dir, &["migrate", "--db", "state.db"]));
    let db = rusqlite::Connection::open(dir.join("state.db")).expect("state");
    db.execute_batch(
        "CREATE TRIGGER no_project BEFORE INSERT ON projects
         BEGIN SELECT RAISE(ABORT, 'x'); END;",
    )
    .expect("trigger");
    std::fs::write(dir.join("setup.toml"), first).expect("manifest");
    assert!(!setup(dir, &[]).status.success());
    db.execute_batch("DROP TRIGGER no_project;")
        .expect("drop trigger");
    std::fs::write(dir.join("setup.toml"), reordered).expect("manifest");
    assert_eq!(json(&setup(dir, &[]))["state"], "activated");
}
