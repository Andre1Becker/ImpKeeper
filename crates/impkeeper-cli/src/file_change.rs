//! Headless `file-change`: the production caller for the Q275 reversible
//! worktree file operations (ADR 0182, ADR 0183).
//!
//! The trusted host supplies the task scope and the lease proof it holds while
//! the task is active. Preview runs the same checks read-only; apply and revert
//! print fixed-key JSON without ever printing preimage bytes.

use std::io::Read;
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand, ValueEnum};
use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_core::ids::SystemRandom;
use impkeeper_core::redaction::{PayloadRedactor, Redactor};
use impkeeper_orchestrator::{
    FileChange, FileChangeKind, FileChangePreview, FileChangeScope, FileChangeState, FileEdit,
    LeaseProof, MAX_FILE_CHANGE_BYTES, Orchestrator, OrchestratorError,
};
use serde_json::{Value, json};

type Failure = Box<dyn std::error::Error>;

#[derive(Debug, Args)]
pub struct FileChangeArgs {
    #[command(subcommand)]
    command: FileChangeCommand,
}

#[derive(Debug, Subcommand)]
enum FileChangeCommand {
    /// Show what an apply would change without writing a file or any record.
    Preview(EditArgs),
    /// Apply one reversible file change and record its inverse.
    Apply(EditArgs),
    /// Restore the recorded preimage of one change.
    Revert(RevertArgs),
}

#[derive(Debug, Args)]
struct ScopeArgs {
    /// SQLite database path (opened and migrated).
    #[arg(long)]
    db: PathBuf,
    /// Project that owns the task.
    #[arg(long)]
    project: String,
    /// Task that owns the change.
    #[arg(long)]
    task: String,
    /// Worktree root supplied by the host.
    #[arg(long)]
    root: PathBuf,
    /// Expected current task version.
    #[arg(long)]
    task_version: u32,
    /// Lease owner held by the host while the task is active.
    #[arg(long)]
    owner: Option<String>,
    /// Lease epoch held by the host while the task is active.
    #[arg(long)]
    lease_epoch: Option<u32>,
    /// Comma-separated checkpoint steps the change depends on (steering that
    /// invalidates one refuses the change).
    #[arg(long)]
    steps: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Operation {
    Create,
    Replace,
    Delete,
}

#[derive(Debug, Args)]
struct EditArgs {
    #[command(flatten)]
    scope: ScopeArgs,
    /// Change id of the recorded change.
    #[arg(long)]
    change_id: String,
    /// Relative path below the worktree root.
    #[arg(long)]
    path: String,
    /// Operation: create, replace or delete.
    #[arg(long, value_enum)]
    operation: Operation,
    /// New file contents as text (create or replace).
    #[arg(long, conflicts_with = "content_file", allow_hyphen_values = true)]
    content: Option<String>,
    /// File holding the new contents (create or replace; bounded to 1 MiB).
    #[arg(long)]
    content_file: Option<PathBuf>,
}

#[derive(Debug, Args)]
struct RevertArgs {
    #[command(flatten)]
    scope: ScopeArgs,
    /// Change id of the recorded change.
    #[arg(long)]
    change_id: String,
}

fn refused(error: OrchestratorError) -> Failure {
    format!("file-change refused: {}", error.label()).into()
}

fn open(db: &Path, clock: &dyn Clock) -> Result<Orchestrator, Failure> {
    if !db.is_file() {
        return Err("file-change: database not found".into());
    }
    Ok(Orchestrator::open(db, clock, &mut SystemRandom)?)
}

fn parse_steps(text: &str) -> Result<Vec<i64>, Failure> {
    let invalid = || -> Failure {
        "file-change: --steps must be comma-separated non-negative integers".into()
    };
    let mut steps = Vec::new();
    for part in text.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            return Err(invalid());
        }
        let step = trimmed.parse::<i64>().map_err(|_| invalid())?;
        if step < 0 {
            return Err(invalid());
        }
        if steps.contains(&step) {
            return Err("file-change: --steps must not repeat a step".into());
        }
        steps.push(step);
    }
    Ok(steps)
}

