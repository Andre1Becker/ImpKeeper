//! Activation enforcement before the first record, during setup and after activation.

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::{Command, Output};

use impkeeper_core::clock::SystemClock;
use impkeeper_core::ids::SystemRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
use impkeeper_storage::db::Database;
use serde_json::Value;

const TOOL_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/tool-turn.sse");
const CITATION_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/citation-turn.sse");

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

fn impkeeper(dir: &Path, args: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .current_dir(dir)
        .args(args.split_whitespace())
        .output()
        .expect("spawn")
}

const SETUP: &str = "setup --manifest setup.toml --db state.db --audit-db audit.db";
const NEW_PROFILE: &str = "profile new --db state.db --audit-db audit.db --name Extra";
const NEW_PROJECT: &str = "project new --db state.db --audit-db audit.db --name Extra \
    --root extra --policy-preset standard --agent-profile helper";

fn serve(dir: &Path, base_url: &str) -> Vec<Value> {
    let output = impkeeper(
        dir,
        &format!(
            "serve --db state.db --project project-a --project-root {root} \
             --report reports/test-report.json --base-url {base_url} --model fixture-model \
             --model-version 1 --owner cli-runner --poll-millis 0 --max-ticks 1",
            root = dir.join("project-a").display()
        ),
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).expect("json line"))
        .collect()
}

fn refused(output: &Output, label: &str) {
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(label), "{stderr}");
}

fn count(dir: &Path, db: &str, sql: &str) -> i64 {
    rusqlite::Connection::open(dir.join(db))
        .expect("open")
        .query_row(sql, [], |row| row.get(0))
        .expect("count")
}

#[test]
fn missing_and_interrupted_setup_hold_tasks_and_creation_until_activation() {
    let temp = tempfile::tempdir().expect("dir");
    let dir = temp.path();
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).expect("mode");
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join("vault.pass"))
        .expect("create")
        .write_all(b"fixture-passphrase-1234")
        .expect("write");
    std::fs::write(dir.join("setup.toml"), MANIFEST).expect("manifest");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mvp/project-a");
    let copied = Command::new("cp")
        .arg("-r")
        .args([&fixture, &dir.join("project-a")])
        .status()
        .expect("cp");
    assert!(copied.success());

    let server = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        FixtureResponse::sse(CITATION_TURN.to_vec()),
    ]);
    let base_url = server.base_url();
    let run = format!(
        "run --db state.db --project project-a --task task-1 --goal cite \
         --project-root project-a --report reports/test-report.json --base-url {base_url} \
         --model fixture-model --model-version 1 --owner cli-runner"
    );
    for command in [NEW_PROFILE, NEW_PROJECT] {
        refused(&impkeeper(dir, command), "setup.incomplete");
    }
    assert!(!dir.join("state.db").exists());
    assert!(!dir.join("extra").exists());
    refused(&impkeeper(dir, &run), "setup.incomplete");
    assert_eq!(count(dir, "state.db", "SELECT COUNT(*) FROM tasks"), 0);

    // Model existing queued work, then interrupt the first setup transaction.
    Database::open_migrated(dir.join("state.db"), &SystemClock, &mut SystemRandom)
        .expect("state")
        .create_task_with_goal(
            "project-a",
            "task-1",
            "Return a citation for the failing test.",
            &SystemClock,
            &Redactor::empty(),
        )
        .expect("task");
    let assert_service_refused = || {
        let lines = serve(dir, &base_url);
        assert_eq!(lines[0]["kind"], "busy");
        assert_eq!(lines[0]["reason"], "setup.incomplete");
    };
    assert_service_refused();
    let db = rusqlite::Connection::open(dir.join("state.db")).expect("state");
    db.execute_batch(
        "CREATE TRIGGER no_first_step BEFORE INSERT ON setup_steps
         WHEN NEW.step = 'deployment_mode'
         BEGIN SELECT RAISE(ABORT, 'interrupted'); END;",
    )
    .expect("trigger");
    refused(&impkeeper(dir, SETUP), "setup_record_unavailable");
    assert_eq!(
        count(dir, "state.db", "SELECT COUNT(*) FROM setup_record"),
        0
    );
    assert_service_refused();
    refused(&impkeeper(dir, &run), "setup.incomplete");
    assert_eq!(server.request_count(), 0);

    let doctor = impkeeper(dir, "doctor --db state.db --json");
    let report: Value = serde_json::from_slice(&doctor.stdout).expect("doctor JSON");
    let setup = report["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["id"] == "doctor.setup")
        .expect("setup check");
    assert_eq!(setup["severity"], "warn");
    assert!(
        setup["message"]
            .as_str()
            .expect("message")
            .contains("setup.incomplete")
    );
    assert_eq!(setup["detail"]["state"], "not_started");
    let untouched = "SELECT COUNT(*) FROM tasks
        WHERE status = 'queued' AND lease_epoch = 0";
    assert_eq!(count(dir, "state.db", untouched), 1);

    refused(&impkeeper(dir, NEW_PROFILE), "setup.incomplete");
    refused(&impkeeper(dir, NEW_PROJECT), "setup.incomplete");
    assert!(!dir.join("extra").exists());
    let records = "SELECT (SELECT COUNT(*) FROM projects) * 10 + COUNT(*) FROM agent_profiles";
    assert_eq!(count(dir, "state.db", records), 0);
    let denials = "SELECT COUNT(*) FROM audit_log
        WHERE action = 'blocked_action' AND outcome = 'denied'";
    assert_eq!(count(dir, "audit.db", denials), 4);

    // Setup resumes; the same task then runs and creation works.
    db.execute_batch("DROP TRIGGER no_first_step;")
        .expect("drop");
    assert!(impkeeper(dir, SETUP).status.success());
    let lines = serve(dir, &base_url);
    assert_eq!(lines[0]["runner"]["outcome"], "completed", "{lines:?}");
    assert!(impkeeper(dir, NEW_PROFILE).status.success());
    assert!(impkeeper(dir, NEW_PROJECT).status.success());

    // A record that cannot be read fails closed.
    db.execute_batch("ALTER TABLE setup_record RENAME COLUMN activated_at TO gone;")
        .expect("break");
    refused(&impkeeper(dir, NEW_PROJECT), "setup_record_unavailable");
    refused(&impkeeper(dir, &run), "sqlite");
    assert!(dir.join("extra").is_dir());
}
