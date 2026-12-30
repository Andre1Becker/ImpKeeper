//! `impkeeper project` and `impkeeper profile` (WP18 slice 1).

mod support;

use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::tempdir;

fn run(dir: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_impkeeper"));
    command.current_dir(dir).args(&args[..2]);
    command.args(["--db", "state.db"]);
    if args[1] == "new" {
        command.args(["--audit-db", "audit.db"]);
    }
    command.args(&args[2..]).output().expect("spawn")
}

fn json(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("json")
}

fn refused(output: &Output, label: &str) {
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(label), "{stderr}");
}

#[test]
fn flags_create_list_and_audit() {
    let dir = tempdir().expect("dir");
    let dir = dir.path();
    support::activation::activate_db(&dir.join("state.db"));
    let profile = json(&run(dir, &["profile", "new", "--name", "Helper"]));
    assert_eq!(
        profile["created"]["agent_profiles"][0]["autonomy_level"],
        "autonomous"
    );
    let args = [
        "project",
        "new",
        "--name",
        "App",
        "--root",
        "app",
        "--policy-preset",
        "standard",
        "--agent-profile",
        "helper",
    ];
    let created = json(&run(dir, &args));
    let project = &created["created"]["projects"][0];
    assert_eq!(project["slug"], "app");
    assert_eq!(project["data_class"], "confidential");
    assert!(dir.join("app").is_dir());
    assert!(Path::new(project["root"].as_str().expect("root")).is_absolute());

    let listed = json(&run(dir, &["project", "list"]));
    assert_eq!(listed["projects"][0]["slug"], "app");
    let listed = json(&run(dir, &["profile", "list"]));
    assert_eq!(listed["agent_profiles"][0]["slug"], "helper");

    refused(&run(dir, &args), "already_exists");
    let audit = rusqlite::Connection::open(dir.join("audit.db")).expect("audit");
    let rows: Vec<(String, Option<String>, String)> = audit
        .prepare("SELECT target, project_id, outcome FROM audit_log ORDER BY seq")
        .expect("prepare")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows");
    assert_eq!(
        rows[2],
        ("project new".into(), Some("app".into()), "started".into())
    );
    assert_eq!(rows[3].2, "allowed");
}

#[test]
fn manifest_dry_run_writes_nothing_and_apply_matches_it() {
    let dir = tempdir().expect("dir");
    let dir = dir.path();
    std::fs::write(
        dir.join("profiles.toml"),
        "version = 1\n[[agent_profiles]]\nname = \"Helper\"\ninstructions = \"Be short.\"\n",
    )
    .expect("manifest");
    // A fresh installation without a setup record refuses creation and dry-run.
    let refused_missing = run(
        dir,
        &["profile", "new", "--manifest", "profiles.toml", "--dry-run"],
    );
    refused(&refused_missing, "setup.incomplete");
    assert!(!dir.join("state.db").exists() && !dir.join("audit.db").exists());
    support::activation::activate_db(&dir.join("state.db"));
    let plan = json(&run(
        dir,
        &["profile", "new", "--manifest", "profiles.toml", "--dry-run"],
    ));
    assert_eq!(plan["dry_run"], true);
    assert_eq!(plan["create"]["agent_profiles"][0]["slug"], "helper");
    assert!(!dir.join("audit.db").exists());
    json(&run(
        dir,
        &["profile", "new", "--manifest", "profiles.toml"],
    ));

    let project = "[[projects]]\nname = \"App\"\nroot = \"app\"\npolicy_preset = \"local_only\"\nagent_profile = \"helper\"\n";
    std::fs::write(dir.join("p.toml"), format!("version = 1\n{project}")).expect("manifest");
    let plan = json(&run(
        dir,
        &["project", "new", "--manifest", "p.toml", "--dry-run"],
    ));
    assert_eq!(plan["create"]["projects"][0]["data_class"], "confidential");
    assert!(!dir.join("app").exists());

    for (body, label) in [
        (
            format!("version = 2\n{project}"),
            "unsupported_manifest_version",
        ),
        (format!("version = 1\n{project}{project}"), "already_exists"),
        (
            format!("version = 1\n{project}budget = 1\n"),
            "invalid_manifest",
        ),
        (
            format!("version = 1\n{project}[[agent_profiles]]\nname = \"X\"\n"),
            "unexpected_section",
        ),
    ] {
        std::fs::write(dir.join("bad.toml"), body).expect("manifest");
        refused(
            &run(dir, &["project", "new", "--manifest", "bad.toml"]),
            label,
        );
    }
    assert!(!dir.join("app").exists());
    json(&run(dir, &["project", "new", "--manifest", "p.toml"]));
    assert!(dir.join("app").is_dir());
}

