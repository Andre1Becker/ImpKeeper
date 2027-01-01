//! Beta C1: `impkeeper file-change preview|apply|revert` production caller
//! fixtures over a temporary worktree and SQLite database.

mod support;

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_storage::Database;
use impkeeper_storage::SteerUpdate;
use impkeeper_storage::autonomy::AutonomyScope;
use impkeeper_storage::registry::{AgentProfileDraft, ProjectDraft};
use serde_json::Value;

const PROJECT: &str = "project-a";
const TASK: &str = "task-a";

struct Fixture {
    dir: tempfile::TempDir,
    db: PathBuf,
    root: PathBuf,
    version: u32,
    epoch: u32,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("state.sqlite");
        let root = dir.path().join("worktree");
        fs::create_dir_all(root.join("src")).expect("worktree");
        fs::write(root.join("src/a.txt"), b"one").expect("seed file");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_secs() as i64;
        let clock = FixedClock::new(now);
        let mut database =
            Database::open_migrated(&db, &clock, &mut DeterministicRandom::new(3)).expect("open");
        support::activation::activate_database(&mut database);
        database
            .create_task(PROJECT, TASK, &clock, &Redactor::empty())
            .expect("task");
        let claimed = database
            .claim_next_task(PROJECT, "worker", 600, &clock, &Redactor::empty())
            .expect("claim")
            .expect("queued");
        drop(database);
        Self {
            dir,
            db,
            root,
            version: claimed.task.version,
            epoch: claimed.lease.lease_epoch,
        }
    }

    fn db_str(&self) -> String {
        self.db.display().to_string()
    }

    fn root_str(&self) -> String {
        self.root.display().to_string()
    }

    fn get(&self, rel: &str) -> Option<Vec<u8>> {
        fs::read(self.root.join(rel)).ok()
    }

    fn put(&self, rel: &str, bytes: &[u8]) {
        fs::write(self.root.join(rel), bytes).expect("write file");
    }

    fn scope_args(&self) -> Vec<String> {
        vec![
            "--db".into(),
            self.db_str(),
            "--project".into(),
            PROJECT.into(),
            "--task".into(),
            TASK.into(),
            "--root".into(),
            self.root_str(),
            "--task-version".into(),
            self.version.to_string(),
            "--owner".into(),
            "worker".into(),
            "--lease-epoch".into(),
            self.epoch.to_string(),
            "--steps".into(),
            "1".into(),
        ]
    }

    fn edit_args(
        &self,
        command: &str,
        change_id: &str,
        path: &str,
        op: &str,
        content: &str,
    ) -> Vec<String> {
        let mut args = vec!["file-change".into(), command.into()];
        args.extend(self.scope_args());
        args.extend([
            "--change-id".into(),
            change_id.into(),
            "--path".into(),
            path.into(),
            "--operation".into(),
            op.into(),
            "--content".into(),
            content.into(),
        ]);
        args
    }

    fn revert_args(&self, change_id: &str) -> Vec<String> {
        let mut args = vec!["file-change".into(), "revert".into()];
        args.extend(self.scope_args());
        args.extend(["--change-id".into(), change_id.into()]);
        args
    }

    fn count(&self, table: &str) -> i64 {
        rusqlite::Connection::open(&self.db)
            .expect("raw db")
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("count")
    }

    fn register_project(&self, level: &str) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_secs() as i64;
        let mut database = Database::open(&self.db).expect("open");
        database
            .create_agent_profile(
                &AgentProfileDraft {
                    name: "Helper".into(),
                    slug: Some("helper".into()),
                    instructions: None,
                    preferred_model: None,
                    autonomy_level: Some(level.into()),
                },
                now,
            )
            .expect("profile");
        database
            .create_project(
                &ProjectDraft {
                    name: "Project".into(),
                    slug: Some(PROJECT.into()),
                    root: self.root_str(),
                    policy_preset: "standard".into(),
                    agent_profile: "helper".into(),
                    adopt: true,
                    indexing: None,
                },
                now,
                &[],
            )
            .expect("project");
    }

    fn set_override(&self, level: Option<&str>) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_secs() as i64;
        let mut database = Database::open(&self.db).expect("open");
        let previous = database
            .autonomy_override(AutonomyScope::Project, PROJECT)
            .expect("override")
            .level;
        database
            .set_autonomy_override(AutonomyScope::Project, PROJECT, level, previous, now)
            .expect("set override");
    }
}

