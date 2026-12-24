//! WP10 fixture-backed bounded retention/deletion CLI command
//! (`synapbench telemetry-prune`, telemetry contract 2). Dry-run by default;
//! only `--confirm` deletes at most `MAX_TELEMETRY_PRUNE_ROWS` older events of
//! the named task through the existing task-scoped event retention floor. No
//! schedule, background job or audit row is created.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use synapbench_core::telemetry::{
    MAX_TELEMETRY_CORRELATION_CHARS, MAX_TELEMETRY_PRUNE_ROWS, TelemetryPruneReport,
    valid_telemetry_token,
};
use synapbench_storage::{Database, StorageError};

pub const EXIT_FAILURE: u8 = 1;

#[derive(Debug, Args)]
pub struct TelemetryPruneArgs {
    /// Existing SQLite database (read-only for a dry-run; written only with `--confirm`).
    #[arg(long)]
    pub db: PathBuf,
    /// Project that owns the task.
    #[arg(long)]
    pub project: String,
    /// Task id to prune (required by telemetry contract 2).
    #[arg(long)]
    pub task: Option<String>,
    /// Explicit positive Unix-second bound; events created before it are eligible.
    #[arg(long)]
    pub before: i64,
    /// Perform the bounded deletion instead of the default dry-run.
    #[arg(long)]
    pub confirm: bool,
    /// Print the compact versioned JSON prune report instead of human text.
    #[arg(long)]
    pub json: bool,
}

fn fail(label: &str) -> ExitCode {
    eprintln!("error: {label}");
    ExitCode::from(EXIT_FAILURE)
}

fn storage_label(error: &StorageError) -> &'static str {
    match error {
        StorageError::Quota(label) => label,
        StorageError::TaskNotFound { .. } => "task_not_found",
        StorageError::ProjectMismatch { .. } => "project_mismatch",
        StorageError::Sqlite(sqlite) => {
            if matches!(
                sqlite.sqlite_error_code(),
                Some(rusqlite::ErrorCode::NotADatabase)
            ) {
                "telemetry_database"
            } else {
                "telemetry_payload"
            }
        }
        _ => "telemetry_payload",
    }
}

fn open_existing(path: &PathBuf, writable: bool) -> Result<Database, &'static str> {
    if !path.is_file() {
        return Err("telemetry_database");
    }
    if writable {
        Database::open(path).map_err(|_| "telemetry_database")
    } else {
        Database::open_read_only(path).map_err(|_| "telemetry_database")
    }
}

fn opt_u64(value: Option<u64>) -> String {
    match value {
        Some(number) => number.to_string(),
        None => "unknown".to_string(),
    }
}

fn render_prune_report(report: &TelemetryPruneReport) -> String {
    let mut out = String::new();
    out.push_str("synapbench telemetry prune (telemetry contract ");
    out.push_str(&report.contract_version.to_string());
    out.push_str(")\n");
    out.push_str(&format!("project: {}\n", report.project_id));
    out.push_str(&format!("task: {}\n", report.task_id));
    out.push_str(&format!(
        "before_unix_seconds: {}\n",
        report.before_unix_seconds
    ));
    out.push_str(&format!("max_rows: {}\n", report.max_rows));
    out.push_str(&format!(
        "mode: {}\n",
        if report.dry_run {
            "dry_run"
        } else {
            "confirmed"
        }
    ));
    out.push_str(&format!("eligible_events: {}\n", report.eligible_events));
    out.push_str(&format!("pruned_events: {}\n", report.pruned_events));
    out.push_str(&format!(
        "eligible_cost_evidence: {}\n",
        report.eligible_cost_evidence
    ));
    out.push_str(&format!("cutoff_seq: {}\n", opt_u64(report.cutoff_seq)));
    out.push_str(&format!(
        "retention_floor_min_seq: {}\n",
        opt_u64(report.retention_floor_min_seq)
    ));
    out
}

pub fn telemetry_prune_command(args: &TelemetryPruneArgs) -> ExitCode {
    let task = match &args.task {
        Some(task) => task.as_str(),
        None => return fail("telemetry_identity"),
    };
    if !valid_telemetry_token(&args.project, MAX_TELEMETRY_CORRELATION_CHARS)
        || !valid_telemetry_token(task, MAX_TELEMETRY_CORRELATION_CHARS)
    {
        return fail("telemetry_identity");
    }
    if args.before <= 0 {
        return fail("telemetry_prune_refused");
    }
    let mut db = match open_existing(&args.db, args.confirm) {
        Ok(db) => db,
        Err(label) => return fail(label),
    };
    if let Err(error) = db.require_telemetry_schema() {
        return fail(storage_label(&error));
    }
    match db.prune_task_telemetry_events(
        &args.project,
        task,
        args.before,
        MAX_TELEMETRY_PRUNE_ROWS,
        args.confirm,
    ) {
        Ok(report) => {
            if args.json {
                match serde_json::to_string(&report) {
                    Ok(text) => println!("{text}"),
                    Err(_) => return fail("telemetry_payload"),
                }
            } else {
                print!("{}", render_prune_report(&report));
            }
            ExitCode::SUCCESS
        }
        Err(error) => fail(storage_label(&error)),
    }
}