/// An installation from before schema 42 still needs an activated setup record;
/// creation refuses an empty legacy state database without upgrading it.
#[test]
fn creation_refuses_a_database_without_the_registry_schema() {
    let dir = tempfile::tempdir().expect("dir");
    let dir = dir.path();
    std::fs::write(dir.join("state.db"), "").expect("empty database");
    refused(
        &run(dir, &["profile", "new", "--name", "Helper"]),
        "setup.incomplete",
    );
    assert_eq!(std::fs::read(dir.join("state.db")).expect("state"), b"");
    let audit = rusqlite::Connection::open(dir.join("audit.db")).expect("audit");
    let denials: i64 = audit
        .query_row(
            "SELECT count(*) FROM audit_log WHERE action = 'blocked_action' AND outcome = 'denied'",
            [],
            |row| row.get(0),
        )
        .expect("denial audit");
    assert_eq!(denials, 1);
}

#[test]
fn a_failed_audit_entry_after_the_write_still_reports_the_record() {
    let dir = tempdir().expect("dir");
    let dir = dir.path();
    support::activation::activate_db(&dir.join("state.db"));
    json(&run(dir, &["profile", "new", "--name", "Helper"]));
    rusqlite::Connection::open(dir.join("audit.db"))
        .expect("audit")
        .execute_batch(
            "CREATE TRIGGER no_allowed BEFORE INSERT ON audit_log
             WHEN NEW.outcome = 'allowed' BEGIN SELECT RAISE(ABORT, 'x'); END;",
        )
        .expect("trigger");
    let created = json(&run(dir, &["profile", "new", "--name", "Late"]));
    assert_eq!(created["audit_incomplete"][0], "late");
    let listed = json(&run(dir, &["profile", "list"]));
    assert_eq!(listed["agent_profiles"].as_array().expect("rows").len(), 2);
    assert_eq!(listed["truncated"], false);
}

#[test]
fn remote_roots_are_refused_from_flags_and_manifests() {
    let dir = tempdir().expect("dir");
    let dir = dir.path();
    support::activation::activate_db(&dir.join("state.db"));
    json(&run(dir, &["profile", "new", "--name", "Helper"]));
    let before = std::fs::read(dir.join("audit.db")).expect("audit");
    for root in [
        "ssh://host/path",
        r"\\host\share",
        "//host/share",
        "user@host:/path",
        "host:path",
    ] {
        let flags = [
            "project",
            "new",
            "--name",
            "App",
            "--root",
            root,
            "--policy-preset",
            "standard",
            "--agent-profile",
            "helper",
        ];
        refused(&run(dir, &flags), "invalid_root");
        // The first entry is valid: nothing of the manifest is applied.
        let entry = |name: &str, root: &str| {
            format!(
                "[[projects]]\nname = '{name}'\nroot = '{root}'\n\
                 policy_preset = 'standard'\nagent_profile = 'helper'\n"
            )
        };
        let manifest = format!("version = 1\n{}{}", entry("Ok", "ok"), entry("App", root));
        std::fs::write(dir.join("p.toml"), manifest).expect("manifest");
        refused(
            &run(dir, &["project", "new", "--manifest", "p.toml"]),
            "invalid_root",
        );
    }
    assert_eq!(std::fs::read(dir.join("audit.db")).expect("audit"), before);
    let listed = json(&run(dir, &["project", "list"]));
    assert_eq!(listed["projects"], serde_json::json!([]));
    let mut left: Vec<String> = std::fs::read_dir(dir)
        .expect("read")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|name| !name.starts_with("state.db") && !name.starts_with("audit.db"))
        .collect();
    left.sort();
    assert_eq!(left, ["p.toml"]);
}

