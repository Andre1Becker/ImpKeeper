//! `impkeeper setup` (setup contracts).

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::{Command, Output};
use std::sync::Arc;

use impkeeper_core::clock::SystemClock;
use impkeeper_security::vault::{UnlockMode, VaultPath};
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
    json(&setup(dir, &[]));
    // Not listed in the upgrade manifest.
    std::fs::create_dir(dir.join("outer")).expect("dir");
    json(&project_new(dir, "other", "outer"));
    let db = rusqlite::Connection::open(dir.join("state.db")).expect("state");
    remove_fixture_activation(&db);
    let manifest = with_secrets_directory(dir);
    std::fs::rename(dir.join("secrets"), dir.join("outer/secrets")).expect("move");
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

const STEPS: [&str; 5] = [
    "deployment_mode",
    "owner_authentication",
    "vault",
    "agent_profiles",
    "projects",
];

fn block_step(dir: &Path, step: &str) -> rusqlite::Connection {
    json(&impkeeper(dir, &["migrate", "--db", "state.db"]));
    let db = rusqlite::Connection::open(dir.join("state.db")).expect("state");
    db.execute_batch(&format!(
        "DROP TRIGGER IF EXISTS no_step;
         CREATE TRIGGER no_step BEFORE INSERT ON setup_steps WHEN NEW.step = '{step}'
         BEGIN SELECT RAISE(ABORT, 'interrupted'); END;"
    ))
    .expect("trigger");
    db
}

fn refuses_new_profile(dir: &Path) {
    let args = [
        "profile",
        "new",
        "--db",
        "state.db",
        "--audit-db",
        "audit.db",
        "--name",
        "Early",
    ];
    refused(&impkeeper(dir, &args), "setup.incomplete");
}

fn audit_count(dir: &Path, target: &str, outcome: &str) -> i64 {
    rusqlite::Connection::open(dir.join("audit.db"))
        .expect("audit")
        .query_row(
            "SELECT COUNT(*) FROM audit_log
             WHERE action = 'policy_change' AND target = ?1 AND outcome = ?2",
            [target, outcome],
            |row| row.get(0),
        )
        .expect("count")
}

