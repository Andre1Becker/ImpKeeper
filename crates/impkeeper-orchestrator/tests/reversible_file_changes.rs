//! Reversible worktree file changes (Q275, ADR 0182): schema 41, orchestrator
//! contract 47. Fixture evidence only: temporary worktrees and databases.

mod support;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::event::{EventEnvelope, EventType};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::impact::ImpactBudget;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_orchestrator::{
    FileChange, FileChangeKind, FileChangeScope, FileChangeState, FileEdit, LeaseProof,
    MAX_FILE_CHANGE_BYTES, NewFileChange, Orchestrator, OrchestratorError, SteerUpdate,
};
use impkeeper_security::policy::{PolicyEngine, ProjectPolicy};
use impkeeper_security::product_api::{
    ProductDataError, ProductFileDiffLine, file_change_diff, passes_redaction,
};
use impkeeper_storage::autonomy::AutonomyScope;
use impkeeper_storage::registry::{AgentProfileDraft, ProjectDraft};
use impkeeper_storage::{Database, MIGRATIONS, ReplayOutcome, StorageError};
use serde_json::{Value, json};

const PROJECT: &str = "project-a";
const TASK: &str = "task-a";

struct Fixture {
    dir: tempfile::TempDir,
    root: PathBuf,
    clock: FixedClock,
    orch: Orchestrator,
    version: u32,
    epoch: u32,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("worktree");
        fs::create_dir_all(root.join("src")).expect("root");
        let clock = FixedClock::new(100);
        let mut orch = Orchestrator::open(
            dir.path().join("db"),
            &clock,
            &mut DeterministicRandom::new(7),
        )
        .expect("open");
        support::activate_orchestrator(&mut orch);
        let redactor = Redactor::empty();
        orch.database_mut()
            .create_task(PROJECT, TASK, &clock, &redactor)
            .expect("task");
        let claimed = orch
            .database_mut()
            .claim_next_task(PROJECT, "worker", 600, &clock, &redactor)
            .expect("claim")
            .expect("queued");
        Self {
            dir,
            root,
            clock,
            orch,
            version: claimed.task.version,
            epoch: claimed.lease.lease_epoch,
        }
    }

    fn scope(&self) -> FileChangeScope<'static> {
        FileChangeScope {
            project_id: PROJECT,
            task_id: TASK,
            expected_version: self.version,
            proof: Some(LeaseProof {
                owner: "worker",
                lease_epoch: self.epoch,
            }),
            steps: &[1, 2],
        }
    }

    fn apply(
        &mut self,
        id: &str,
        rel: &str,
        edit: FileEdit<'_>,
    ) -> Result<FileChange, OrchestratorError> {
        let scope = self.scope();
        let redactor = Redactor::new(["hunter2-secret"]).expect("redactor");
        self.orch
            .apply_file_change(&self.root, &scope, id, rel, edit, &self.clock, &redactor)
    }

    fn revert(&mut self, id: &str) -> Result<FileChange, OrchestratorError> {
        let scope = self.scope();
        self.orch
            .revert_file_change(&self.root, &scope, id, &self.clock)
    }

    fn put(&self, rel: &str, contents: &[u8]) {
        fs::write(self.root.join(rel), contents).expect("write");
    }

    fn get(&self, rel: &str) -> Option<Vec<u8>> {
        fs::read(self.root.join(rel)).ok()
    }

    fn state(&self, id: &str) -> Option<FileChangeState> {
        self.orch
            .database()
            .file_change(PROJECT, TASK, id)
            .expect("lookup")
            .map(|change| change.state)
    }

    /// Makes the commit of `state` fail after the file access ran.
    fn lose_state_update(&self, state: &str) -> rusqlite::Connection {
        let conn = rusqlite::Connection::open(self.dir.path().join("db")).expect("db");
        conn.execute_batch(&format!(
            "CREATE TRIGGER lost BEFORE UPDATE ON task_file_changes
             WHEN NEW.state = '{state}' BEGIN SELECT RAISE(ABORT, 'lost'); END;"
        ))
        .expect("trigger");
        conn
    }
}

fn label<T: std::fmt::Debug>(result: Result<T, OrchestratorError>) -> &'static str {
    match result.expect_err("refused") {
        OrchestratorError::Storage(
            StorageError::FileChange(label) | StorageError::Emergency(label),
        ) => label,
        OrchestratorError::Storage(StorageError::ProjectMismatch { .. }) => "foreign_project",
        OrchestratorError::Storage(StorageError::VersionConflict { .. }) => "version",
        OrchestratorError::Storage(StorageError::StaleLease { .. }) => "stale_lease",
        OrchestratorError::Authority(label) => label,
        other => panic!("unexpected error: {other}"),
    }
}

fn inode(path: &Path) -> u64 {
    fs::metadata(path).expect("metadata").ino()
}

#[test]
fn create_replace_and_delete_round_trip_and_revert_writes_once() {
    let mut f = Fixture::new();
    f.put("src/replace", b"old\xff");
    f.put("src/delete", b"gone");
    for name in ["src/replace", "src/delete"] {
        fs::set_permissions(f.root.join(name), fs::Permissions::from_mode(0o750)).expect("mode");
    }
    f.apply("c", "src/create", FileEdit::Create(b"new"))
        .expect("create");
    f.apply("r", "src/replace", FileEdit::Replace(b"new"))
        .expect("replace");
    f.apply("d", "src/delete", FileEdit::Delete)
        .expect("delete");
    assert_eq!(f.get("src/create"), Some(b"new".to_vec()));
    assert_eq!(f.get("src/replace"), Some(b"new".to_vec()));
    assert_eq!(f.get("src/delete"), None);

    // Repeating an applied request writes nothing; reusing its ID is refused.
    let applied = inode(&f.root.join("src/replace"));
    f.apply("r", "./src/replace", FileEdit::Replace(b"new"))
        .expect("repeat");
    assert_eq!(inode(&f.root.join("src/replace")), applied);
    assert_eq!(
        label(f.apply("r", "src/replace", FileEdit::Replace(b"other"))),
        "file_change_exists"
    );

    for id in ["c", "r", "d"] {
        let change = f.revert(id).expect("revert");
        assert_eq!(change.state, FileChangeState::Reverted);
        assert_eq!(change.preimage, None);
    }
    assert_eq!(f.get("src/create"), None);
    assert_eq!(f.get("src/replace"), Some(b"old\xff".to_vec()));
    assert_eq!(f.get("src/delete"), Some(b"gone".to_vec()));
    let mode = fs::metadata(f.root.join("src/delete")).expect("meta");
    assert_eq!(mode.permissions().mode() & 0o7777, 0o750);

    let restored = inode(&f.root.join("src/replace"));
    f.put("src/create", b"later");
    f.revert("r").expect("repeat");
    f.revert("c").expect("repeat");
    assert_eq!(inode(&f.root.join("src/replace")), restored);
    assert_eq!(f.get("src/create"), Some(b"later".to_vec()));
    assert_eq!(fs::read_dir(f.root.join("src")).expect("dir").count(), 3);
}