fn run(args: &[String]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .args(args)
        .output()
        .expect("run impkeeper")
}

fn json_stdout(out: &std::process::Output) -> Value {
    assert!(
        out.status.success(),
        "command failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("JSON stdout")
}

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn preview_writes_nothing_and_apply_and_revert_round_trip() {
    let f = Fixture::new();
    let events_before = f.count("events");
    let version_before = rusqlite::Connection::open(&f.db)
        .expect("raw db")
        .query_row(
            "SELECT version FROM tasks WHERE task_id = ?1",
            [TASK],
            |row| row.get::<_, i64>(0),
        )
        .expect("version");

    let preview = json_stdout(&run(&f.edit_args(
        "preview",
        "c1",
        "src/a.txt",
        "replace",
        "two",
    )));
    assert_eq!(preview["change_id"], "c1");
    assert_eq!(preview["kind"], "replace");
    assert_eq!(preview["would_write"], true);
    assert_eq!(preview["impact_wait"], false);
    assert!(preview["pre_digest"].is_string());
    assert!(preview["post_digest"].is_string());
    assert_ne!(preview["pre_digest"], preview["post_digest"]);
    assert!(preview.get("preimage").is_none());
    assert_eq!(f.get("src/a.txt"), Some(b"one".to_vec()));
    assert_eq!(f.count("task_file_changes"), 0);
    assert_eq!(f.count("journal"), 0);
    assert_eq!(f.count("task_impact_ledger"), 0);
    assert_eq!(f.count("events"), events_before);
    let version_after = rusqlite::Connection::open(&f.db)
        .expect("raw db")
        .query_row(
            "SELECT version FROM tasks WHERE task_id = ?1",
            [TASK],
            |row| row.get::<_, i64>(0),
        )
        .expect("version");
    assert_eq!(version_after, version_before);

    let applied = json_stdout(&run(&f.edit_args(
        "apply",
        "c1",
        "src/a.txt",
        "replace",
        "two",
    )));
    assert_eq!(applied["state"], "applied");
    assert_eq!(applied["preimage_present"], true);
    assert_eq!(f.get("src/a.txt"), Some(b"two".to_vec()));
    let conn = rusqlite::Connection::open(&f.db).expect("raw db");
    let (state, preimage): (String, Vec<u8>) = conn
        .query_row(
            "SELECT state, preimage FROM task_file_changes WHERE change_id = 'c1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("row");
    assert_eq!(state, "applied");
    assert_eq!(preimage, b"one");
    drop(conn);
    assert_eq!(f.count("journal"), 0);

    // A repeated preview of the applied change reports the no-op read-only.
    let repeated = json_stdout(&run(&f.edit_args(
        "preview",
        "c1",
        "src/a.txt",
        "replace",
        "two",
    )));
    assert_eq!(repeated["would_write"], false);
    assert_eq!(repeated["impact_wait"], false);

    let reverted = json_stdout(&run(&f.revert_args("c1")));
    assert_eq!(reverted["state"], "reverted");
    assert_eq!(reverted["preimage_present"], false);
    assert_eq!(f.get("src/a.txt"), Some(b"one".to_vec()));
    let conn = rusqlite::Connection::open(&f.db).expect("raw db");
    let (state, preimage): (String, Option<Vec<u8>>) = conn
        .query_row(
            "SELECT state, preimage FROM task_file_changes WHERE change_id = 'c1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("row");
    assert_eq!(state, "reverted");
    assert_eq!(preimage, None);
}

#[test]
fn fences_and_conflicts_refuse_with_zero_write() {
    let f = Fixture::new();

    // Stale lease epoch.
    let mut stale_lease = f.edit_args("preview", "c1", "src/a.txt", "replace", "two");
    let epoch_index = stale_lease
        .iter()
        .position(|arg| arg == "--lease-epoch")
        .expect("epoch flag");
    stale_lease[epoch_index + 1] = (f.epoch + 5).to_string();
    let out = run(&stale_lease);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("stale_lease"), "{}", stderr(&out));
    assert_eq!(f.get("src/a.txt"), Some(b"one".to_vec()));
    assert_eq!(f.count("task_file_changes"), 0);

    // Stale task version.
    let mut stale_version = f.edit_args("apply", "c1", "src/a.txt", "replace", "two");
    let version_index = stale_version
        .iter()
        .position(|arg| arg == "--task-version")
        .expect("version flag");
    stale_version[version_index + 1] = (f.version + 1).to_string();
    let out = run(&stale_version);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("version_conflict"),
        "{}",
        stderr(&out)
    );
    assert_eq!(f.get("src/a.txt"), Some(b"one".to_vec()));
    assert_eq!(f.count("task_file_changes"), 0);

    // Precondition: create of an existing file.
    let out = run(&f.edit_args("apply", "c1", "src/a.txt", "create", "x"));
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("file_change_precondition"),
        "{}",
        stderr(&out)
    );
    assert_eq!(f.get("src/a.txt"), Some(b"one".to_vec()));
    assert_eq!(f.count("task_file_changes"), 0);

    // Non-vacuous control: the same call with the current fence writes.
    let applied = json_stdout(&run(&f.edit_args(
        "apply",
        "c1",
        "src/a.txt",
        "replace",
        "two",
    )));
    assert_eq!(applied["state"], "applied");
    assert_eq!(f.get("src/a.txt"), Some(b"two".to_vec()));

    // A later external edit blocks the revert and keeps the state applied.
    f.put("src/a.txt", b"manual");
    let out = run(&f.revert_args("c1"));
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("file_change_diverged"),
        "{}",
        stderr(&out)
    );
    assert_eq!(f.get("src/a.txt"), Some(b"manual".to_vec()));
    let state: String = rusqlite::Connection::open(&f.db)
        .expect("raw db")
        .query_row(
            "SELECT state FROM task_file_changes WHERE change_id = 'c1'",
            [],
            |row| row.get(0),
        )
        .expect("state");
    assert_eq!(state, "applied");

    // A root mismatch refuses without touching either file.
    let other = f.dir.path().join("other");
    fs::create_dir_all(other.join("src")).expect("other root");
    fs::write(other.join("src/a.txt"), b"two").expect("other file");
    let mut wrong_root = f.revert_args("c1");
    let root_index = wrong_root
        .iter()
        .position(|arg| arg == "--root")
        .expect("root flag");
    wrong_root[root_index + 1] = other.display().to_string();
    let out = run(&wrong_root);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("file_change_root_mismatch"),
        "{}",
        stderr(&out)
    );
    assert_eq!(f.get("src/a.txt"), Some(b"manual".to_vec()));
    assert_eq!(fs::read(other.join("src/a.txt")).expect("read"), b"two");
}