/// Each run does the write of one step and fails to record it; the next run
/// takes that write over and stops one step later. A last interruption fails
/// the activation write itself.
#[test]
fn setup_interrupted_at_every_step_resumes_without_initializing_again() {
    let dir = fixture();
    let dir = dir.path();
    let token_file = dir.join("owner.token");
    let vault_file = dir.join("vault.bin");
    let mut token: Option<Vec<u8>> = None;
    let mut vault: Option<Vec<u8>> = None;
    let mut recorded: Vec<Value> = Vec::new();
    let mut shown_output = Vec::new();

    for (index, step) in STEPS.into_iter().enumerate() {
        let db = block_step(dir, step);
        let output = setup(dir, &[]);
        refused(&output, "setup_record_unavailable");
        shown_output.extend([output.stdout, output.stderr].concat());

        let shown = status(dir);
        let steps = shown["record"]["steps"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert_eq!(steps.len(), index, "{step}");
        assert_eq!(steps[..recorded.len()], recorded[..], "{step}");
        recorded = steps;
        if index == 0 {
            // Nothing is recorded yet, so there is no setup record at all.
            assert_eq!(shown["state"], "not_started");
        } else {
            assert_eq!(shown["state"], "partial", "{step}");
            assert!(shown["record"]["activated_at"].is_null(), "{step}");
        }
        refuses_new_profile(dir);
        assert_eq!(token_file.exists(), index >= 1, "{step}");
        assert_eq!(vault_file.exists(), index >= 2, "{step}");
        if let Some(token) = &token {
            assert_eq!(&std::fs::read(&token_file).expect("token"), token);
        }
        if let Some(vault) = &vault {
            assert_eq!(&std::fs::read(&vault_file).expect("vault"), vault);
        }
        token = std::fs::read(&token_file).ok();
        vault = std::fs::read(&vault_file).ok();
        assert_eq!(audit_count(dir, &format!("setup {step}"), "started"), 1);
        assert_eq!(audit_count(dir, &format!("setup {step}"), "allowed"), 0);
        assert_eq!(audit_count(dir, "setup activation", "started"), 0);
        db.execute_batch("DROP TRIGGER no_step;").expect("drop");
    }

    let db = rusqlite::Connection::open(dir.join("state.db")).expect("state");
    db.execute_batch(
        "CREATE TRIGGER no_activation BEFORE UPDATE ON setup_record
         WHEN NEW.activated_at IS NOT NULL
         BEGIN SELECT RAISE(ABORT, 'interrupted'); END;",
    )
    .expect("trigger");
    let output = setup(dir, &[]);
    refused(&output, "setup_record_unavailable");
    shown_output.extend([output.stdout, output.stderr].concat());
    let shown = status(dir);
    assert_eq!(shown["state"], "partial");
    assert!(shown["record"]["activated_at"].is_null());
    let all_steps = shown["record"]["steps"].clone();
    assert_eq!(all_steps.as_array().expect("steps").len(), STEPS.len());
    assert_eq!(all_steps.as_array().expect("steps")[..4], recorded[..]);
    refuses_new_profile(dir);
    assert_eq!(audit_count(dir, "setup activation", "started"), 1);
    assert_eq!(audit_count(dir, "setup activation", "allowed"), 0);
    db.execute_batch("DROP TRIGGER no_activation;")
        .expect("drop");

    let output = setup(dir, &[]);
    assert_eq!(json(&output)["state"], "activated");
    shown_output.extend([output.stdout, output.stderr].concat());
    let token = token.expect("token");
    let vault = vault.expect("vault");
    assert_eq!(std::fs::read(&token_file).expect("token"), token);
    assert_eq!(std::fs::read(&vault_file).expect("vault"), vault);
    assert_eq!(status(dir)["record"]["steps"], all_steps);
    assert_eq!(audit_count(dir, "vault", "intent"), 1);
    // One entry for the interrupted attempt, one for the run that recorded it.
    for step in STEPS {
        let target = format!("setup {step}");
        assert_eq!(audit_count(dir, &target, "started"), 2, "{step}");
        assert_eq!(audit_count(dir, &target, "allowed"), 1, "{step}");
    }
    assert_eq!(audit_count(dir, "setup activation", "started"), 2);
    assert_eq!(audit_count(dir, "setup activation", "allowed"), 1);
    let secret = token.trim_ascii();
    assert!(secret.len() > 32);
    let holds = |bytes: &[u8], value: &[u8]| bytes.windows(value.len()).any(|w| w == value);
    assert!(!holds(&shown_output, secret));
    for name in names(dir) {
        if !dir.join(&name).is_file() {
            continue;
        }
        let bytes = std::fs::read(dir.join(&name)).expect("read");
        assert!(name == "owner.token" || !holds(&bytes, secret), "{name}");
        assert!(
            name == "vault.pass" || !holds(&bytes, PASSPHRASE.as_bytes()),
            "{name}"
        );
    }
}

#[test]
fn a_resume_refuses_a_lost_token_a_wrong_passphrase_and_another_unlock_mode() {
    let dir = fixture();
    let dir = dir.path();
    let db = block_step(dir, "agent_profiles");
    refused(&setup(dir, &[]), "setup_record_unavailable");
    db.execute_batch("DROP TRIGGER no_step;").expect("drop");
    let token_file = dir.join("owner.token");
    let vault_file = dir.join("vault.bin");
    let vault = std::fs::read(&vault_file).expect("vault");
    let steps = status(dir)["record"]["steps"].clone();
    let started = audit_count(dir, "setup agent_profiles", "started");
    let unchanged = || {
        let shown = status(dir);
        assert_eq!(shown["state"], "partial");
        assert_eq!(shown["record"]["steps"], steps);
        assert_eq!(audit_count(dir, "setup agent_profiles", "started"), started);
        assert_eq!(audit_count(dir, "vault", "intent"), 1);
    };

    std::fs::rename(&token_file, dir.join("token.away")).expect("move");
    refused(&setup(dir, &[]), "setup_invalid: owner_authentication");
    assert!(!token_file.exists());
    unchanged();
    std::fs::rename(dir.join("token.away"), &token_file).expect("move");

    std::fs::write(dir.join("vault.pass"), "another-passphrase-0042").expect("write");
    refused(&setup(dir, &[]), "setup_invalid: vault");
    assert_eq!(std::fs::read(&vault_file).expect("vault"), vault);
    unchanged();
    std::fs::write(dir.join("vault.pass"), PASSPHRASE).expect("write");

    let mut opened = VaultPath::bind(&vault_file)
        .expect("bind")
        .open(Arc::new(SystemClock))
        .expect("open");
    opened.unlock(PASSPHRASE.as_bytes()).expect("unlock");
    opened
        .set_unlock_mode(UnlockMode::Unattended)
        .expect("mode");
    drop(opened);
    let other = std::fs::read(&vault_file).expect("vault");
    refused(&setup(dir, &[]), "setup_invalid: vault");
    assert_eq!(std::fs::read(&vault_file).expect("vault"), other);
    unchanged();

    std::fs::write(&vault_file, &vault).expect("restore");
    assert_eq!(json(&setup(dir, &[]))["state"], "activated");
}

/// The stored project route-scope rows as (project, local_only, paid
/// fallback, update time, policy).
fn scope_rows(dir: &Path) -> Vec<(String, bool, Option<bool>, i64, String)> {
    let db = rusqlite::Connection::open(dir.join("state.db")).expect("state");
    let mut statement = db
        .prepare(
            "SELECT project_id, local_only, paid_fallback_authorized, updated_at, policy
             FROM route_scope_settings",
        )
        .expect("prepare");
    statement
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

fn projects_detail(report: &Value) -> Value {
    report
        .as_array()
        .expect("steps")
        .iter()
        .find(|step| step["step"] == "projects")
        .expect("projects")["detail"]
        .clone()
}

const SECTIONS: &str =
    "\n[privacy]\nlocal_only = true\n\n[budget]\npaid_budget_eur = 0\npaid_fallback = false\n";

#[test]
fn omitted_privacy_and_budget_record_the_safe_defaults_and_leave_no_route() {
    let dir = fixture();
    let dir = dir.path();
    let privacy = serde_json::json!(
        {"data_class": "confidential", "local_only": false, "source": "default"}
    );
    let budget = serde_json::json!(
        {"paid_budget_eur": 0, "paid_fallback": false, "source": "default"}
    );
    let plan = json(&setup(dir, &["--dry-run"]));
    assert_eq!(plan["no_route_reason"], "no_provider_section");
    assert_eq!(projects_detail(&plan["steps"])["privacy"], privacy);

    let report = json(&setup(dir, &[]));
    assert_eq!(report["no_route_reason"], "no_provider_section");
    assert!(report.get("provider_route").is_none());
    let detail = projects_detail(&status(dir)["record"]["steps"]);
    assert_eq!(detail["privacy"], privacy);
    assert_eq!(detail["budget"], budget);
    assert!(scope_rows(dir).is_empty());
    for suffix in [
        "provider-route.json",
        "provider-capability.sqlite",
        "provider-grants.sqlite",
    ] {
        assert!(!dir.join(format!("state.db.{suffix}")).exists(), "{suffix}");
    }

    // `run` without a route refuses on any installation; it names what is
    // missing and leaves no report.
    let run = impkeeper(
        dir,
        &[
            "run",
            "--db",
            "state.db",
            "--project",
            "app",
            "--task",
            "t1",
            "--goal",
            "goal",
            "--project-root",
            "app",
            "--report",
            "report.json",
        ],
    );
    refused(&run, "invalid run input: provider_route");
    assert!(!dir.join("app").join("report.json").exists());
    assert!(!dir.join("report.json").exists());
}

#[test]
fn a_budget_with_a_provider_writes_a_standard_row_and_local_only_false_writes_none() {
    let provider = "\n[provider]\nbase_url = \"https://api.example.com/v1\"\nmodel = \"m\"\n\
                    model_version = \"1\"\naccount_id = \"a\"\nproject = \"app\"\n\
                    credential_file = \"provider.key\"\nconsent = true\n";
    let dir = fixture();
    let dir = dir.path();
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join("provider.key"))
        .expect("create")
        .write_all(b"fixture-key-not-real")
        .expect("write");
    let manifest = format!("{MANIFEST}{provider}\n[budget]\n");
    std::fs::write(dir.join("setup.toml"), manifest).expect("manifest");
    assert_eq!(json(&setup(dir, &[]))["state"], "activated");
    let rows = scope_rows(dir);
    assert_eq!(rows.len(), 1);
    let (project, local_only, paid, _, policy) = &rows[0];
    assert_eq!(
        (project.as_str(), *local_only, *paid, policy.as_str()),
        ("app", false, Some(false), "standard")
    );

    let dir = fixture();
    let dir = dir.path();
    let manifest = format!("{MANIFEST}\n[privacy]\nlocal_only = false\n");
    std::fs::write(dir.join("setup.toml"), manifest).expect("manifest");
    assert_eq!(json(&setup(dir, &[]))["state"], "activated");
    let detail = projects_detail(&status(dir)["record"]["steps"]);
    assert_eq!(detail["privacy"]["source"], "manifest");
    assert!(scope_rows(dir).is_empty());
}

#[test]
fn privacy_and_budget_sections_are_recorded_bound_resumed_and_fixed() {
    let dir = fixture();
    let dir = dir.path();
    let manifest = format!("{MANIFEST}{SECTIONS}");
    let write = |text: &str| std::fs::write(dir.join("setup.toml"), text).expect("manifest");
    write(&manifest);
    let plan = json(&setup(dir, &["--dry-run"]));
    assert_eq!(
        projects_detail(&plan["steps"])["budget"]["source"],
        "manifest"
    );
    assert_eq!(names(dir), ["setup.toml", "vault.pass"]);

    // Interrupted after the row is written, before the step is recorded.
    json(&impkeeper(dir, &["migrate", "--db", "state.db"]));
    let db = rusqlite::Connection::open(dir.join("state.db")).expect("state");
    db.execute_batch(
        "CREATE TRIGGER no_step BEFORE INSERT ON setup_steps WHEN NEW.step = 'projects'
         BEGIN SELECT RAISE(ABORT, 'x'); END;",
    )
    .expect("trigger");
    assert!(!setup(dir, &[]).status.success());
    let rows = scope_rows(dir);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].0.as_str(), rows[0].1, rows[0].2),
        ("app", true, Some(false))
    );
    db.execute_batch("DROP TRIGGER no_step;").expect("drop");

    // Another value than the stored row is refused before any write.
    write(&manifest.replace("local_only = true", "local_only = false"));
    refused(&setup(dir, &[]), "setup_conflict: route scope app");
    assert_eq!(scope_rows(dir), rows);

    // Then interrupted at activation, with every step recorded.
    write(&manifest);
    db.execute_batch(
        "CREATE TRIGGER no_activation BEFORE UPDATE ON setup_record
         BEGIN SELECT RAISE(ABORT, 'x'); END;",
    )
    .expect("trigger");
    assert!(!setup(dir, &[]).status.success());
    db.execute_batch(
        "CREATE TABLE kept AS SELECT * FROM route_scope_settings;
         DELETE FROM route_scope_settings;",
    )
    .expect("remove row");
    refused(&setup(dir, &[]), "setup_invalid: route scope app");
    db.execute_batch("INSERT INTO route_scope_settings SELECT * FROM kept; DROP TABLE kept;")
        .expect("restore row");
    for changed in [
        MANIFEST.to_string(),
        manifest.replace("local_only = true", "local_only = false"),
        manifest.replace("[budget]\npaid_budget_eur = 0\npaid_fallback = false\n", ""),
    ] {
        write(&changed);
        refused(&setup(dir, &[]), "setup_conflict: projects");
    }
    db.execute_batch("DROP TRIGGER no_activation;")
        .expect("drop");
    write(&manifest);
    assert_eq!(json(&setup(dir, &[]))["state"], "activated");
    // Neither resume wrote the row again.
    assert_eq!(scope_rows(dir), rows);
    for outcome in ["started", "allowed"] {
        assert_eq!(audit_count(dir, "setup route scope", outcome), 1);
    }
}

