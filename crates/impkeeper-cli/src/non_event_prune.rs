//! WP10 fixture-backed bounded non-event retention/deletion CLI command
//! (`impkeeper telemetry-prune-non-event`, telemetry contract 9). Dry-run by
//! default; only `--confirm` deletes at most `MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS`
//! rows of the named task across the ten non-event telemetry tables and
//! appends exactly one metadata-only `telemetry_prune` audit row first (the
//! existing event-prune action, distinguished by its `eligible_rows`/`tables`
//! detail keys; no new `AuditAction` variant, so the security-view contract's
//! fixed action vocabulary stays unchanged). The bound comes from an explicit
//! `--before` or from the project's stored retention policy (`--policy`).
//! Nothing runs on a schedule, timer or in the background.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_core::telemetry::{
    MAX_TELEMETRY_CORRELATION_CHARS, MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
    TelemetryNonEventPruneReport, valid_telemetry_token,
};
use impkeeper_security::audit::{AuditAction, AuditInput};
use impkeeper_storage::Database;
use serde_json::{Map, Value, json};

use crate::telemetry_policy::{append_audit_row, storage_label};
use crate::telemetry_prune::resolve_policy_bound;

pub const EXIT_FAILURE: u8 = 1;

#[derive(Debug, Args)]
pub struct NonEventPruneArgs {
    /// Existing SQLite database (read-only for a dry-run; written only with `--confirm`).
    #[arg(long)]
    pub db: PathBuf,
    /// Project that owns the task.
    #[arg(long)]
    pub project: String,
    /// Task id to prune (required by telemetry contract 9).
    #[arg(long)]
    pub task: Option<String>,
    /// Explicit positive Unix-second bound; non-event rows before it are eligible.
    #[arg(
        long,
        allow_hyphen_values = true,
        conflicts_with = "policy",
        required_unless_present = "policy"
    )]
    pub before: Option<i64>,
    /// Resolve the bound from the project's stored retention policy (`now - max_event_age_seconds`).
    #[arg(long, conflicts_with = "before", required_unless_present = "before")]
    pub policy: bool,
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

fn tables_detail(report: &TelemetryNonEventPruneReport) -> Value {
    let mut tables = Map::new();
    for row in &report.tables {
        tables.insert(row.table.clone(), json!(row.eligible));
    }
    Value::Object(tables)
}

fn render_report(report: &TelemetryNonEventPruneReport) -> String {
    let mut out = String::new();
    out.push_str("impkeeper telemetry non-event prune (telemetry contract ");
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
    out.push_str(&format!("eligible_rows: {}\n", report.eligible_rows));
    out.push_str(&format!("pruned_rows: {}\n", report.pruned_rows));
    for row in &report.tables {
        out.push_str(&format!(
            "table {} eligible={} pruned={}\n",
            row.table, row.eligible, row.pruned
        ));
    }
    out
}

fn print_report(report: &TelemetryNonEventPruneReport, json_output: bool) -> ExitCode {
    if json_output {
        match serde_json::to_string(report) {
            Ok(text) => println!("{text}"),
            Err(_) => return fail("telemetry_payload"),
        }
    } else {
        print!("{}", render_report(report));
    }
    ExitCode::SUCCESS
}

pub fn non_event_prune_command(args: &NonEventPruneArgs) -> ExitCode {
    let task = match &args.task {
        Some(task) => task.as_str(),
        None => return fail("telemetry_identity"),
    };
    if !valid_telemetry_token(&args.project, MAX_TELEMETRY_CORRELATION_CHARS)
        || !valid_telemetry_token(task, MAX_TELEMETRY_CORRELATION_CHARS)
    {
        return fail("telemetry_identity");
    }
    if let Some(before) = args.before
        && before <= 0
    {
        return fail("telemetry_prune_refused");
    }
    let mut db = match open_existing(&args.db, false) {
        Ok(db) => db,
        Err(label) => return fail(label),
    };
    if let Err(error) = db.require_telemetry_schema() {
        return fail(storage_label(&error));
    }
    let bound = match args.before {
        Some(before) => before,
        None => {
            let policy = match db.telemetry_retention_policy(&args.project) {
                Ok(Some(policy)) => policy,
                Ok(None) => return fail("telemetry_policy_missing"),
                Err(error) => return fail(storage_label(&error)),
            };
            let now = SystemClock.now_unix_seconds();
            match resolve_policy_bound(now, policy.max_event_age_seconds) {
                Ok(bound) => bound,
                Err(label) => return fail(label),
            }
        }
    };
    if !args.confirm {
        return match db.prune_task_non_event_telemetry(
            &args.project,
            task,
            bound,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
            false,
        ) {
            Ok(report) => print_report(&report, args.json),
            Err(error) => fail(storage_label(&error)),
        };
    }
    // Confirmed deletion is audit-first: compute the bounded plan on the
    // read-only connection, append and verify the metadata-only
    // `telemetry_prune` audit row (non-event prune detail), open the database
    // read-write only after the earlier guards passed, then delete.
    let plan = match db.prune_task_non_event_telemetry(
        &args.project,
        task,
        bound,
        MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
        false,
    ) {
        Ok(report) => report,
        Err(error) => return fail(storage_label(&error)),
    };
    drop(db);
    let audit = AuditInput {
        project_id: Some(args.project.clone()),
        actor: "operator".to_string(),
        action: AuditAction::TelemetryPrune,
        target: task.to_string(),
        outcome: "confirmed".to_string(),
        detail: json!({
            "before_unix_seconds": bound,
            "eligible_rows": plan.eligible_rows,
            "tables": tables_detail(&plan),
        }),
    };
    if append_audit_row(&args.db, audit).is_err() {
        return fail("telemetry_audit");
    }
    let mut writable = match open_existing(&args.db, true) {
        Ok(db) => db,
        Err(label) => return fail(label),
    };
    if let Err(error) = writable.require_telemetry_schema() {
        return fail(storage_label(&error));
    }
    match writable.prune_task_non_event_telemetry(
        &args.project,
        task,
        bound,
        MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
        true,
    ) {
        Ok(report) => print_report(&report, args.json),
        Err(error) => fail(storage_label(&error)),
    }
}