fn scope<'a>(args: &'a ScopeArgs, steps: &'a [i64]) -> Result<FileChangeScope<'a>, Failure> {
    let proof = match (args.owner.as_deref(), args.lease_epoch) {
        (Some(owner), Some(lease_epoch)) => Some(LeaseProof { owner, lease_epoch }),
        (None, None) => None,
        _ => return Err("file-change: --owner and --lease-epoch must be given together".into()),
    };
    Ok(FileChangeScope {
        project_id: &args.project,
        task_id: &args.task,
        expected_version: args.task_version,
        proof,
        steps,
    })
}

fn load_content(args: &EditArgs) -> Result<Option<Vec<u8>>, Failure> {
    match args.operation {
        Operation::Delete => {
            if args.content.is_some() || args.content_file.is_some() {
                return Err("file-change: delete takes no --content or --content-file".into());
            }
            Ok(None)
        }
        Operation::Create | Operation::Replace => {
            let bytes = if let Some(path) = &args.content_file {
                let file = std::fs::File::open(path)
                    .map_err(|_| -> Failure { "file-change: content file unreadable".into() })?;
                let metadata = file
                    .metadata()
                    .map_err(|_| -> Failure { "file-change: content file unreadable".into() })?;
                if !metadata.is_file() {
                    return Err("file-change: content file is not a regular file".into());
                }
                if metadata.len() > MAX_FILE_CHANGE_BYTES as u64 {
                    return Err("file-change refused: file_change_too_large".into());
                }
                let mut bytes = Vec::new();
                file.take(MAX_FILE_CHANGE_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| -> Failure { "file-change: content file unreadable".into() })?;
                bytes
            } else if let Some(text) = &args.content {
                text.as_bytes().to_vec()
            } else {
                return Err(
                    "file-change: create and replace need --content or --content-file".into(),
                );
            };
            if bytes.len() > MAX_FILE_CHANGE_BYTES {
                return Err("file-change refused: file_change_too_large".into());
            }
            Ok(Some(bytes))
        }
    }
}

fn edit<'a>(operation: Operation, content: Option<&'a [u8]>) -> FileEdit<'a> {
    match operation {
        Operation::Create => FileEdit::Create(content.unwrap_or_default()),
        Operation::Replace => FileEdit::Replace(content.unwrap_or_default()),
        Operation::Delete => FileEdit::Delete,
    }
}

fn kind_str(kind: FileChangeKind) -> &'static str {
    match kind {
        FileChangeKind::Create => "create",
        FileChangeKind::Replace => "replace",
        FileChangeKind::Delete => "delete",
    }
}

fn state_str(state: FileChangeState) -> &'static str {
    match state {
        FileChangeState::Intent => "intent",
        FileChangeState::Applied => "applied",
        FileChangeState::Reverting => "reverting",
        FileChangeState::Reverted => "reverted",
    }
}

fn preview_json(preview: &FileChangePreview) -> Value {
    json!({
        "change_id": preview.change_id.as_str(),
        "root": preview.root.as_str(),
        "rel_path": preview.rel_path.as_str(),
        "kind": kind_str(preview.kind),
        "pre_digest": preview.pre_digest.as_deref(),
        "pre_mode": preview.pre_mode,
        "post_digest": preview.post_digest.as_deref(),
        "would_write": preview.would_write,
        "impact_wait": preview.impact_wait,
    })
}

fn change_json(change: &FileChange) -> Value {
    json!({
        "change_id": change.change_id.as_str(),
        "project_id": change.project_id.as_str(),
        "task_id": change.task_id.as_str(),
        "root": change.root.as_str(),
        "rel_path": change.rel_path.as_str(),
        "kind": kind_str(change.kind),
        "state": state_str(change.state),
        "pre_digest": change.pre_digest.as_deref(),
        "pre_mode": change.pre_mode,
        "post_digest": change.post_digest.as_deref(),
        "preimage_present": change.preimage.is_some(),
    })
}