#[test]
fn revert_never_overwrites_a_later_edit_or_change() {
    let mut f = Fixture::new();
    f.put("a", b"one");
    f.apply("first", "a", FileEdit::Replace(b"two"))
        .expect("apply");
    f.put("a", b"manual");
    assert_eq!(label(f.revert("first")), "file_change_diverged");
    // Undoing the edit by hand does not let an applied change skip the check.
    f.put("a", b"one");
    assert_eq!(label(f.revert("first")), "file_change_diverged");
    assert_eq!(f.state("first"), Some(FileChangeState::Applied));

    f.put("a", b"two");
    f.apply("second", "a", FileEdit::Replace(b"three"))
        .expect("apply");
    f.apply("third", "a", FileEdit::Replace(b"two"))
        .expect("apply");
    assert_eq!(label(f.revert("first")), "file_change_superseded");
    assert_eq!(f.get("a"), Some(b"two".to_vec()));

    let other = f.dir.path().join("other");
    fs::create_dir(&other).expect("other");
    fs::write(other.join("a"), b"two").expect("write");
    let scope = f.scope();
    assert_eq!(
        label(f.orch.revert_file_change(&other, &scope, "third", &f.clock)),
        "file_change_root_mismatch"
    );
    assert_eq!(fs::read(other.join("a")).expect("read"), b"two");
}

#[test]
fn refusals_write_nothing() {
    let mut f = Fixture::new();
    let outside = f.dir.path().join("outside");
    fs::create_dir(&outside).expect("outside");
    fs::write(outside.join("secret"), b"keep").expect("write");
    symlink(outside.join("secret"), f.root.join("link")).expect("symlink");
    symlink(&outside, f.root.join("linkdir")).expect("symlink");
    fs::hard_link(outside.join("secret"), f.root.join("hard")).expect("hardlink");
    let absolute = outside.join("secret").to_string_lossy().into_owned();
    for rel in [
        "../outside/secret",
        &absolute,
        "link",
        "linkdir/secret",
        "linkdir/new",
        "hard",
        "src",
        "missing/new",
    ] {
        for edit in [
            FileEdit::Create(b"x"),
            FileEdit::Replace(b"x"),
            FileEdit::Delete,
        ] {
            assert_eq!(
                label(f.apply("escape", rel, edit)),
                "file_change_path_denied",
                "{rel}"
            );
        }
    }
    assert_eq!(fs::read(outside.join("secret")).expect("read"), b"keep");
    assert_eq!(fs::read_dir(&outside).expect("dir").count(), 1);
    assert_eq!(f.state("escape"), None);

    f.put("secret", b"token=hunter2-secret");
    for edit in [FileEdit::Replace(b"x"), FileEdit::Delete] {
        assert_eq!(label(f.apply("s", "secret", edit)), "file_change_secret");
    }
    assert_eq!(f.get("secret"), Some(b"token=hunter2-secret".to_vec()));
    let large = vec![0; MAX_FILE_CHANGE_BYTES + 1];
    f.put("large", &large);
    assert_eq!(
        label(f.apply("l", "large", FileEdit::Delete)),
        "file_change_too_large"
    );
    assert_eq!(
        label(f.apply("l", "new", FileEdit::Create(&large))),
        "file_change_too_large"
    );
    assert_eq!(
        label(f.apply("p", "secret", FileEdit::Create(b"x"))),
        "file_change_precondition"
    );
    assert_eq!(f.get("new"), None);

    // Foreign project, foreign task, stale version and stale lease.
    f.put("a", b"one");
    f.apply("mine", "a", FileEdit::Replace(b"two"))
        .expect("apply");
    f.orch
        .database_mut()
        .create_task("project-b", "task-b", &f.clock, &Redactor::empty())
        .expect("task");
    let good = f.scope();
    for (scope, expected) in [
        (
            FileChangeScope {
                project_id: "project-b",
                ..good
            },
            "foreign_project",
        ),
        (
            FileChangeScope {
                project_id: "project-b",
                task_id: "task-b",
                expected_version: 1,
                proof: None,
                steps: &[1, 2],
            },
            "file_change_unknown",
        ),
        (
            FileChangeScope {
                expected_version: good.expected_version + 1,
                ..good
            },
            "version",
        ),
        (
            FileChangeScope {
                proof: None,
                ..good
            },
            "stale_lease",
        ),
    ] {
        assert_eq!(
            label(f.orch.revert_file_change(&f.root, &scope, "mine", &f.clock)),
            expected
        );
        if expected != "file_change_unknown" {
            assert!(
                f.orch
                    .apply_file_change(
                        &f.root,
                        &scope,
                        "foreign",
                        "a",
                        FileEdit::Delete,
                        &f.clock,
                        &Redactor::empty()
                    )
                    .is_err()
            );
        }
    }
    f.orch
        .database_mut()
        .create_task(PROJECT, "task-c", &f.clock, &Redactor::empty())
        .expect("task");
    let sibling = FileChangeScope {
        task_id: "task-c",
        expected_version: 1,
        proof: None,
        ..good
    };
    assert_eq!(
        label(
            f.orch
                .revert_file_change(&f.root, &sibling, "mine", &f.clock)
        ),
        "file_change_unknown"
    );
    assert_eq!(f.get("a"), Some(b"two".to_vec()));

    f.orch
        .activate_emergency_stop("owner", None, &f.clock)
        .expect("stop");
    assert_eq!(label(f.revert("mine")), "emergency_stop_active");
    assert_eq!(
        label(f.apply("stopped", "new", FileEdit::Create(b"x"))),
        "emergency_stop_active"
    );
    assert_eq!(f.get("a"), Some(b"two".to_vec()));
    assert_eq!(f.get("new"), None);
}