#[test]
fn a_record_without_privacy_and_budget_resumes_as_the_defaults() {
    let dir = fixture();
    let dir = dir.path();
    json(&impkeeper(dir, &["migrate", "--db", "state.db"]));
    let db = rusqlite::Connection::open(dir.join("state.db")).expect("state");
    db.execute_batch(
        "CREATE TRIGGER no_activation BEFORE UPDATE ON setup_record
         BEGIN SELECT RAISE(ABORT, 'x'); END;",
    )
    .expect("trigger");
    assert!(!setup(dir, &[]).status.success());
    let changed = db
        .execute(
            "UPDATE setup_steps SET detail = json_remove(detail, '$.privacy', '$.budget', '$.extensions')
             WHERE step = 'projects'",
            [],
        )
        .expect("older record");
    assert_eq!(changed, 1);
    db.execute_batch("DROP TRIGGER no_activation;")
        .expect("drop");
    std::fs::write(dir.join("setup.toml"), format!("{MANIFEST}{SECTIONS}")).expect("manifest");
    refused(&setup(dir, &[]), "setup_conflict: projects");
    std::fs::write(dir.join("setup.toml"), MANIFEST).expect("manifest");
    assert_eq!(json(&setup(dir, &[]))["state"], "activated");
}

#[test]
fn invalid_privacy_and_budget_values_write_nothing() {
    let dir = fixture();
    let dir = dir.path();
    let provider = "\n[provider]\nbase_url = \"https://api.example.com/v1\"\nmodel = \"m\"\n\
                    model_version = \"1\"\naccount_id = \"a\"\nproject = \"app\"\n\
                    credential_file = \"absent.key\"\nconsent = true\n";
    for (section, label) in [
        (
            "[budget]\npaid_budget_eur = 5\n".to_string(),
            "invalid_budget: paid_budget_eur",
        ),
        (
            "[budget]\npaid_budget_eur = -1\n".to_string(),
            "invalid_budget: paid_budget_eur",
        ),
        (
            "[budget]\npaid_fallback = true\n".to_string(),
            "invalid_budget: paid_fallback",
        ),
        (
            "[budget]\ncurrency = \"EUR\"\n".to_string(),
            "invalid_manifest: line",
        ),
        (
            "[privacy]\nlocal_only = \"yes\"\n".to_string(),
            "invalid_manifest: line",
        ),
        (
            format!("[privacy]\nlocal_only = true\n{provider}"),
            "invalid_privacy: local_only",
        ),
        (format!("[privacy]\n# {PASSPHRASE}\n"), "secret_in_manifest"),
    ] {
        std::fs::write(dir.join("setup.toml"), format!("{MANIFEST}\n{section}")).expect("manifest");
        refused(&setup(dir, &[]), label);
        assert_eq!(names(dir), ["setup.toml", "vault.pass"], "{label}");
    }
}

