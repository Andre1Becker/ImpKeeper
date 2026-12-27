//! Headless `fork-task`: fork a task from a recorded checkpoint (ADR 0179).

use std::path::PathBuf;

use clap::Args;
use impkeeper_core::clock::SystemClock;
use impkeeper_core::ids::SystemRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_orchestrator::{ForkRequest, Orchestrator, TaskFork, TaskRevalidation};

#[derive(Debug, Args)]
pub struct ForkTaskArgs {
    /// SQLite database path (opened and migrated).
    #[arg(long)]
    db: PathBuf,
    /// Project that owns the origin task.
    #[arg(long)]
    project: String,
    /// Origin task id.
    #[arg(long)]
    origin: String,
    /// Recorded checkpoint version of the origin task.
    #[arg(long)]
    checkpoint: u32,
    /// Id of the new task.
    #[arg(long)]
    task: String,
    /// Relative reference of the new task's own worktree.
    #[arg(long)]
    worktree: String,
}

pub fn run(args: &ForkTaskArgs) -> Result<TaskFork, Box<dyn std::error::Error>> {
    if !args.db.is_file() {
        return Err("fork-task: database not found".into());
    }
    let clock = SystemClock;
    let mut orch = Orchestrator::open(&args.db, &clock, &mut SystemRandom)?;
    let request = ForkRequest {
        project_id: &args.project,
        origin_task_id: &args.origin,
        checkpoint_version: args.checkpoint,
        new_task_id: &args.task,
        worktree_ref: &args.worktree,
    };
    Ok(orch.fork_task(
        &request,
        &TaskRevalidation::all_clear(),
        None,
        &clock,
        &Redactor::empty(),
    )?)
}