/// Edits the file when the apply takes its second clock reading, between the
/// recorded intent and the write: a second host applying the same edit.
struct RacingClock {
    reads: AtomicU32,
    path: PathBuf,
}

impl Clock for RacingClock {
    fn now_unix_seconds(&self) -> i64 {
        if self.reads.fetch_add(1, Ordering::SeqCst) == 1 {
            fs::write(&self.path, b"two").expect("race");
        }
        100
    }
}

#[test]
fn a_change_that_never_wrote_cannot_be_reverted_onto_later_content() {
    let mut f = Fixture::new();

    // Write failure, then the same delete by hand.
    f.put("src/b", b"one");
    let src = f.root.join("src");
    fs::set_permissions(&src, fs::Permissions::from_mode(0o500)).expect("mode");
    assert_eq!(
        label(f.apply("failed", "src/b", FileEdit::Delete)),
        "file_change_io"
    );
    fs::set_permissions(&src, fs::Permissions::from_mode(0o700)).expect("mode");
    fs::remove_file(f.root.join("src/b")).expect("by hand");

    // The same edit lands first, so the apply diverges before writing.
    f.put("a", b"one");
    let clock = RacingClock {
        reads: AtomicU32::new(0),
        path: f.root.join("a"),
    };
    let scope = f.scope();
    assert_eq!(
        label(f.orch.apply_file_change(
            &f.root,
            &scope,
            "raced",
            "a",
            FileEdit::Replace(b"two"),
            &clock,
            &Redactor::empty()
        )),
        "file_change_diverged"
    );

    for id in ["failed", "raced"] {
        assert_eq!(f.state(id), Some(FileChangeState::Reverted), "{id}");
        assert_eq!(f.revert(id).expect("no-op").preimage, None);
    }
    assert_eq!(f.get("src/b"), None);
    assert_eq!(f.get("a"), Some(b"two".to_vec()));
}

#[test]
fn overlapping_roots_share_one_path() {
    let mut f = Fixture::new();
    f.put("src/a", b"one");
    let outer = f.root.clone();
    let inner = f.root.join("src");
    let scope = f.scope();
    let redactor = Redactor::empty();
    f.orch
        .apply_file_change(
            &outer,
            &scope,
            "outer",
            "src/a",
            FileEdit::Replace(b"two"),
            &f.clock,
            &redactor,
        )
        .expect("apply");
    let conn = f.lose_state_update("applied");
    assert!(
        f.orch
            .apply_file_change(
                &inner,
                &scope,
                "inner",
                "a",
                FileEdit::Replace(b"one"),
                &f.clock,
                &redactor
            )
            .is_err()
    );
    conn.execute_batch("DROP TRIGGER lost").expect("drop");
    assert_eq!(
        label(f.apply("next", "src/a", FileEdit::Delete)),
        "file_change_unresolved"
    );
    assert_eq!(label(f.revert("outer")), "file_change_superseded");
}

#[test]
fn debug_output_omits_file_contents() {
    assert_eq!(format!("{:?}", FileEdit::Create(b"body")), "Create(..)");
    let change = NewFileChange {
        change_id: "c",
        root: "/wt",
        rel_path: "a",
        kind: FileChangeKind::Replace,
        preimage: Some(b"body"),
        pre_digest: None,
        pre_mode: None,
        post_digest: None,
    };
    assert!(!format!("{change:?}").contains("preimage"));
}

#[test]
fn crash_windows_stay_unresolved_and_reconcile_by_digest() {
    let mut f = Fixture::new();
    let redactor = Redactor::empty();
    // Intent recorded, file never written.
    f.put("a", b"one");
    let scope = f.scope();
    let pre = "7692c3ad3540bb803c020b3aee66cd8887123234ea0c6e7143c0add73ff431ed";
    let post = "3fc4ccfe745870e2c0d99f71f30ff0656c8dedd41cc1d7d3d376b0dbe685e2f3";
    let root = f.root.canonicalize().expect("root");
    f.orch
        .database_mut()
        .record_file_change_intent(
            &scope,
            &NewFileChange {
                change_id: "unwritten",
                root: root.to_str().expect("utf-8"),
                rel_path: "a",
                kind: FileChangeKind::Replace,
                preimage: Some(b"one"),
                pre_digest: Some(pre),
                pre_mode: Some(0o644),
                post_digest: Some(post),
            },
            &f.clock,
            &redactor,
        )
        .expect("intent");
    for id in ["unwritten", "next"] {
        assert_eq!(
            label(f.apply(id, "a", FileEdit::Replace(b"two"))),
            "file_change_unresolved"
        );
    }
    let before = inode(&f.root.join("a"));
    assert_eq!(
        f.revert("unwritten").expect("settle").state,
        FileChangeState::Reverted
    );
    assert_eq!(inode(&f.root.join("a")), before);

    // Written, but the applied state was lost: revert restores by digest.
    let conn = f.lose_state_update("applied");
    assert!(f.apply("lost", "a", FileEdit::Replace(b"two")).is_err());
    conn.execute_batch("DROP TRIGGER lost").expect("drop");
    assert_eq!(f.state("lost"), Some(FileChangeState::Intent));
    assert_eq!(f.get("a"), Some(b"two".to_vec()));
    f.revert("lost").expect("revert");
    assert_eq!(f.get("a"), Some(b"one".to_vec()));

    // Revert recorded, write failed: the change stays `Reverting` until the
    // digest is checked again.
    f.apply("unrestored", "src/b", FileEdit::Create(b"two"))
        .expect("apply");
    let src = f.root.join("src");
    fs::set_permissions(&src, fs::Permissions::from_mode(0o500)).expect("mode");
    assert_eq!(label(f.revert("unrestored")), "file_change_io");
    assert_eq!(f.state("unrestored"), Some(FileChangeState::Reverting));
    fs::set_permissions(&src, fs::Permissions::from_mode(0o700)).expect("mode");
    f.revert("unrestored").expect("revert");
    assert_eq!(f.get("src/b"), None);

    // Revert written, but the reverted state was lost: no second write.
    f.apply("again", "a", FileEdit::Replace(b"two"))
        .expect("apply");
    let conn = f.lose_state_update("reverted");
    assert!(f.revert("again").is_err());
    conn.execute_batch("DROP TRIGGER lost").expect("drop");
    assert_eq!(f.state("again"), Some(FileChangeState::Reverting));
    assert_eq!(f.get("a"), Some(b"one".to_vec()));
    let restored = inode(&f.root.join("a"));
    f.revert("again").expect("settle");
    assert_eq!(inode(&f.root.join("a")), restored);

    // An unresolved change never overwrites a third content.
    let conn = f.lose_state_update("applied");
    assert!(f.apply("third", "a", FileEdit::Replace(b"two")).is_err());
    conn.execute_batch("DROP TRIGGER lost").expect("drop");
    f.put("a", b"manual");
    assert_eq!(label(f.revert("third")), "file_change_diverged");
    assert_eq!(f.state("third"), Some(FileChangeState::Intent));
    assert_eq!(f.get("a"), Some(b"manual".to_vec()));
}