#[test]
fn authority_refusals_apply_through_the_cli() {
    let f = Fixture::new();
    f.register_project("observer");

    let out = run(&f.edit_args("apply", "c1", "src/a.txt", "replace", "two"));
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("file_change_policy_denied"),
        "{}",
        stderr(&out)
    );
    let out = run(&f.edit_args("preview", "c1", "src/a.txt", "replace", "two"));
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("file_change_policy_denied"),
        "{}",
        stderr(&out)
    );
    assert_eq!(f.get("src/a.txt"), Some(b"one".to_vec()));
    assert_eq!(f.count("task_file_changes"), 0);

    f.set_override(Some("assistant"));
    let out = run(&f.edit_args("apply", "c1", "src/a.txt", "replace", "two"));
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("file_change_approval_required"),
        "{}",
        stderr(&out)
    );
    assert_eq!(f.get("src/a.txt"), Some(b"one".to_vec()));
    assert_eq!(f.count("task_file_changes"), 0);

    f.set_override(Some("autonomous"));
    let applied = json_stdout(&run(&f.edit_args(
        "apply",
        "c1",
        "src/a.txt",
        "replace",
        "two",
    )));
    assert_eq!(applied["state"], "applied");
    assert_eq!(f.get("src/a.txt"), Some(b"two".to_vec()));

    // A tightened override refuses the revert write and leaves the state.
    f.set_override(Some("observer"));
    let out = run(&f.revert_args("c1"));
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("file_change_policy_denied"),
        "{}",
        stderr(&out)
    );
    assert_eq!(f.get("src/a.txt"), Some(b"two".to_vec()));
    let state: String = rusqlite::Connection::open(&f.db)
        .expect("raw db")
        .query_row(
            "SELECT state FROM task_file_changes WHERE change_id = 'c1'",
            [],
            |row| row.get(0),
        )
        .expect("state");
    assert_eq!(state, "applied");
}