#[test]
fn a_remote_root_in_the_manifest_writes_nothing() {
    let dir = fixture();
    let dir = dir.path();
    for root in [
        "ssh://host/path",
        r"\\host\share",
        "//host/share",
        "user@host:/path",
        "host:path",
    ] {
        let manifest = MANIFEST.replace("root = \"app\"", &format!("root = '{root}'"));
        std::fs::write(dir.join("setup.toml"), manifest).expect("manifest");
        refused(&setup(dir, &["--dry-run"]), "invalid_root");
        refused(&setup(dir, &[]), "invalid_root");
        assert_eq!(names(dir), ["setup.toml", "vault.pass"], "{root}");
    }
}

#[test]
fn an_extension_section_is_refused_and_the_empty_selection_is_recorded() {
    let dir = fixture();
    let dir = dir.path();
    for manifest in [
        format!("{MANIFEST}\n[extensions]\nenabled = [\"alpha\"]\n"),
        format!("{MANIFEST}extensions = [\"alpha\"]\n"),
        MANIFEST.replace(
            "name = \"Helper\"",
            "name = \"Helper\"\nenabled_extensions = []",
        ),
    ] {
        std::fs::write(dir.join("setup.toml"), manifest).expect("manifest");
        refused(&setup(dir, &[]), "invalid_manifest");
        assert_eq!(names(dir), ["setup.toml", "vault.pass"]);
    }
    std::fs::write(dir.join("setup.toml"), MANIFEST).expect("manifest");
    let report = json(&setup(dir, &[]));
    assert_eq!(
        projects_detail(&report["record"]["steps"])["extensions"],
        serde_json::json!({"enabled": [], "source": "default"})
    );
    let db = rusqlite::Connection::open(dir.join("state.db")).expect("state");
    for table in ["extension_installs", "extension_activations"] {
        let rows: i64 = db
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .expect("count");
        assert_eq!(rows, 0, "{table}");
    }
}