#[test]
fn schema_40_refuses_and_upgrades() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("db");
    let clock = FixedClock::new(100);
    let raw = rusqlite::Connection::open(&path).expect("raw");
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL,
         applied_at INTEGER NOT NULL)",
    )
    .expect("table");
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 40) {
        raw.execute_batch(migration.sql).expect("migration");
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .expect("record");
    }
    drop(raw);
    let mut db = Database::open(&path).expect("open");
    db.create_task(PROJECT, TASK, &clock, &Redactor::empty())
        .expect("task");
    assert!(matches!(
        db.file_change(PROJECT, TASK, "c"),
        Err(StorageError::InvalidInput(label)) if label == "file_change_schema"
    ));
    assert_eq!(
        OrchestratorError::Storage(StorageError::InvalidInput("file_change_schema".into())).label(),
        "file_change_schema"
    );
    let applied = db.migrate(&clock).expect("upgrade");
    assert_eq!(applied.len(), 11);
    assert_eq!(applied[0].name, "0041_task_file_changes");
    assert_eq!(db.schema_version().expect("schema"), 51);
    assert_eq!(db.file_change(PROJECT, TASK, "c").expect("lookup"), None);
    db.get_task(PROJECT, TASK).expect("legacy task");
}

fn set_policy(f: &mut Fixture, denied: &[&str], budget: Option<ImpactBudget>) {
    let mut engine = PolicyEngine::new();
    engine.set_project_policy(
        PROJECT,
        ProjectPolicy {
            denied_operations: denied.iter().map(|op| op.to_string()).collect(),
            preauthorized_r3_operations: vec![],
            impact_budget: budget,
        },
    );
    f.orch.set_host_policy(engine);
}

fn apply_new(f: &mut Fixture, id: &str) -> &'static str {
    label(f.apply(id, id, FileEdit::Create(b"x")))
}

/// Registers `PROJECT` with an agent profile of the given level.
fn register(f: &mut Fixture, level: &str) {
    let root = f.root.to_string_lossy().into_owned();
    let db = f.orch.database_mut();
    db.create_agent_profile(
        &AgentProfileDraft {
            name: "Helper".into(),
            slug: Some("helper".into()),
            instructions: None,
            preferred_model: None,
            autonomy_level: Some(level.into()),
        },
        100,
    )
    .expect("profile");
    db.create_project(
        &ProjectDraft {
            name: "Project".into(),
            slug: Some(PROJECT.into()),
            root,
            policy_preset: "standard".into(),
            agent_profile: "helper".into(),
            adopt: true,
            indexing: None,
        },
        100,
        &[],
    )
    .expect("project");
}

fn set_override(f: &mut Fixture, scope: AutonomyScope, level: Option<&str>) {
    let slug = match scope {
        AutonomyScope::Project => PROJECT,
        AutonomyScope::Profile => "helper",
    };
    let db = f.orch.database_mut();
    let previous = db.autonomy_override(scope, slug).expect("override").level;
    db.set_autonomy_override(scope, slug, level, previous, 100)
        .expect("set");
}

#[test]
fn preview_writes_nothing_and_reports_a_budget_wait_without_parking() {
    let mut f = Fixture::new();
    f.put("src/a", b"one");
    let scope = f.scope();
    let redactor = Redactor::empty();
    let task_before = f.orch.database().get_task(PROJECT, TASK).expect("task");
    let events_before: i64 = rusqlite::Connection::open(f.dir.path().join("db"))
        .expect("raw db")
        .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
        .expect("events");

    let preview = f
        .orch
        .preview_file_change(
            &f.root,
            &scope,
            "c",
            "src/a",
            FileEdit::Replace(b"two"),
            &f.clock,
            &redactor,
        )
        .expect("preview");
    assert!(preview.would_write);
    assert!(!preview.impact_wait);
    assert_eq!(
        preview.pre_digest.as_deref(),
        Some("7692c3ad3540bb803c020b3aee66cd8887123234ea0c6e7143c0add73ff431ed")
    );
    assert_eq!(
        preview.post_digest.as_deref(),
        Some("3fc4ccfe745870e2c0d99f71f30ff0656c8dedd41cc1d7d3d376b0dbe685e2f3")
    );
    assert_eq!(f.get("src/a"), Some(b"one".to_vec()));
    assert_eq!(f.state("c"), None);
    assert_eq!(
        f.orch
            .database()
            .list_impact_ledger(PROJECT, TASK)
            .expect("ledger")
            .len(),
        0
    );
    let task_after = f.orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task_after.version, task_before.version);
    assert_eq!(task_after.status, task_before.status);
    let events_after: i64 = rusqlite::Connection::open(f.dir.path().join("db"))
        .expect("raw db")
        .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
        .expect("events");
    assert_eq!(events_after, events_before);

    // Stale version and lease refuse preview like apply.
    let stale_version = FileChangeScope {
        expected_version: scope.expected_version + 1,
        ..scope
    };
    assert_eq!(
        label(f.orch.preview_file_change(
            &f.root,
            &stale_version,
            "c",
            "src/a",
            FileEdit::Replace(b"two"),
            &f.clock,
            &redactor
        )),
        "version"
    );
    let stale_lease = FileChangeScope {
        proof: None,
        ..scope
    };
    assert_eq!(
        label(f.orch.preview_file_change(
            &f.root,
            &stale_lease,
            "c",
            "src/a",
            FileEdit::Replace(b"two"),
            &f.clock,
            &redactor
        )),
        "stale_lease"
    );

    // A configured budget is reported without parking or counting the path.
    set_policy(
        &mut f,
        &[],
        Some(ImpactBudget {
            max_changed_files: 0,
            max_external_effects: 0,
            max_distinct_targets: 0,
        }),
    );
    let waiting = f
        .orch
        .preview_file_change(
            &f.root,
            &scope,
            "c",
            "src/a",
            FileEdit::Replace(b"two"),
            &f.clock,
            &redactor,
        )
        .expect("preview over budget");
    assert!(waiting.would_write);
    assert!(waiting.impact_wait);
    assert_eq!(f.get("src/a"), Some(b"one".to_vec()));
    assert_eq!(f.state("c"), None);
    assert_eq!(
        f.orch
            .database()
            .list_impact_ledger(PROJECT, TASK)
            .expect("ledger")
            .len(),
        0
    );
    let still_active = f.orch.database().get_task(PROJECT, TASK).expect("task");
    assert!(still_active.status.requires_lease());
    assert_eq!(still_active.version, task_before.version);

    // An applied identical change previews as a read-only no-op.
    set_policy(&mut f, &[], None);
    f.apply("c", "src/a", FileEdit::Replace(b"two"))
        .expect("apply");
    let repeated = f
        .orch
        .preview_file_change(
            &f.root,
            &scope,
            "c",
            "src/a",
            FileEdit::Replace(b"two"),
            &f.clock,
            &redactor,
        )
        .expect("repeat preview");
    assert!(!repeated.would_write);
    assert!(!repeated.impact_wait);
}

