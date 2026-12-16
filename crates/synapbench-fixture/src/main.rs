use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use serde_json::json;
use synapbench_core::clock::FixedClock;
use synapbench_core::event::{EventType, NewEvent};
use synapbench_core::ids::DeterministicRandom;
use synapbench_core::redaction::Redactor;
use synapbench_core::task::TaskStatus;
use synapbench_storage::{
    Database, EffectReceiver, NewEffect, ReadBackMode, ReplayOutcome, SqliteEffectReceiver,
    Transition,
};

const FIXED_NOW: i64 = 1_767_225_600;

#[derive(Debug, Parser)]
#[command(
    name = "synapbench-fixture",
    about = "Synthetic fixtures for SynapBench"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Migrate, append events, checkpoint and replay a deterministic fixture.
    Demo {
        #[arg(long)]
        db: PathBuf,
    },
    /// Apply a synthetic remote effect and exit before local confirmation.
    CrashAfterEffect {
        #[arg(long)]
        db: PathBuf,
        #[arg(long)]
        receiver_db: PathBuf,
        #[arg(long, default_value = "project-a")]
        project: String,
        #[arg(long, default_value = "task-1")]
        task: String,
    },
    /// Run recovery for a task against a persistent fixture receiver.
    Recover {
        #[arg(long)]
        db: PathBuf,
        #[arg(long)]
        receiver_db: PathBuf,
        #[arg(long, default_value = "project-a")]
        project: String,
        #[arg(long, default_value = "task-1")]
        task: String,
        #[arg(long, default_value = "authoritative")]
        readback: String,
    },
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    match cli.command {
        Command::Demo { db } => demo(&db)?,
        Command::CrashAfterEffect {
            db,
            receiver_db,
            project,
            task,
        } => crash_after_effect(&db, &receiver_db, &project, &task)?,
        Command::Recover {
            db,
            receiver_db,
            project,
            task,
            readback,
        } => recover(&db, &receiver_db, &project, &task, &readback)?,
    }
    Ok(())
}

fn demo(db_path: &PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let clock = FixedClock::new(FIXED_NOW);
    let mut random = DeterministicRandom::new(7);
    let redactor = Redactor::empty();
    let mut db = Database::open_migrated(db_path, &clock, &mut random)?;
    let created = db.create_task("project-a", "task-1", &clock, &redactor)?;
    let transitioned = db.transition_task(
        &Transition {
            project_id: "project-a",
            task_id: "task-1",
            expected_version: 1,
            new_status: TaskStatus::Running,
            wait_reason: None,
            step: Some(1),
            events: vec![NewEvent::new(
                EventType::TaskStatusChanged,
                json!({"from": "queued", "to": "running"}),
            )],
        },
        &clock,
        &redactor,
    )?;
    let (checkpoint, _) = db.save_checkpoint(
        "project-a",
        "task-1",
        1,
        &json!({"progress": "evidence-recorded"}),
        &clock,
        &redactor,
    )?;
    let completed = db.transition_task(
        &Transition {
            project_id: "project-a",
            task_id: "task-1",
            expected_version: 3,
            new_status: TaskStatus::Completed,
            wait_reason: None,
            step: Some(2),
            events: vec![NewEvent::new(
                EventType::TaskStatusChanged,
                json!({"from": "running", "to": "completed"}),
            )],
        },
        &clock,
        &redactor,
    )?;

    let first_page = match db.replay("project-a", "task-1", None)? {
        ReplayOutcome::Events(page) => page,
        ReplayOutcome::ResyncRequired { .. } => return Err("unexpected resync".into()),
    };
    let cursor = first_page
        .next_cursor
        .clone()
        .ok_or("missing replay cursor")?;
    let second_page = match db.replay("project-a", "task-1", Some(&cursor))? {
        ReplayOutcome::Events(page) => page,
        ReplayOutcome::ResyncRequired { .. } => return Err("unexpected resync".into()),
    };

    let word = serde_json::to_string(&created.payload)?;
    let found = db.search_events("project-a", "project-a")?;
    println!(
        "{}",
        serde_json::to_string(&json!({
            "result": "ok",
            "events": first_page.events.len(),
            "replay_after_cursor": second_page.events.len(),
            "checkpoint_event_seq": checkpoint.event_seq,
            "transition_seq": transitioned[0].seq,
            "completed_seq": completed[0].seq,
            "fts_hits": found.len(),
            "created_payload_bytes": word.len(),
            "task": db.get_task("project-a", "task-1")?.status.as_str()
        }))?
    );
    Ok(())
}

fn crash_after_effect(
    db_path: &PathBuf,
    receiver_db: &PathBuf,
    project: &str,
    task: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let clock = FixedClock::new(FIXED_NOW);
    let mut random = DeterministicRandom::new(11);
    let redactor = Redactor::empty();
    let mut db = Database::open_migrated(db_path, &clock, &mut random)?;
    db.create_task(project, task, &clock, &redactor)?;
    let payload = json!({"action": "write", "target": "fixture-file"});
    db.prepare_effect(
        &NewEffect {
            project_id: project,
            task_id: task,
            idem_key: "idem-1",
            effect_id: "effect-1",
            payload: &payload,
        },
        &clock,
        &redactor,
    )?;
    db.mark_dispatched("idem-1", &clock, &redactor)?;
    let mut receiver = SqliteEffectReceiver::open(receiver_db, ReadBackMode::Authoritative)?;
    let payload_json = serde_json::to_string(&payload)?;
    receiver.dispatch("idem-1", "effect-1", &payload_json)?;
    // Simulated process interruption after the remote effect succeeded but
    // before local confirmation was committed.
    std::process::exit(86);
}

fn recover(
    db_path: &PathBuf,
    receiver_db: &PathBuf,
    project: &str,
    task: &str,
    readback: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let clock = FixedClock::new(FIXED_NOW);
    let mut random = DeterministicRandom::new(11);
    let redactor = Redactor::empty();
    let mut db = Database::open_migrated(db_path, &clock, &mut random)?;
    let mode = match readback {
        "authoritative" => ReadBackMode::Authoritative,
        "withheld" => ReadBackMode::Withheld,
        "ambiguous" => ReadBackMode::Ambiguous,
        other => return Err(format!("unknown readback mode: {other}").into()),
    };
    let mut receiver = SqliteEffectReceiver::open(receiver_db, mode)?;
    let outcomes = db.recover_task(project, task, &mut receiver, &clock, &redactor)?;
    println!(
        "{}",
        serde_json::to_string(&json!({
            "outcomes": outcomes,
            "applied_count": receiver.applied_count("idem-1")?,
            "total_effects": receiver.total_effects()?,
            "journal_state": db.get_journal("idem-1")?.state,
            "task_status": db.get_task(project, task)?.status
        }))?
    );
    Ok(())
}