#[test]
fn indexing_filters_are_shown_stored_and_compared_on_resume() {
    let dir = fixture();
    let dir = dir.path();
    let write = |pattern: &str| {
        let manifest = format!("{MANIFEST}\n[projects.indexing]\ninclude = ['{pattern}']\n");
        std::fs::write(dir.join("setup.toml"), manifest).expect("manifest");
    };
    let token = format!("ghp_{}", "a".repeat(36));
    for (pattern, label) in [
        ("../up", "invalid_indexing"),
        (token.as_str(), "secret_in_record"),
    ] {
        write(pattern);
        refused(&setup(dir, &[]), label);
        assert_eq!(names(dir), ["setup.toml", "vault.pass"]);
    }
    write("src/**");
    let wanted = serde_json::json!({"include": ["src/**"], "exclude": []});
    let plan = json(&setup(dir, &["--dry-run"]));
    assert_eq!(plan["create"]["projects"][0]["indexing"], wanted);

    json(&impkeeper(dir, &["migrate", "--db", "state.db"]));
    let db = block_step(dir, "projects");
    assert!(!setup(dir, &[]).status.success());
    db.execute_batch("DROP TRIGGER no_step;").expect("drop");
    write("docs/**");
    refused(&setup(dir, &[]), "setup_conflict: project app");
    write("src/**");
    assert_eq!(json(&setup(dir, &[]))["state"], "activated");
    let listed = json(&impkeeper(dir, &["project", "list", "--db", "state.db"]));
    assert_eq!(listed["projects"][0]["indexing"], wanted);
}