#[test]
fn only_a_policy_allow_writes_in_either_direction() {
    let mut f = Fixture::new();
    register(&mut f, "observer");
    assert_eq!(apply_new(&mut f, "a"), "file_change_policy_denied");
    for (level, expected) in [
        ("observer", "file_change_policy_denied"),
        ("assistant", "file_change_approval_required"),
    ] {
        set_override(&mut f, AutonomyScope::Profile, Some(level));
        assert_eq!(apply_new(&mut f, "a"), expected);
    }
    set_override(&mut f, AutonomyScope::Profile, Some("autonomous"));
    set_policy(&mut f, &["file_change"], None);
    assert_eq!(apply_new(&mut f, "a"), "file_change_policy_denied");
    assert_eq!(f.get("a"), None);
    assert_eq!(f.state("a"), None);
    set_policy(&mut f, &[], None);

    // A loosened override reaches the next write of the running task.
    for level in ["developer", "operator", "autonomous"] {
        set_override(&mut f, AutonomyScope::Project, Some(level));
        f.apply(level, level, FileEdit::Create(b"x"))
            .expect("apply");
    }
    // So does a tightened one, for writes and for the revert write.
    set_override(&mut f, AutonomyScope::Project, Some("observer"));
    assert_eq!(apply_new(&mut f, "b"), "file_change_policy_denied");
    assert_eq!(label(f.revert("autonomous")), "file_change_policy_denied");
    assert_eq!(f.get("autonomous"), Some(b"x".to_vec()));
    assert_eq!(f.state("autonomous"), Some(FileChangeState::Applied));

    set_override(&mut f, AutonomyScope::Project, None);
    f.revert("autonomous").expect("profile override again");
    set_override(&mut f, AutonomyScope::Profile, None);
    assert_eq!(apply_new(&mut f, "b"), "file_change_policy_denied");
}

#[test]
fn an_unreadable_level_refuses_the_write() {
    let mut f = Fixture::new();
    register(&mut f, "autonomous");
    f.apply("a", "a", FileEdit::Create(b"x")).expect("apply");
    let conn = rusqlite::Connection::open(f.dir.path().join("db")).expect("db");
    conn.execute_batch(
        "PRAGMA ignore_check_constraints = ON;
         INSERT INTO autonomy_overrides VALUES ('project', 'project-a', 'root', 100);",
    )
    .expect("corrupt");
    assert_eq!(apply_new(&mut f, "b"), "file_change_autonomy_unavailable");
    assert_eq!(label(f.revert("a")), "file_change_autonomy_unavailable");
    conn.execute_batch("DROP TABLE autonomy_overrides")
        .expect("drop");
    assert_eq!(apply_new(&mut f, "b"), "file_change_autonomy_unavailable");
    assert_eq!(f.get("b"), None);
    assert_eq!(f.get("a"), Some(b"x".to_vec()));
}

#[test]
fn an_autonomous_override_never_bypasses_the_invariants() {
    let mut f = Fixture::new();
    register(&mut f, "observer");
    set_override(&mut f, AutonomyScope::Project, Some("autonomous"));
    f.apply("a", "a", FileEdit::Create(b"x"))
        .expect("the override itself allows");

    // Another project's task.
    let scope = FileChangeScope {
        project_id: "project-b",
        ..f.scope()
    };
    let cross = f.orch.apply_file_change(
        &f.root,
        &scope,
        "c",
        "c",
        FileEdit::Create(b"x"),
        &f.clock,
        &Redactor::empty(),
    );
    assert_eq!(label(cross), "foreign_project");
    f.put("secret", b"token=hunter2-secret");
    assert_eq!(
        label(f.apply("s", "secret", FileEdit::Delete)),
        "file_change_secret"
    );
    set_policy(&mut f, &["file_change"], None);
    assert_eq!(apply_new(&mut f, "c"), "file_change_policy_denied");
    f.orch
        .activate_emergency_stop("owner", None, &f.clock)
        .expect("stop");
    set_policy(&mut f, &[], None);
    assert_eq!(apply_new(&mut f, "c"), "emergency_stop_active");
    assert_eq!(f.get("c"), None);

    let mut f = Fixture::new();
    register(&mut f, "observer");
    set_override(&mut f, AutonomyScope::Project, Some("autonomous"));
    set_policy(
        &mut f,
        &[],
        Some(ImpactBudget {
            max_changed_files: 0,
            max_external_effects: 0,
            max_distinct_targets: 0,
        }),
    );
    assert_eq!(apply_new(&mut f, "c"), "file_change_impact_wait");
    assert_eq!(f.get("c"), None);
}

