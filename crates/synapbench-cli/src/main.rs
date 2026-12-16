use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use serde_json::json;
use synapbench_core::clock::SystemClock;
use synapbench_core::ids::SystemRandom;
use synapbench_core::live::LiveCallPolicy;
use synapbench_storage::{Database, ReplayOutcome};

#[derive(Debug, Parser)]
#[command(name = "synapbench", version, about = "SynapBench foundation CLI")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Apply pending SQLite migrations to a database file.
    Migrate {
        #[arg(long)]
        db: PathBuf,
    },
    /// Replay redacted task events from a signed cursor.
    Replay {
        #[arg(long)]
        db: PathBuf,
        #[arg(long)]
        project: String,
        #[arg(long)]
        task: String,
        #[arg(long)]
        cursor: Option<String>,
    },
    /// Fail unless live provider calls are disabled in this environment.
    AssertLiveCallsDisabled,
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
        Command::Migrate { db } => {
            let clock = SystemClock;
            let mut database = Database::open(&db)?;
            let applied = database.migrate(&clock)?;
            let version = database.schema_version()?;
            println!(
                "{}",
                serde_json::to_string(&json!({
                    "applied": applied,
                    "schema_version": version
                }))?
            );
        }
        Command::Replay {
            db,
            project,
            task,
            cursor,
        } => {
            let clock = SystemClock;
            let mut random = SystemRandom;
            let database = Database::open_migrated(&db, &clock, &mut random)?;
            match database.replay(&project, &task, cursor.as_deref())? {
                ReplayOutcome::Events(page) => {
                    println!(
                        "{}",
                        serde_json::to_string(&json!({
                            "events": page.events,
                            "next_cursor": page.next_cursor
                        }))?
                    );
                }
                ReplayOutcome::ResyncRequired {
                    cursor_seq,
                    min_seq,
                } => {
                    println!(
                        "{}",
                        serde_json::to_string(&json!({
                            "resync_required": true,
                            "cursor_seq": cursor_seq,
                            "min_seq": min_seq
                        }))?
                    );
                }
            }
        }
        Command::AssertLiveCallsDisabled => {
            let policy = LiveCallPolicy::from_env();
            match policy.authorize() {
                Ok(_) => {
                    return Err(
                        "live provider calls are authorized in this environment; default CI must stay local"
                            .into(),
                    );
                }
                Err(reason) => {
                    println!("live calls disabled: {reason}");
                }
            }
        }
    }
    Ok(())
}
