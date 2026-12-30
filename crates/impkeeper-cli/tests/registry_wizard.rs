//! `project new` and `profile new` without field flags, on a pseudo-terminal.

mod support;

use std::process::{Command, Stdio};

use serde_json::Value;
use tempfile::tempdir;

#[path = "support/pty.rs"]
mod pty;
use pty::Session;

const BINARY: &str = env!("CARGO_BIN_EXE_impkeeper");

fn args(command: &str) -> [&str; 6] {
    [command, "new", "--db", "state.db", "--audit-db", "audit.db"]
}

fn created(session: Session) -> Value {
    let (success, stdout, shown) = session.finish("");
    assert!(success, "{shown}");
    serde_json::from_str::<Value>(&stdout).expect("json")["created"].clone()
}

#[test]
fn a_project_takes_a_new_or_copied_profile_and_a_profile_can_be_copied() {
    let dir = tempdir().expect("dir");
    let dir = dir.path();
    support::activation::activate_db(&dir.join("state.db"));

    let mut session = Session::start(dir, &args("project"));
    session.answer("Project name", "App");
    session.answer("Project root", "app");
    session.answer("Policy preset", "");
    session.answer("Agent profile name", "Helper");
    session.answer("Instructions", "Answer briefly.");
    session.answer("Preferred model", "");
    session.answer("Autonomy level", "developer");
    session.answer("Index project knowledge", "");
    session.answer("Create", "y");
    let report = created(session);
    assert_eq!(report["projects"][0]["agent_profile"], "helper");
    assert_eq!(report["agent_profiles"][0]["autonomy_level"], "developer");

    let mut session = Session::start(dir, &args("project"));
    session.answer("Project name", "Web");
    session.answer("Project root", "web");
    session.answer("Policy preset", "");
    session.answer("Agent profile (", "copy");
    session.answer("Copy which profile", "missing");
    session.answer("Copy which profile", "helper");
    session.answer("New agent profile name", "Second");
    session.answer("Index project knowledge", "");
    session.answer("Create", "y");
    let report = created(session);
    assert_eq!(report["projects"][0]["agent_profile"], "second");
    assert_eq!(
        report["agent_profiles"][0]["instructions"],
        "Answer briefly."
    );

    let mut session = Session::start(dir, &args("project"));
    session.answer("Project name", "Docs");
    session.answer("Project root", "docs");
    session.answer("Policy preset", "local_only");
    session.answer("Agent profile (", "");
    session.answer("Agent profile", "second");
    session.answer("Index project knowledge", "");
    session.answer("Create", "y");
    let report = created(session);
    assert_eq!(report["projects"][0]["agent_profile"], "second");
    assert!(report.get("agent_profiles").is_none());

    let mut session = Session::start(dir, &args("profile"));
    session.answer("Agent profile (", "copy");
    session.answer("Copy which profile", "helper");
    session.answer("New agent profile name", "Third");
    session.answer("Create", "y");
    let report = created(session);
    assert_eq!(report["agent_profiles"][0]["autonomy_level"], "developer");
}

#[test]
fn a_declined_review_no_terminal_and_partial_flags_write_nothing() {
    let dir = tempdir().expect("dir");
    support::activation::activate_db(&dir.path().join("state.db"));
    let mut session = Session::start(dir.path(), &args("project"));
    session.answer("Project name", "App");
    session.answer("Project root", "app");
    session.answer("Policy preset", "");
    session.answer("Agent profile name", "Helper");
    session.answer("Instructions", "");
    session.answer("Preferred model", "");
    session.answer("Autonomy level", "");
    session.answer("Index project knowledge", "");
    session.answer("Create", "");
    let (success, ..) = session.finish("not_confirmed");
    assert!(!success);

    // Refused before the review, so no profile is left without its project.
    let mut session = Session::start(dir.path(), &args("project"));
    session.answer("Project name", "App");
    session.answer("Project root", "state.db.sessions");
    session.answer("Policy preset", "");
    session.answer("Agent profile name", "Helper");
    session.answer("Instructions", "");
    session.answer("Preferred model", "");
    session.answer("Autonomy level", "");
    session.answer("Index project knowledge", "");
    let (success, ..) = session.finish("invalid_root");
    assert!(!success);

    for (command, extra, error) in [
        ("project", None, "terminal_required"),
        ("profile", None, "terminal_required"),
        ("project", Some(["--name", "App"]), "missing_option: --root"),
        ("profile", Some(["--slug", "a"]), "missing_option: --name"),
    ] {
        let output = Command::new(BINARY)
            .current_dir(dir.path())
            .args(args(command))
            .args(extra.iter().flatten())
            .stdin(Stdio::null())
            .output()
            .expect("spawn");
        assert!(!output.status.success());
        let shown = String::from_utf8_lossy(&output.stderr);
        assert!(shown.contains(error), "{shown}");
    }
    let left: Vec<String> = std::fs::read_dir(dir.path())
        .expect("read")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| !matches!(name.as_str(), "state.db" | "state.db-wal" | "state.db-shm"))
        .collect();
    assert!(left.is_empty(), "wizard refusals left files: {left:?}");
    let conn = rusqlite::Connection::open(dir.path().join("state.db")).expect("state");
    let records: i64 = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM projects) + (SELECT COUNT(*) FROM agent_profiles)",
            [],
            |row| row.get(0),
        )
        .expect("count");
    assert_eq!(records, 0, "wizard refusals wrote registry rows");
}