#[test]
fn over_budget_apply_parks_the_task_without_intent_or_write() {
    let mut f = Fixture::new();
    set_policy(
        &mut f,
        &[],
        Some(ImpactBudget {
            max_changed_files: 1,
            max_external_effects: 0,
            max_distinct_targets: 0,
        }),
    );
    f.apply("a", "a", FileEdit::Create(b"x")).expect("within");
    // The same path counts once.
    f.apply("b", "a", FileEdit::Replace(b"y"))
        .expect("same file");
    // This would exceed the budget, but a malformed intent must be refused
    // before it can park the task or leave an intent.
    let invalid = "c".repeat(65);
    assert!(f.apply(&invalid, "src/c", FileEdit::Create(b"x")).is_err());
    let task = f.orch.database().get_task(PROJECT, TASK).expect("task");
    assert!(task.status.requires_lease());
    assert_eq!(f.get("src/c"), None);
    assert_eq!(f.state(&invalid), None);

    assert_eq!(
        label(f.apply("c", "src/c", FileEdit::Create(b"x"))),
        "file_change_impact_wait"
    );
    assert_eq!(f.get("src/c"), None);
    assert_eq!(f.state("c"), None);
    let task = f.orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status.as_str(), "waiting");
}

#[test]
fn product_file_diff_serves_applied_changes_and_refuses_denied_or_diverged_ones() {
    let mut f = Fixture::new();
    f.put("src/a", b"one\ntwo\n");
    register(&mut f, "observer");

    // Policy-denied apply with preview-able content leaves zero rows and no preview.
    assert_eq!(
        label(f.apply("denied", "src/a", FileEdit::Replace(b"one\nTWO\n"))),
        "file_change_policy_denied"
    );
    assert_eq!(f.state("denied"), None);
    assert_eq!(f.get("src/a"), Some(b"one\ntwo\n".to_vec()));
    assert_eq!(
        file_change_diff(f.orch.database(), PROJECT, TASK, "denied"),
        Err(ProductDataError::NotFound)
    );

    set_override(&mut f, AutonomyScope::Project, Some("autonomous"));
    let applied = f
        .apply("c1", "src/a", FileEdit::Replace(b"one\nTWO\n"))
        .expect("apply");
    assert_eq!(applied.state, FileChangeState::Applied);
    let diff = file_change_diff(f.orch.database(), PROJECT, TASK, "c1").expect("diff");
    assert_eq!(diff.project_id, PROJECT);
    assert_eq!(diff.task_id, TASK);
    assert_eq!(diff.change_id, "c1");
    assert_eq!(diff.rel_path, "src/a");
    assert_eq!(diff.kind, "replace");
    assert_eq!(diff.state, "applied");
    assert!(!diff.truncated);
    assert_eq!(
        diff.lines,
        vec![
            ProductFileDiffLine {
                kind: "hunk",
                text: "@@ -1,2 +1,2 @@".into()
            },
            ProductFileDiffLine {
                kind: "context",
                text: "one".into()
            },
            ProductFileDiffLine {
                kind: "remove",
                text: "two".into()
            },
            ProductFileDiffLine {
                kind: "add",
                text: "TWO".into()
            },
        ]
    );
    // Cross-project and cross-task isolation.
    assert_eq!(
        file_change_diff(f.orch.database(), "project-b", TASK, "c1"),
        Err(ProductDataError::NotFound)
    );
    assert_eq!(
        file_change_diff(f.orch.database(), PROJECT, "task-b", "c1"),
        Err(ProductDataError::NotFound)
    );

    // Create and delete diffs derive from the preimage and the recorded post state.
    f.apply("c2", "src/new", FileEdit::Create(b"new\n"))
        .expect("create");
    let created = file_change_diff(f.orch.database(), PROJECT, TASK, "c2").expect("create diff");
    assert_eq!(created.kind, "create");
    assert_eq!(
        created.lines,
        vec![
            ProductFileDiffLine {
                kind: "hunk",
                text: "@@ -0,0 +1,1 @@".into()
            },
            ProductFileDiffLine {
                kind: "add",
                text: "new".into()
            },
        ]
    );
    f.apply("c3", "src/new", FileEdit::Delete).expect("delete");
    let deleted = file_change_diff(f.orch.database(), PROJECT, TASK, "c3").expect("delete diff");
    assert_eq!(deleted.kind, "delete");
    assert_eq!(
        deleted.lines,
        vec![
            ProductFileDiffLine {
                kind: "hunk",
                text: "@@ -1,1 +0,0 @@".into()
            },
            ProductFileDiffLine {
                kind: "remove",
                text: "new".into()
            },
        ]
    );

    // A denied path never records a row and produces no preview.
    assert_eq!(
        label(f.apply("escape", "../outside", FileEdit::Create(b"x"))),
        "file_change_path_denied"
    );
    assert_eq!(f.state("escape"), None);
    assert_eq!(
        file_change_diff(f.orch.database(), PROJECT, TASK, "escape"),
        Err(ProductDataError::NotFound)
    );

    // A reverted change produces no preview.
    f.revert("c1").expect("revert");
    assert_eq!(
        file_change_diff(f.orch.database(), PROJECT, TASK, "c1"),
        Err(ProductDataError::NotFound)
    );

    // A file that no longer matches the recorded post digest produces no preview.
    f.apply("c4", "src/a", FileEdit::Replace(b"one\nFOUR\n"))
        .expect("apply c4");
    f.put("src/a", b"one\nTAMPER\n");
    assert_eq!(
        file_change_diff(f.orch.database(), PROJECT, TASK, "c4"),
        Err(ProductDataError::ResultUnsupported)
    );
}