#[test]
fn autonomy_overrides_need_confirmation_and_audit_the_previous_value() {
    let dir = tempdir().expect("dir");
    let dir = dir.path();
    support::activation::activate_db(&dir.join("state.db"));
    json(&run(dir, &["profile", "new", "--name", "Helper"]));
    json(&run(
        dir,
        &[
            "project",
            "new",
            "--name",
            "App",
            "--root",
            "app",
            "--policy-preset",
            "standard",
            "--agent-profile",
            "helper",
        ],
    ));
    let autonomy = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_impkeeper"))
            .current_dir(dir)
            .arg("autonomy")
            .args(args)
            .args(["--db", "state.db"])
            .output()
            .expect("spawn")
    };
    let change = |args: &[&str]| {
        let mut args = args.to_vec();
        args.extend(["--audit-db", "audit.db"]);
        autonomy(&args)
    };
    let rows = || -> Vec<(String, String, String, String, i64)> {
        let audit = rusqlite::Connection::open(dir.join("audit.db")).expect("audit");
        let mut statement = audit
            .prepare(
                "SELECT actor, target, outcome, detail_json, created_at FROM audit_log
                 WHERE target LIKE 'autonomy %' ORDER BY rowid",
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
    };
    let show = || json(&autonomy(&["show", "--project", "app"]));
    assert_eq!(show()["effective"], "autonomous");
    assert_eq!(show()["source"], "profile");

    let plan = json(&change(&["set", "--project", "app", "--level", "observer"]));
    assert_eq!(plan["written"], false);
    assert_eq!(show()["effective"], "autonomous");
    assert!(rows().is_empty());
    for (args, label) in [
        (
            ["set", "--project", "app", "--level", "custom"],
            "invalid_autonomy_level",
        ),
        (
            ["set", "--project", "nope", "--level", "observer"],
            "unknown_project",
        ),
        (
            ["set", "--profile", "nope", "--level", "observer"],
            "unknown_agent_profile",
        ),
    ] {
        let mut args = args.to_vec();
        args.push("--confirm");
        refused(&change(&args), label);
    }
    assert!(rows().is_empty());

    json(&change(&[
        "set",
        "--profile",
        "helper",
        "--level",
        "assistant",
        "--confirm",
    ]));
    assert_eq!(show()["source"], "profile_override");
    json(&change(&[
        "set",
        "--project",
        "app",
        "--level",
        "observer",
        "--confirm",
    ]));
    json(&change(&[
        "set",
        "--project",
        "app",
        "--level",
        "developer",
        "--confirm",
    ]));
    let cleared = json(&change(&["clear", "--project", "app", "--confirm"]));
    assert_eq!(cleared["previous"], "developer");
    assert_eq!(show()["effective"], "assistant");

    let written = rows();
    assert_eq!(written.len(), 8);
    let detail = |row: usize| -> Value { serde_json::from_str(&written[row].3).expect("detail") };
    let (actor, target, outcome, _, at) = &written[5];
    assert_eq!(
        (actor.as_str(), target.as_str(), outcome.as_str()),
        ("operator-host", "autonomy set", "allowed")
    );
    assert!(*at > 0);
    assert_eq!(
        detail(5),
        serde_json::json!({
            "scope": "project",
            "slug": "app",
            "previous": "observer",
            "level": "developer",
        })
    );
    assert_eq!(written[6].2, "started");
    assert_eq!(
        (written[7].1.as_str(), written[7].2.as_str()),
        ("autonomy clear", "allowed")
    );
    assert_eq!(detail(7)["previous"], "developer");
    assert_eq!(detail(7)["level"], Value::Null);

    // A write refused after `started` closes the audit trail.
    let state = rusqlite::Connection::open(dir.join("state.db")).expect("state");
    state
        .execute_batch(
            "CREATE TRIGGER no_override BEFORE INSERT ON autonomy_overrides
             BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        )
        .expect("trigger");
    let set = [
        "set",
        "--project",
        "app",
        "--level",
        "observer",
        "--confirm",
    ];
    refused(&change(&set), "autonomy_unavailable");
    let outcomes: Vec<String> = rows().into_iter().skip(8).map(|row| row.2).collect();
    assert_eq!(outcomes, ["started", "failed"]);
    assert_eq!(show()["effective"], "assistant");

    // Before schema 48 reads refuse; a confirmed write migrates first.
    state
        .execute_batch(
            "DROP TABLE autonomy_overrides;
             DROP TABLE provider_disclosure_profiles;
             DROP TABLE telemetry_retention_schedules;
             DELETE FROM schema_migrations WHERE version IN (48, 49, 50, 51);",
        )
        .expect("older schema");
    refused(
        &autonomy(&["show", "--project", "app"]),
        "autonomy_unavailable",
    );
    refused(&change(&set[..5]), "autonomy_unavailable");
    assert_eq!(json(&change(&set))["written"], true);
    assert_eq!(show()["effective"], "observer");
}
