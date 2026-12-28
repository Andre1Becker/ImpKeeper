//! `impkeeper project` and `impkeeper profile` (WP18 slice 1).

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
    let plan = json(&run(
        dir,
        &["profile", "new", "--manifest", "profiles.toml", "--dry-run"],
    ));
    assert_eq!(plan["dry_run"], true);
    assert_eq!(plan["create"]["agent_profiles"][0]["slug"], "helper");
    assert!(!dir.join("state.db").exists() && !dir.join("audit.db").exists());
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

/// An installation from before schema 42 is upgraded by the first creation.
#[test]
fn creation_accepts_a_database_without_the_registry_schema() {
    let dir = tempfile::tempdir().expect("dir");
    let dir = dir.path();
    std::fs::write(dir.join("state.db"), "").expect("empty database");
    json(&run(dir, &["profile", "new", "--name", "Helper"]));
}

#[test]
fn a_failed_audit_entry_after_the_write_still_reports_the_record() {
    let dir = tempdir().expect("dir");
    let dir = dir.path();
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