#[test]
fn product_file_diff_refuses_unconfirmed_changes_and_never_stores_the_post_canary() {
    let mut f = Fixture::new();
    f.put("src/a", b"old\n");
    register(&mut f, "observer");
    set_override(&mut f, AutonomyScope::Project, Some("autonomous"));
    f.apply("c1", "src/a", FileEdit::Replace(b"new\nhunter2-secret\n"))
        .expect("apply");
    // Positive control: the raw projection carries the canary line; the
    // configured redactor refuses the response unchanged.
    let diff = file_change_diff(f.orch.database(), PROJECT, TASK, "c1").expect("diff");
    assert!(diff.lines.iter().any(|line| line.text == "hunter2-secret"));
    let redactor = Redactor::new(["hunter2-secret"]).expect("redactor");
    assert!(!passes_redaction(&redactor, &diff.to_json()));
    // The post content was never written to the state database (only its digest).
    for name in ["db", "db-wal", "db-shm"] {
        if let Ok(bytes) = fs::read(f.dir.path().join(name)) {
            assert!(
                !bytes
                    .windows(b"hunter2-secret".len())
                    .any(|window| window == b"hunter2-secret"),
                "{name} must not contain the post canary"
            );
        }
    }

    // The confirmation guard is non-vacuous: the row still has its preimage and
    // its file matches the post digest, but an unconfirmed state yields no preview.
    for state in ["intent", "reverting", "reverted"] {
        let conn = rusqlite::Connection::open(f.dir.path().join("db")).expect("raw db");
        conn.execute(
            "UPDATE task_file_changes SET state = ?1 WHERE change_id = 'c1'",
            [state],
        )
        .expect("set state");
        assert_eq!(
            file_change_diff(f.orch.database(), PROJECT, TASK, "c1"),
            Err(ProductDataError::NotFound),
            "state {state} must not preview"
        );
    }
}

