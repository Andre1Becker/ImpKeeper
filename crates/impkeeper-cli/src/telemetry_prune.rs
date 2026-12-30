//! WP10 fixture-backed bounded retention/deletion CLI command
//! (`impkeeper telemetry-prune`, telemetry contract 9). Dry-run by default;
//! only `--confirm` deletes at most `MAX_TELEMETRY_PRUNE_ROWS` older events of
//! the named task through the existing task-scoped event retention floor and
//! appends exactly one metadata-only `telemetry_prune` audit row first. The
//! bound comes from an explicit `--before` or from the project's stored
//! retention policy (`--policy`). No schedule or background job exists.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_core::telemetry::{
    MAX_TELEMETRY_CORRELATION_CHARS, MAX_TELEMETRY_PRUNE_ROWS, TelemetryPruneReport,
    telemetry_retention_cutoff, valid_telemetry_token,
};
use impkeeper_security::audit::{AuditAction, AuditInput};
use impkeeper_storage::Database;
use serde_json::json;

use crate::telemetry_policy::{append_audit_row, storage_label};

pub const EXIT_FAILURE: u8 = 1;

#[derive(Debug, Args)]
pub struct TelemetryPruneArgs {
    /// Existing SQLite database (read-only for a dry-run; written only with `--confirm`).
    #[arg(long)]
    pub db: PathBuf,
    /// Project that owns the task.
    #[arg(long)]
    pub project: String,
    /// Task id to prune (required by telemetry contract 9).
    #[arg(long)]
    pub task: Option<String>,
    /// Explicit positive Unix-second bound; events created before it are eligible.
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

pub(crate) fn resolve_policy_bound(
    now_unix_seconds: i64,
    max_event_age_seconds: u64,
) -> Result<i64, &'static str> {
    telemetry_retention_cutoff(now_unix_seconds, max_event_age_seconds)
        .ok_or("telemetry_prune_refused")
}

fn opt_u64(value: Option<u64>) -> String {
    match value {
        Some(number) => number.to_string(),
        None => "unknown".to_string(),
    }
}

fn render_prune_report(report: &TelemetryPruneReport) -> String {
    let mut out = String::new();
    out.push_str("impkeeper telemetry prune (telemetry contract ");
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

fn print_report(report: &TelemetryPruneReport, json: bool) -> ExitCode {
    if json {
        match serde_json::to_string(report) {
            Ok(text) => println!("{text}"),
            Err(_) => return fail("telemetry_payload"),
        }
    } else {
        print!("{}", render_prune_report(report));
    }
    ExitCode::SUCCESS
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
        return match db.prune_task_telemetry_events(
            &args.project,
            task,
            bound,
            MAX_TELEMETRY_PRUNE_ROWS,
            false,
        ) {
            Ok(report) => print_report(&report, args.json),
            Err(error) => fail(storage_label(&error)),
        };
    }
    // Confirmed deletion is audit-first: compute the bounded plan on the
    // read-only connection, append and verify the metadata-only
    // `telemetry_prune` audit row, open the database read-write only after the
    // earlier guards passed, then delete.
    let plan = match db.prune_task_telemetry_events(
        &args.project,
        task,
        bound,
        MAX_TELEMETRY_PRUNE_ROWS,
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
            "eligible_events": plan.eligible_events,
            "eligible_cost_evidence": plan.eligible_cost_evidence,
            "cutoff_seq": plan.cutoff_seq,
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
    match writable.prune_task_telemetry_events(
        &args.project,
        task,
        bound,
        MAX_TELEMETRY_PRUNE_ROWS,
        true,
    ) {
        Ok(report) => print_report(&report, args.json),
        Err(error) => fail(storage_label(&error)),
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_policy_bound;

    #[test]
    fn policy_bound_resolution_maps_non_positive_bound_to_refusal() {
        assert_eq!(resolve_policy_bound(1_000, 100), Ok(900));
        assert_eq!(
            resolve_policy_bound(100, 100),
            Err("telemetry_prune_refused")
        );
        assert_eq!(
            resolve_policy_bound(99, 100),
            Err("telemetry_prune_refused")
        );
        assert_eq!(
            resolve_policy_bound(0, 315_360_000),
            Err("telemetry_prune_refused")
        );
    }
}