fn preview_on(
    orch: &Orchestrator,
    args: &EditArgs,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> Result<Value, Failure> {
    let steps = parse_steps(&args.scope.steps)?;
    let scope = scope(&args.scope, &steps)?;
    let bytes = load_content(args)?;
    let edit = edit(args.operation, bytes.as_deref());
    let preview = orch
        .preview_file_change(
            &args.scope.root,
            &scope,
            &args.change_id,
            &args.path,
            edit,
            clock,
            redactor,
        )
        .map_err(refused)?;
    Ok(preview_json(&preview))
}

fn apply_on(
    orch: &mut Orchestrator,
    args: &EditArgs,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> Result<Value, Failure> {
    let steps = parse_steps(&args.scope.steps)?;
    let scope = scope(&args.scope, &steps)?;
    let bytes = load_content(args)?;
    let edit = edit(args.operation, bytes.as_deref());
    let change = orch
        .apply_file_change(
            &args.scope.root,
            &scope,
            &args.change_id,
            &args.path,
            edit,
            clock,
            redactor,
        )
        .map_err(refused)?;
    Ok(change_json(&change))
}

fn revert_on(
    orch: &mut Orchestrator,
    args: &RevertArgs,
    clock: &dyn Clock,
) -> Result<Value, Failure> {
    let steps = parse_steps(&args.scope.steps)?;
    let scope = scope(&args.scope, &steps)?;
    let change = orch
        .revert_file_change(&args.scope.root, &scope, &args.change_id, clock)
        .map_err(refused)?;
    Ok(change_json(&change))
}

pub fn run(args: &FileChangeArgs) -> Result<Value, Failure> {
    let clock = SystemClock;
    match &args.command {
        FileChangeCommand::Preview(edit) => {
            let orch = open(&edit.scope.db, &clock)?;
            preview_on(&orch, edit, &clock, &Redactor::empty())
        }
        FileChangeCommand::Apply(edit) => {
            let mut orch = open(&edit.scope.db, &clock)?;
            apply_on(&mut orch, edit, &clock, &Redactor::empty())
        }
        FileChangeCommand::Revert(revert) => {
            let mut orch = open(&revert.scope.db, &clock)?;
            revert_on(&mut orch, revert, &clock)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use impkeeper_core::clock::FixedClock;
    use impkeeper_core::ids::DeterministicRandom;
    use impkeeper_core::impact::ImpactBudget;
    use impkeeper_security::policy::{PolicyEngine, ProjectPolicy};
    use std::fs;

    fn setup() -> (
        tempfile::TempDir,
        Orchestrator,
        FixedClock,
        ScopeArgs,
        PathBuf,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("state.sqlite");
        let root = dir.path().join("worktree");
        fs::create_dir(&root).expect("root");
        fs::write(root.join("a.txt"), b"one").expect("seed file");
        let clock = FixedClock::new(100);
        let mut orch = Orchestrator::open(&db, &clock, &mut DeterministicRandom::new(7))
            .expect("open orchestrator");
        for step in impkeeper_storage::setup::SETUP_STEPS {
            orch.database_mut()
                .complete_setup_step(step, &serde_json::json!({}), 100)
                .expect("fixture setup step");
        }
        orch.database_mut()
            .activate_setup(100)
            .expect("fixture setup activation");
        let redactor = Redactor::empty();
        orch.database_mut()
            .create_task("project-a", "task-a", &clock, &redactor)
            .expect("task");
        let claimed = orch
            .database_mut()
            .claim_next_task("project-a", "worker", 600, &clock, &redactor)
            .expect("claim")
            .expect("queued");
        let scope = ScopeArgs {
            db,
            project: "project-a".into(),
            task: "task-a".into(),
            root: root.clone(),
            task_version: claimed.task.version,
            owner: Some("worker".into()),
            lease_epoch: Some(claimed.lease.lease_epoch),
            steps: "1".into(),
        };
        (dir, orch, clock, scope, root)
    }

    fn edit_args(scope: ScopeArgs) -> EditArgs {
        EditArgs {
            scope,
            change_id: "c1".into(),
            path: "a.txt".into(),
            operation: Operation::Replace,
            content: Some("two".into()),
            content_file: None,
        }
    }

    fn set_budget(orch: &mut Orchestrator) {
        let mut engine = PolicyEngine::new();
        engine.set_project_policy(
            "project-a",
            ProjectPolicy {
                denied_operations: Vec::new(),
                preauthorized_r3_operations: Vec::new(),
                impact_budget: Some(ImpactBudget {
                    max_changed_files: 0,
                    max_external_effects: 0,
                    max_distinct_targets: 0,
                }),
            },
        );
        orch.set_host_policy(engine);
    }

    #[test]
    fn steps_parser_rejects_empty_negative_duplicate_and_malformed() {
        assert_eq!(parse_steps("0, 1,2").expect("valid steps"), vec![0, 1, 2]);
        for text in [
            "", " ", "1,", ",1", "1,,2", "-1", "1,-2", "x", "1,1", "1, 1",
        ] {
            assert!(parse_steps(text).is_err(), "{text:?} must be refused");
        }
    }

    #[test]
    fn budget_refusal_and_preview_go_through_the_caller_without_writes() {
        let (_dir, mut orch, clock, scope_args, root) = setup();
        set_budget(&mut orch);
        let args = edit_args(scope_args);
        let db = args.scope.db.clone();
        let before_bytes = fs::read(root.join("a.txt")).expect("read");
        let before_task = orch
            .database()
            .get_task("project-a", "task-a")
            .expect("task");
        let events_before: i64 = rusqlite::Connection::open(&db)
            .expect("raw db")
            .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
            .expect("events");

        let preview = preview_on(&orch, &args, &clock, &Redactor::empty()).expect("preview");
        assert_eq!(preview["would_write"], true);
        assert_eq!(preview["impact_wait"], true);
        assert_eq!(fs::read(root.join("a.txt")).expect("read"), before_bytes);
        let task = orch
            .database()
            .get_task("project-a", "task-a")
            .expect("task");
        assert_eq!(task.status.as_str(), before_task.status.as_str());
        assert_eq!(task.version, before_task.version);
        {
            let conn = rusqlite::Connection::open(&db).expect("raw db");
            for table in [
                "task_file_changes",
                "task_impact_ledger",
                "task_impact_actions",
                "journal",
            ] {
                let count: i64 = conn
                    .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                        row.get(0)
                    })
                    .expect("count");
                assert_eq!(count, 0, "{table} must stay empty");
            }
            let events: i64 = conn
                .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
                .expect("events");
            assert_eq!(events, events_before, "preview adds no event");
        }

        let refused = apply_on(&mut orch, &args, &clock, &Redactor::empty())
            .expect_err("over budget must refuse");
        assert!(
            refused.to_string().contains("file_change_impact_wait"),
            "{refused}"
        );
        assert_eq!(fs::read(root.join("a.txt")).expect("read"), before_bytes);
        let task = orch
            .database()
            .get_task("project-a", "task-a")
            .expect("task");
        assert_eq!(task.status.as_str(), "waiting");
        assert_eq!(task.wait_reason.as_deref(), Some("budget"));
        let conn = rusqlite::Connection::open(&db).expect("raw db");
        let changes: i64 = conn
            .query_row("SELECT COUNT(*) FROM task_file_changes", [], |row| {
                row.get(0)
            })
            .expect("count");
        assert_eq!(changes, 0);
    }

    #[test]
    fn host_policy_denial_through_the_caller_keeps_the_fixed_label() {
        let (_dir, mut orch, clock, scope_args, root) = setup();
        let mut engine = PolicyEngine::new();
        engine.set_project_policy(
            "project-a",
            ProjectPolicy {
                denied_operations: vec!["file_change".into()],
                preauthorized_r3_operations: Vec::new(),
                impact_budget: None,
            },
        );
        orch.set_host_policy(engine);
        let args = edit_args(scope_args);
        let refused = apply_on(&mut orch, &args, &clock, &Redactor::empty())
            .expect_err("denied operation must refuse");
        assert!(
            refused.to_string().contains("file_change_policy_denied"),
            "{refused}"
        );
        let preview = preview_on(&orch, &args, &clock, &Redactor::empty())
            .expect_err("denied operation must refuse preview");
        assert!(
            preview.to_string().contains("file_change_policy_denied"),
            "{preview}"
        );
        assert_eq!(fs::read(root.join("a.txt")).expect("read"), b"one");
        let conn = rusqlite::Connection::open(root.parent().expect("dir").join("state.sqlite"))
            .expect("raw db");
        let changes: i64 = conn
            .query_row("SELECT COUNT(*) FROM task_file_changes", [], |row| {
                row.get(0)
            })
            .expect("count");
        assert_eq!(changes, 0);
    }
}
