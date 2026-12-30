//! WP10 fixture-backed opt-in per-task retention schedule command
//! (`impkeeper retention-schedule`, telemetry contract 9). Explicit operator
//! actions only: `--set-age`/`--set-interval`, `--clear`, `--show` or the
//! bounded single `--tick`. No schedule row means disabled: a tick deletes
//! nothing and writes no audit row. Set, clear and tick append one
//! metadata-only `policy_change` audit row (the existing policy action,
//! `target` = the task id and the schedule `outcome`/detail keys; no new
//! `AuditAction` variant, so the security-view contract's fixed action
//! vocabulary stays unchanged) audit-first with chain verification; a due tick
//! performs one bounded non-event cleanup and advances the schedule in the same
//! transaction. Never runs on a timer or in the background.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{ArgGroup, Args};
use impkeeper_core::TELEMETRY_CONTRACT_VERSION;
use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_core::telemetry::{
    MAX_TELEMETRY_CORRELATION_CHARS, MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
    MAX_TELEMETRY_RETENTION_AGE_SECONDS, ScheduleTickStatus, TelemetryRetentionSchedule,
    TelemetryScheduleTickReport, telemetry_retention_cutoff, valid_telemetry_token,
};
use impkeeper_security::audit::{AuditAction, AuditInput};
use impkeeper_storage::Database;
use serde_json::{Value, json};

use crate::telemetry_policy::{append_audit_row, storage_label};

pub const EXIT_FAILURE: u8 = 1;

#[derive(Debug, Args)]
#[command(group(
    ArgGroup::new("schedule_action")
        .required(true)
        .multiple(false)
        .args(["set_age", "clear", "show", "tick"])
))]
pub struct RetentionScheduleArgs {
    /// Existing SQLite database (read-only for `--show`, prechecks and a no-op tick).
    #[arg(long)]
    pub db: PathBuf,
    /// Project that owns the task schedule.
    #[arg(long)]
    pub project: String,
    /// Task that owns the schedule (required by telemetry contract 9).
    #[arg(long)]
    pub task: Option<String>,
    /// Maximum non-event row age in seconds for one tick (1..=315_360_000); requires `--set-interval`.
    #[arg(long, allow_hyphen_values = true, requires = "set_interval")]
    pub set_age: Option<i64>,
    /// Interval in seconds between due ticks (1..=315_360_000); requires `--set-age`.
    #[arg(long, allow_hyphen_values = true, requires = "set_age")]
    pub set_interval: Option<i64>,
    /// Clear the stored task schedule.
    #[arg(long)]
    pub clear: bool,
    /// Show the stored task schedule (read-only).
    #[arg(long)]
    pub show: bool,
    /// Run one bounded tick: disabled without a schedule, not due before `next_due_at`, else one cleanup.
    #[arg(long)]
    pub tick: bool,
    /// Print the compact versioned JSON record instead of human text.
    #[arg(long)]
    pub json: bool,
}