#[test]
fn operator_manifest_adopts_matching_legacy_state_but_never_implicitly_activates() {
    let temp = fixture();
    let dir = temp.path();
    assert_eq!(json(&setup(dir, &[]))["state"], "activated");
    let path = dir.join("state.db");
    let db = rusqlite::Connection::open(&path).expect("state");
    // A disposable fixture with the shape of an already migrated legacy install:
    // established configuration and files, but no first-run setup metadata.
    remove_fixture_activation(&db);
    impkeeper_storage::Database::open(&path)
        .expect("legacy state")
        .create_task_with_goal(
            "app",
            "retained-task",
            "Fixture only",
            &SystemClock,
            &impkeeper_core::redaction::Redactor::empty(),
        )
        .expect("legacy queued task");
    let work_snapshot =
        || -> (i64, i64, String, i64) {
            db.query_row(
            "SELECT (SELECT count(*) FROM tasks), (SELECT count(*) FROM events), status, version
             FROM tasks WHERE project_id = 'app' AND task_id = 'retained-task'",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        ).expect("legacy work state")
        };
    let work_before = work_snapshot();
    let token = std::fs::read(dir.join("owner.token")).expect("token");
    let vault = std::fs::read(dir.join("vault.bin")).expect("vault");
    let db_before = std::fs::read(&path).expect("state");
    refuses_new_profile(dir);

    let mismatch = MANIFEST.replace("name = \"App\"", "name = \"Different\"\nslug = \"app\"");
    std::fs::write(dir.join("setup.toml"), mismatch).expect("manifest");
    refused(&setup(dir, &[]), "setup_conflict: project app");
    std::fs::write(dir.join("setup.toml"), MANIFEST).expect("manifest");
    let plan = json(&setup(dir, &["--dry-run"]));
    assert_eq!(plan["init_vault"], false);
    assert_eq!(plan["issue_enrollment_token"], false);
    assert_eq!(plan["create"]["projects"], serde_json::json!([]));
    assert_eq!(plan["create"]["agent_profiles"], serde_json::json!([]));
    assert_eq!(status(dir)["state"], "not_started");
    assert_eq!(std::fs::read(&path).expect("unchanged state"), db_before);
    refuses_new_profile(dir);

    assert_eq!(json(&setup(dir, &[]))["state"], "activated");
    assert_eq!(status(dir)["state"], "activated");
    assert_eq!(
        std::fs::read(dir.join("owner.token")).expect("same token"),
        token
    );
    assert_eq!(
        std::fs::read(dir.join("vault.bin")).expect("same vault"),
        vault
    );
    let profiles: i64 = db
        .query_row("SELECT count(*) FROM agent_profiles", [], |r| r.get(0))
        .expect("profiles");
    let projects: i64 = db
        .query_row("SELECT count(*) FROM projects", [], |r| r.get(0))
        .expect("projects");
    assert_eq!((profiles, projects), (1, 1));
    assert_eq!(work_snapshot(), work_before);
}

fn remove_fixture_activation(db: &rusqlite::Connection) {
    db.execute_batch("DELETE FROM setup_steps; DELETE FROM setup_record;")
        .expect("remove setup metadata from fixture");
}

#[test]
fn unattended_wrapper_previews_without_writes_and_never_replaces_a_manifest() {
    let temp = fixture();
    let dir = temp.path();
    std::fs::create_dir(dir.join("demo")).expect("project root");
    let wrapper =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/mvp/setup-bootstrap.sh");
    let bootstrap = |extra: &[&str]| {
        Command::new("bash")
            .current_dir(dir)
            .arg(&wrapper)
            .args([
                "--bin",
                env!("CARGO_BIN_EXE_impkeeper"),
                "--db",
                "state.db",
                "--audit-db",
                "audit.db",
                "--token-file",
                "owner.token",
                "--project",
                "demo",
                "--project-root",
                "demo",
                "--vault-file",
                "vault.bin",
                "--passphrase-file",
                "vault.pass",
                "--manifest",
                "generated.toml",
            ])
            .args(extra)
            .output()
            .expect("start bootstrap")
    };
    let before = names(dir);
    assert_eq!(json(&bootstrap(&["--dry-run"]))["dry_run"], true);
    assert_eq!(names(dir), before);
    std::fs::write(dir.join("generated.toml"), "operator-owned content")
        .expect("sentinel manifest");
    refused(&bootstrap(&[]), "existing manifest differs");
    assert_eq!(
        std::fs::read_to_string(dir.join("generated.toml")).expect("manifest"),
        "operator-owned content"
    );
    assert!(!dir.join("state.db").exists());
    std::fs::remove_file(dir.join("generated.toml")).expect("remove sentinel");
    assert_eq!(json(&bootstrap(&[]))["state"], "activated");
    refused(&bootstrap(&[]), "already_activated");
}