fn file_change_events(f: &Fixture) -> Vec<EventEnvelope> {
    match f
        .orch
        .database()
        .replay(PROJECT, TASK, None)
        .expect("replay")
    {
        ReplayOutcome::Events(page) => page
            .events
            .into_iter()
            .filter(|event| event.event_type == EventType::FileChangeApplied)
            .collect(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

#[test]
fn file_change_apply_emits_one_bounded_metadata_event_and_replays_once() {
    use std::str::FromStr;

    assert_eq!(
        EventType::from_str("file_change_applied"),
        Ok(EventType::FileChangeApplied)
    );
    assert_eq!(EventType::FileChangeApplied.as_str(), "file_change_applied");

    let mut f = Fixture::new();
    f.put("src/a", b"one\n");
    register(&mut f, "observer");
    set_override(&mut f, AutonomyScope::Project, Some("autonomous"));
    assert!(file_change_events(&f).is_empty());

    f.apply("c1", "src/a", FileEdit::Replace(b"two\nhunter2-secret\n"))
        .expect("apply");
    let events = file_change_events(&f);
    assert_eq!(events.len(), 1);
    let event = &events[0];
    let payload = event.payload.as_object().expect("object payload");
    let mut keys: Vec<&str> = payload.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["change_id", "kind", "rel_path", "state"]);
    assert_eq!(event.payload["change_id"], "c1");
    assert_eq!(event.payload["rel_path"], "src/a");
    assert_eq!(event.payload["kind"], "replace");
    assert_eq!(event.payload["state"], "applied");
    let json = serde_json::to_string(&event.payload).expect("json");
    // No file content, post content or secret canary reaches the event.
    assert!(!json.contains("hunter2-secret"));
    assert!(!json.contains("two"));
    assert_eq!(
        event.state_version,
        f.orch
            .database()
            .get_task(PROJECT, TASK)
            .expect("task")
            .version
    );

    // A fresh Database opened from the same file still reads the stored event.
    let fresh = Database::open_migrated(
        f.dir.path().join("db"),
        &f.clock,
        &mut DeterministicRandom::new(11),
    )
    .expect("reopen");
    let stored_events = match fresh.replay(PROJECT, TASK, None).expect("fresh replay") {
        ReplayOutcome::Events(page) => page
            .events
            .into_iter()
            .filter(|item| item.event_type == EventType::FileChangeApplied)
            .collect::<Vec<_>>(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    assert_eq!(stored_events.len(), 1);
    assert_eq!(stored_events[0].payload, event.payload);

    // Replay with the signed cursor: the first page carries the event once, the
    // next cursor yields no duplicate.
    let page = match f
        .orch
        .database()
        .replay(PROJECT, TASK, None)
        .expect("replay")
    {
        ReplayOutcome::Events(page) => page,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    let cursor = page.next_cursor.clone().expect("cursor");
    assert_eq!(
        page.events
            .iter()
            .filter(|item| item.event_type == EventType::FileChangeApplied)
            .count(),
        1
    );
    let after = match f
        .orch
        .database()
        .replay(PROJECT, TASK, Some(&cursor))
        .expect("replay")
    {
        ReplayOutcome::Events(page) => page,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    assert!(after.events.is_empty());

    // A repeated apply and a revert emit no event.
    f.apply("c1", "src/a", FileEdit::Replace(b"two\nhunter2-secret\n"))
        .expect("repeat");
    f.revert("c1").expect("revert");
    assert_eq!(file_change_events(&f).len(), 1);
}

struct PayloadMutatingRedactor {
    inner: Redactor,
}

impl PayloadRedactor for PayloadMutatingRedactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        let mut redacted = self.inner.redact(value)?;
        if let Some(object) = redacted.as_object_mut() {
            object.insert("extra".to_string(), json!("mutated"));
        }
        Ok(redacted)
    }
}

#[test]
fn redactor_that_changes_the_event_payload_fails_closed_before_writing() {
    let mut f = Fixture::new();
    f.put("src/a", b"one\n");
    register(&mut f, "observer");
    set_override(&mut f, AutonomyScope::Project, Some("autonomous"));
    let scope = f.scope();
    let redactor = PayloadMutatingRedactor {
        inner: Redactor::new(["hunter2-secret"]).expect("redactor"),
    };
    let result = f.orch.apply_file_change(
        &f.root,
        &scope,
        "mutated",
        "src/a",
        FileEdit::Replace(b"two\n"),
        &f.clock,
        &redactor,
    );
    assert_eq!(label(result), "file_change_secret");
    // The check runs before the file step: the state stays Intent, no event is
    // stored and the file was never written.
    assert_eq!(f.state("mutated"), Some(FileChangeState::Intent));
    assert_eq!(f.get("src/a"), Some(b"one\n".to_vec()));
    assert!(file_change_events(&f).is_empty());
}

#[test]
fn denied_or_unwritten_file_change_emits_no_event_and_reverted_has_no_preview() {
    let mut f = Fixture::new();
    f.put("src/a", b"one\ntwo\n");
    register(&mut f, "observer");

    // A policy-denied apply with preview-able content leaves zero rows, zero
    // events, the file unchanged and no diff.
    assert_eq!(
        label(f.apply("denied", "src/a", FileEdit::Replace(b"one\nTWO\n"))),
        "file_change_policy_denied"
    );
    assert_eq!(f.state("denied"), None);
    assert_eq!(f.get("src/a"), Some(b"one\ntwo\n".to_vec()));
    assert!(file_change_events(&f).is_empty());
    assert_eq!(
        file_change_diff(f.orch.database(), PROJECT, TASK, "denied"),
        Err(ProductDataError::NotFound)
    );

    set_override(&mut f, AutonomyScope::Project, Some("autonomous"));
    // A path-confined refusal emits nothing.
    assert_eq!(
        label(f.apply("escape", "../outside", FileEdit::Create(b"x"))),
        "file_change_path_denied"
    );
    assert_eq!(f.state("escape"), None);
    assert!(file_change_events(&f).is_empty());

    // A precondition refusal (create over an existing file with policy allow)
    // records no row and emits nothing.
    assert_eq!(
        label(f.apply("precondition", "src/a", FileEdit::Create(b"x"))),
        "file_change_precondition"
    );
    assert_eq!(f.state("precondition"), None);
    assert_eq!(f.get("src/a"), Some(b"one\ntwo\n".to_vec()));
    assert!(file_change_events(&f).is_empty());

    // An unwritten apply (read-only parent directory) records `reverted` and
    // emits no event.
    f.put("src/ro", b"one\n");
    let src = f.root.join("src");
    fs::set_permissions(&src, fs::Permissions::from_mode(0o500)).expect("mode");
    assert_eq!(
        label(f.apply("unwritten", "src/ro", FileEdit::Replace(b"TWO\n"))),
        "file_change_io"
    );
    fs::set_permissions(&src, fs::Permissions::from_mode(0o700)).expect("mode");
    assert_eq!(f.state("unwritten"), Some(FileChangeState::Reverted));
    assert!(file_change_events(&f).is_empty());
    assert_eq!(
        file_change_diff(f.orch.database(), PROJECT, TASK, "unwritten"),
        Err(ProductDataError::NotFound)
    );

    // An applied change emits once; reverting it emits no revert event and the
    // diff route answers 404 (no preview).
    f.apply("applied", "src/a", FileEdit::Replace(b"one\nTWO\n"))
        .expect("apply");
    assert_eq!(file_change_events(&f).len(), 1);
    assert!(file_change_diff(f.orch.database(), PROJECT, TASK, "applied").is_ok());
    f.revert("applied").expect("revert");
    assert_eq!(file_change_events(&f).len(), 1);
    assert_eq!(
        file_change_diff(f.orch.database(), PROJECT, TASK, "applied"),
        Err(ProductDataError::NotFound)
    );
}

#[test]
fn steering_invalidation_refuses_file_changes_without_side_effects() {
    let mut f = Fixture::new();
    f.apply("control", "a", FileEdit::Create(b"one"))
        .expect("control apply");
    let version = f
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task")
        .version;
    f.orch
        .steer(
            PROJECT,
            TASK,
            version,
            &SteerUpdate {
                from_step: 1,
                invalidated_steps: vec![2],
                invalidated_approvals: Vec::new(),
                note: None,
            },
            None,
            &f.clock,
            &Redactor::empty(),
        )
        .expect("steer");
    let version = f
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task")
        .version;
    let steered = FileChangeScope {
        expected_version: version,
        steps: &[1, 2],
        ..f.scope()
    };
    let redactor = Redactor::empty();
    // New apply, preview and revert whose steps include the invalidated step
    // refuse with the fixed label and leave the file, rows and events untouched.
    assert_eq!(
        label(f.orch.apply_file_change(
            &f.root,
            &steered,
            "steered",
            "src/new",
            FileEdit::Create(b"x"),
            &f.clock,
            &redactor,
        )),
        "steering_invalidated"
    );
    assert_eq!(f.get("src/new"), None);
    assert!(
        f.orch
            .database()
            .file_change(PROJECT, TASK, "steered")
            .expect("lookup")
            .is_none()
    );
    assert_eq!(
        label(f.orch.preview_file_change(
            &f.root,
            &steered,
            "steered-preview",
            "src/new",
            FileEdit::Create(b"x"),
            &f.clock,
            &redactor,
        )),
        "steering_invalidated"
    );
    assert_eq!(
        label(
            f.orch
                .revert_file_change(&f.root, &steered, "control", &f.clock,)
        ),
        "steering_invalidated"
    );
    assert_eq!(f.get("a"), Some(b"one".to_vec()));
    assert_eq!(f.state("control"), Some(FileChangeState::Applied));

    // An empty step binding fails closed, and lease/stop checks still precede
    // steering with their own labels.
    let empty_steps = FileChangeScope {
        expected_version: version,
        steps: &[],
        ..f.scope()
    };
    assert_eq!(
        label(f.orch.apply_file_change(
            &f.root,
            &empty_steps,
            "invalid",
            "src/new",
            FileEdit::Create(b"x"),
            &f.clock,
            &redactor,
        )),
        "task_dispatch_invalid"
    );
    let stale_lease = FileChangeScope {
        expected_version: version,
        steps: &[1, 2],
        proof: None,
        ..f.scope()
    };
    assert_eq!(
        label(f.orch.apply_file_change(
            &f.root,
            &stale_lease,
            "stale",
            "src/new",
            FileEdit::Create(b"x"),
            &f.clock,
            &redactor,
        )),
        "stale_lease"
    );

    // An unaffected step still writes (targeted steering semantics).
    let unaffected = FileChangeScope {
        expected_version: version,
        steps: &[1],
        ..f.scope()
    };
    f.orch
        .apply_file_change(
            &f.root,
            &unaffected,
            "ok",
            "src/ok",
            FileEdit::Create(b"y"),
            &f.clock,
            &redactor,
        )
        .expect("unaffected step applies");

    f.orch
        .activate_emergency_stop("owner", None, &f.clock)
        .expect("stop");
    assert_eq!(
        label(f.orch.apply_file_change(
            &f.root,
            &unaffected,
            "stopped",
            "src/stopped",
            FileEdit::Create(b"z"),
            &f.clock,
            &redactor,
        )),
        "emergency_stop_active"
    );
}