enum ScheduleAction {
    Show,
    Clear,
    Tick,
    Set {
        max_age_seconds: u64,
        interval_seconds: u64,
    },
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

fn opt_u64(value: Option<u64>) -> String {
    match value {
        Some(number) => number.to_string(),
        None => "unknown".to_string(),
    }
}

fn schedule_json(schedule: Option<&TelemetryRetentionSchedule>) -> Value {
    match schedule {
        Some(schedule) => json!({
            "max_age_seconds": schedule.max_age_seconds,
            "interval_seconds": schedule.interval_seconds,
            "next_due_at": schedule.next_due_at,
            "last_tick_at": schedule.last_tick_at,
            "tick_count": schedule.tick_count,
            "schedule_version": schedule.schedule_version,
        }),
        None => Value::Null,
    }
}

fn render_schedule(
    project_id: &str,
    task_id: &str,
    schedule: Option<&TelemetryRetentionSchedule>,
) -> String {
    let mut out = String::new();
    out.push_str("impkeeper retention schedule (telemetry contract ");
    out.push_str(&TELEMETRY_CONTRACT_VERSION.to_string());
    out.push_str(")\n");
    out.push_str(&format!("project: {project_id}\n"));
    out.push_str(&format!("task: {task_id}\n"));
    match schedule {
        Some(schedule) => {
            out.push_str(&format!("max_age_seconds: {}\n", schedule.max_age_seconds));
            out.push_str(&format!(
                "interval_seconds: {}\n",
                schedule.interval_seconds
            ));
            out.push_str(&format!("next_due_at: {}\n", schedule.next_due_at));
            out.push_str(&format!(
                "last_tick_at: {}\n",
                opt_u64(schedule.last_tick_at)
            ));
            out.push_str(&format!("tick_count: {}\n", schedule.tick_count));
            out.push_str(&format!(
                "schedule_version: {}\n",
                schedule.schedule_version
            ));
        }
        None => out.push_str("schedule: none\n"),
    }
    out
}

fn print_schedule(
    project_id: &str,
    task_id: &str,
    schedule: Option<&TelemetryRetentionSchedule>,
    json_output: bool,
) -> ExitCode {
    if json_output {
        let payload = json!({
            "contract_version": TELEMETRY_CONTRACT_VERSION,
            "project_id": project_id,
            "task_id": task_id,
            "schedule": schedule_json(schedule),
        });
        match serde_json::to_string(&payload) {
            Ok(text) => println!("{text}"),
            Err(_) => return fail("telemetry_payload"),
        }
    } else {
        print!("{}", render_schedule(project_id, task_id, schedule));
    }
    ExitCode::SUCCESS
}

fn render_tick(report: &TelemetryScheduleTickReport) -> String {
    let mut out = String::new();
    out.push_str("impkeeper retention schedule (telemetry contract ");
    out.push_str(&report.contract_version.to_string());
    out.push_str(")\n");
    out.push_str(&format!("project: {}\n", report.project_id));
    out.push_str(&format!("task: {}\n", report.task_id));
    out.push_str(&format!("now_unix_seconds: {}\n", report.now_unix_seconds));
    out.push_str(&format!("status: {}\n", report.status.as_str()));
    out.push_str(&format!("eligible_rows: {}\n", report.eligible_rows));
    out.push_str(&format!("pruned_rows: {}\n", report.pruned_rows));
    out.push_str(&format!("next_due_at: {}\n", opt_u64(report.next_due_at)));
    out.push_str(&format!("tick_count: {}\n", opt_u64(report.tick_count)));
    out
}

fn print_tick(report: &TelemetryScheduleTickReport, json_output: bool) -> ExitCode {
    if json_output {
        match serde_json::to_string(report) {
            Ok(text) => println!("{text}"),
            Err(_) => return fail("telemetry_payload"),
        }
    } else {
        print!("{}", render_tick(report));
    }
    ExitCode::SUCCESS
}

pub fn retention_schedule_command(args: &RetentionScheduleArgs) -> ExitCode {
    let task = match &args.task {
        Some(task) => task.as_str(),
        None => return fail("telemetry_identity"),
    };
    if !valid_telemetry_token(&args.project, MAX_TELEMETRY_CORRELATION_CHARS)
        || !valid_telemetry_token(task, MAX_TELEMETRY_CORRELATION_CHARS)
    {
        return fail("telemetry_identity");
    }
    let action = match (
        args.set_age,
        args.set_interval,
        args.clear,
        args.show,
        args.tick,
    ) {
        (Some(age), Some(interval), false, false, false) => {
            if age < 1
                || age > MAX_TELEMETRY_RETENTION_AGE_SECONDS as i64
                || interval < 1
                || interval > MAX_TELEMETRY_RETENTION_AGE_SECONDS as i64
            {
                return fail("telemetry_limit");
            }
            ScheduleAction::Set {
                max_age_seconds: age as u64,
                interval_seconds: interval as u64,
            }
        }
        (None, None, true, false, false) => ScheduleAction::Clear,
        (None, None, false, true, false) => ScheduleAction::Show,
        (None, None, false, false, true) => ScheduleAction::Tick,
        _ => return fail("telemetry_identity"),
    };
    if !args.db.is_file() {
        return fail("telemetry_database");
    }
    // Read-only prechecks: stored schedule validation for every action.
    let stored = {
        let read_only = match Database::open_read_only(&args.db) {
            Ok(db) => db,
            Err(_) => return fail("telemetry_database"),
        };
        if let Err(error) = read_only.require_telemetry_schema() {
            return fail(storage_label(&error));
        }
        match read_only.telemetry_retention_schedule(&args.project, task) {
            Ok(schedule) => schedule,
            Err(error) => return fail(storage_label(&error)),
        }
    };
    if matches!(action, ScheduleAction::Set { .. }) {
        // Validate the task before any audit append so a set for an absent or
        // other-project task refuses with zero side effects.
        let read_only = match Database::open_read_only(&args.db) {
            Ok(db) => db,
            Err(_) => return fail("telemetry_database"),
        };
        if let Err(error) = read_only.require_telemetry_schema() {
            return fail(storage_label(&error));
        }
        if let Err(error) = read_only.get_task(&args.project, task) {
            return fail(storage_label(&error));
        }
    }
    match action {
        ScheduleAction::Show => print_schedule(&args.project, task, stored.as_ref(), args.json),
        ScheduleAction::Clear => {
            let schedule_version = match &stored {
                Some(schedule) => schedule.schedule_version,
                None => return print_schedule(&args.project, task, None, args.json),
            };
            let mut db = match open_existing(&args.db, true) {
                Ok(db) => db,
                Err(label) => return fail(label),
            };
            if let Err(error) = db.require_telemetry_schema() {
                return fail(storage_label(&error));
            }
            let audit = AuditInput {
                project_id: Some(args.project.clone()),
                actor: "operator".to_string(),
                action: AuditAction::PolicyChange,
                target: task.to_string(),
                outcome: "cleared".to_string(),
                detail: json!({ "schedule_version": schedule_version }),
            };
            if append_audit_row(&args.db, audit).is_err() {
                return fail("telemetry_audit");
            }
            match db.clear_telemetry_retention_schedule(&args.project, task) {
                Ok(_) => print_schedule(&args.project, task, None, args.json),
                Err(error) => fail(storage_label(&error)),
            }
        }
        ScheduleAction::Set {
            max_age_seconds,
            interval_seconds,
        } => {
            let now = SystemClock.now_unix_seconds();
            let now_u64 = match u64::try_from(now) {
                Ok(value) => value,
                Err(_) => return fail("telemetry_schedule"),
            };
            let Some(next_due_at) = now_u64.checked_add(interval_seconds) else {
                return fail("telemetry_schedule");
            };
            if i64::try_from(next_due_at).is_err() {
                return fail("telemetry_schedule");
            }
            let next_version = match &stored {
                Some(schedule) => match schedule.schedule_version.checked_add(1) {
                    Some(version) => version,
                    None => return fail("telemetry_schedule"),
                },
                None => 1,
            };
            let mut db = match open_existing(&args.db, true) {
                Ok(db) => db,
                Err(label) => return fail(label),
            };
            if let Err(error) = db.require_telemetry_schema() {
                return fail(storage_label(&error));
            }
            let audit = AuditInput {
                project_id: Some(args.project.clone()),
                actor: "operator".to_string(),
                action: AuditAction::PolicyChange,
                target: task.to_string(),
                outcome: "set".to_string(),
                detail: json!({
                    "max_age_seconds": max_age_seconds,
                    "interval_seconds": interval_seconds,
                    "next_due_at": next_due_at,
                    "schedule_version": next_version,
                }),
            };
            if append_audit_row(&args.db, audit).is_err() {
                return fail("telemetry_audit");
            }
            match db.set_telemetry_retention_schedule(
                &args.project,
                task,
                max_age_seconds,
                interval_seconds,
                now,
            ) {
                Ok(schedule) => print_schedule(&args.project, task, Some(&schedule), args.json),
                Err(error) => fail(storage_label(&error)),
            }
        }
        ScheduleAction::Tick => {
            let now = SystemClock.now_unix_seconds();
            let now_u64 = match u64::try_from(now) {
                Ok(value) => value,
                Err(_) => return fail("telemetry_schedule_refused"),
            };
            let schedule = match &stored {
                Some(schedule) => schedule,
                None => {
                    // Disabled default: no schedule row, zero rows deleted, zero audit rows.
                    let mut read_only = match Database::open_read_only(&args.db) {
                        Ok(db) => db,
                        Err(_) => return fail("telemetry_database"),
                    };
                    return match read_only.tick_telemetry_retention_schedule(
                        &args.project,
                        task,
                        now,
                        MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
                    ) {
                        Ok(report) => print_tick(&report, args.json),
                        Err(error) => fail(storage_label(&error)),
                    };
                }
            };
            if let Some(last_tick_at) = schedule.last_tick_at
                && now_u64 < last_tick_at
            {
                return fail("telemetry_schedule_refused");
            }
            if now_u64 < schedule.next_due_at {
                // Not due: output only, no write and no audit row.
                let report = TelemetryScheduleTickReport {
                    contract_version: TELEMETRY_CONTRACT_VERSION,
                    project_id: args.project.clone(),
                    task_id: task.to_string(),
                    now_unix_seconds: now_u64,
                    status: ScheduleTickStatus::NotDue,
                    eligible_rows: 0,
                    pruned_rows: 0,
                    next_due_at: Some(schedule.next_due_at),
                    tick_count: Some(schedule.tick_count),
                };
                if report.validate().is_err() {
                    return fail("telemetry_payload");
                }
                return print_tick(&report, args.json);
            }
            let cutoff = match telemetry_retention_cutoff(now, schedule.max_age_seconds) {
                Some(cutoff) => cutoff,
                None => return fail("telemetry_prune_refused"),
            };
            let plan = {
                let mut read_only = match Database::open_read_only(&args.db) {
                    Ok(db) => db,
                    Err(_) => return fail("telemetry_database"),
                };
                match read_only.prune_task_non_event_telemetry(
                    &args.project,
                    task,
                    cutoff,
                    MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
                    false,
                ) {
                    Ok(report) => report,
                    Err(error) => return fail(storage_label(&error)),
                }
            };
            let Some(next_tick_count) = schedule.tick_count.checked_add(1) else {
                return fail("telemetry_schedule");
            };
            let Some(next_due_at) = now_u64.checked_add(schedule.interval_seconds) else {
                return fail("telemetry_schedule");
            };
            if i64::try_from(next_due_at).is_err() {
                return fail("telemetry_schedule");
            }
            let audit = AuditInput {
                project_id: Some(args.project.clone()),
                actor: "operator".to_string(),
                action: AuditAction::PolicyChange,
                target: task.to_string(),
                outcome: "tick".to_string(),
                detail: json!({
                    "before_unix_seconds": cutoff,
                    "eligible_rows": plan.eligible_rows,
                    "next_due_at": next_due_at,
                    "tick_count": next_tick_count,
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
            match writable.tick_telemetry_retention_schedule(
                &args.project,
                task,
                now,
                MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
            ) {
                Ok(report) => print_tick(&report, args.json),
                Err(error) => fail(storage_label(&error)),
            }
        }
    }
}