#[test]
fn content_file_and_input_refusals() {
    let f = Fixture::new();
    let content = f.dir.path().join("new.txt");
    fs::write(&content, b"from file").expect("content file");
    let mut args = vec!["file-change".into(), "apply".into()];
    args.extend(f.scope_args());
    args.extend([
        "--change-id".into(),
        "create-1".into(),
        "--path".into(),
        "src/new.txt".into(),
        "--operation".into(),
        "create".into(),
        "--content-file".into(),
        content.display().to_string(),
    ]);
    let applied = json_stdout(&run(&args));
    assert_eq!(applied["state"], "applied");
    assert_eq!(f.get("src/new.txt"), Some(b"from file".to_vec()));

    // Delete with content is refused before any write.
    let out = run(&f.edit_args("apply", "d1", "src/new.txt", "delete", "unused"));
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("delete takes no --content"),
        "{}",
        stderr(&out)
    );
    assert_eq!(f.get("src/new.txt"), Some(b"from file".to_vec()));

    // Missing database is refused.
    let missing = f.dir.path().join("missing.sqlite");
    let out = run(&[
        "file-change".into(),
        "preview".into(),
        "--db".into(),
        missing.display().to_string(),
        "--project".into(),
        PROJECT.into(),
        "--task".into(),
        TASK.into(),
        "--root".into(),
        f.root_str(),
        "--task-version".into(),
        f.version.to_string(),
        "--steps".into(),
        "1".into(),
        "--change-id".into(),
        "x".into(),
        "--path".into(),
        "src/a.txt".into(),
        "--operation".into(),
        "delete".into(),
    ]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("database not found"),
        "{}",
        stderr(&out)
    );
    assert!(!missing.exists());
}

#[test]
fn malformed_or_empty_steps_are_refused_without_writes() {
    let f = Fixture::new();
    f.register_project("autonomous");
    for steps in ["", " ", "1,", "1,-2", "1,1", "abc", "--steps=-1"] {
        let mut args = f.edit_args("apply", "c1", "src/a.txt", "replace", "two");
        let depth = args
            .iter()
            .position(|arg| arg == "--steps")
            .expect("steps flag");
        if steps.starts_with("--steps=") {
            args.remove(depth + 1);
            args[depth] = steps.into();
        } else {
            args[depth + 1] = steps.into();
        }
        let out = run(&args);
        assert!(!out.status.success(), "steps {steps:?} must refuse");
        assert!(
            stderr(&out).contains("--steps must"),
            "steps {steps:?}: {}",
            stderr(&out)
        );
        assert_eq!(f.get("src/a.txt"), Some(b"one".to_vec()));
        assert_eq!(f.count("task_file_changes"), 0);
    }
}

#[test]
fn help_lists_the_file_change_command() {
    let out = run(&["--help".into()]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("file-change"), "{text}");
}

#[test]
fn steering_invalidation_refuses_the_cli_file_change() {
    let mut f = Fixture::new();
    f.register_project("autonomous");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time")
        .as_secs() as i64;
    let clock = FixedClock::new(now);
    let mut database = Database::open(&f.db).expect("open");
    let (_, task) = database
        .steer_task(
            PROJECT,
            TASK,
            f.version,
            &SteerUpdate {
                from_step: 1,
                invalidated_steps: vec![2],
                invalidated_approvals: Vec::new(),
                note: None,
            },
            &clock,
            &Redactor::empty(),
        )
        .expect("steer");
    drop(database);
    f.version = task.version;
    let mut steered = f.edit_args("apply", "c1", "src/a.txt", "replace", "two");
    let steps = steered
        .iter()
        .position(|arg| arg == "--steps")
        .expect("steps")
        + 1;
    steered[steps] = "1,2".into();
    let out = run(&steered);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("steering_invalidated"),
        "{}",
        stderr(&out)
    );
    assert_eq!(f.get("src/a.txt"), Some(b"one".to_vec()));
    assert_eq!(f.count("task_file_changes"), 0);
    // Control: an unaffected step still writes through the CLI caller.
    let out = run(&f.edit_args("apply", "c1", "src/a.txt", "replace", "two"));
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(f.get("src/a.txt"), Some(b"two".to_vec()));
    assert_eq!(f.count("task_file_changes"), 1);
}
