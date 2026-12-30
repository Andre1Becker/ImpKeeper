//! WP10 fixture-backed telemetry CLI read and redacted export command
//! (`impkeeper usage-report`, telemetry contract 8). Every mode opens an
//! existing SQLite database read-only, never creates or migrates one, writes
//! nothing to the database and makes no network or provider call. The only
//! write is the explicit `--export` file after all validation and redaction
//! gates passed.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::telemetry::{
    CacheUsageByLabel, CostUsageReport, LabelledCount, LabelledText, MAX_TELEMETRY_CANARIES,
    MAX_TELEMETRY_CANARY_CHARS, MAX_TELEMETRY_CORRELATION_CHARS, MAX_TELEMETRY_TRACE_LIMIT,
    TaskTrace, TaskTraceEntry, UsageReport, valid_telemetry_token,
};
use impkeeper_security::scanner::{SecretScanner, guarded_export};
use impkeeper_storage::{Database, StorageError};

pub const EXIT_FAILURE: u8 = 1;
pub const DEFAULT_TRACE_LIMIT: u32 = MAX_TELEMETRY_TRACE_LIMIT;

#[derive(Debug, Args)]
pub struct UsageReportArgs {
    /// Existing SQLite database to read (never created or migrated).
    #[arg(long)]
    pub db: PathBuf,
    /// Project that owns the task.
    #[arg(long)]
    pub project: String,
    /// Task id to report on (required by the telemetry contract).
    #[arg(long)]
    pub task: Option<String>,
    /// Print the compact versioned JSON record instead of human text.
    #[arg(long)]
    pub json: bool,
    /// Print the linked task trace instead of the usage report.
    #[arg(long)]
    pub trace: bool,
    /// Trace and export listing limit (1..=256).
    #[arg(long, default_value_t = DEFAULT_TRACE_LIMIT)]
    pub limit: u32,
    /// Write the redacted single-line TelemetryExport JSON to this new file.
    #[arg(long)]
    pub export: Option<PathBuf>,
    /// Guard stdout and any export with a canary secret; repeatable, never echoed.
    #[arg(long = "canary", value_name = "VALUE")]
    pub canary: Vec<String>,
}

pub(crate) fn fail(label: &str) -> ExitCode {
    eprintln!("error: {label}");
    ExitCode::from(EXIT_FAILURE)
}

pub(crate) fn storage_label(error: &StorageError) -> &'static str {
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

pub(crate) fn open_existing_read_only(path: &PathBuf) -> Result<Database, &'static str> {
    if !path.is_file() {
        return Err("telemetry_database");
    }
    Database::open_read_only(path).map_err(|_| "telemetry_database")
}

pub(crate) fn canary_count_gate(canaries: &[String]) -> Result<(), &'static str> {
    if canaries.len() > MAX_TELEMETRY_CANARIES {
        return Err("telemetry_limit");
    }
    Ok(())
}

pub(crate) fn canary_gates(canaries: &[String]) -> Result<(Redactor, SecretScanner), &'static str> {
    for canary in canaries {
        if canary.is_empty()
            || canary.chars().count() > MAX_TELEMETRY_CANARY_CHARS
            || canary.contains('\n')
            || canary.contains('\r')
        {
            return Err("telemetry_redaction");
        }
    }
    let redactor = Redactor::new(canaries.iter().cloned()).map_err(|_| "telemetry_redaction")?;
    let scanner =
        SecretScanner::new(canaries.iter().cloned()).map_err(|_| "telemetry_redaction")?;
    Ok((redactor, scanner))
}

fn opt_number(value: Option<u64>) -> String {
    match value {
        Some(number) => number.to_string(),
        None => "unknown".to_string(),
    }
}

fn fmt_labelled_count(value: &LabelledCount) -> String {
    match value.value {
        Some(number) => format!("{}={number}", value.label.as_str()),
        None => "unknown".to_string(),
    }
}

fn fmt_labelled_text(value: &LabelledText) -> String {
    match &value.value {
        Some(text) => format!("{}={text}", value.label.as_str()),
        None => "unknown".to_string(),
    }
}

fn render_usage_report(report: &UsageReport) -> String {
    let mut out = String::new();
    out.push_str("impkeeper usage report (telemetry contract ");
    out.push_str(&report.contract_version.to_string());
    out.push_str(")\n");
    out.push_str(&format!("project: {}\n", report.project_id));
    out.push_str(&format!("task: {}\n", report.task_id));
    out.push_str(&format!(
        "elapsed_seconds: {}\n",
        fmt_labelled_count(&report.elapsed_seconds)
    ));
    out.push_str(&format!(
        "waiting_seconds: {}\n",
        fmt_labelled_count(&report.waiting_seconds)
    ));
    out.push_str("waiting_by_reason:\n");
    for row in &report.waiting_by_reason {
        out.push_str(&format!(
            "  {}: {}\n",
            row.reason,
            fmt_labelled_count(&row.seconds)
        ));
    }
    out.push_str("token_totals:\n");
    for row in &report.token_totals {
        out.push_str(&format!(
            "  {}: records={} input={} output={} reasoning={} cache_read={} cache_write={} uncached={}\n",
            row.label.as_str(),
            row.records,
            opt_number(row.input_tokens),
            opt_number(row.output_tokens),
            opt_number(row.reasoning_tokens),
            opt_number(row.cache_read_tokens),
            opt_number(row.cache_write_tokens),
            opt_number(row.uncached_tokens),
        ));
    }
    out.push_str("cache_observations:\n");
    for row in &report.cache_observations {
        out.push_str(&render_cache_row(row));
        out.push('\n');
    }
    out.push_str(&format!(
        "cache_hit_rate_percent: {}\n",
        fmt_labelled_count(&report.cache_hit_rate_percent)
    ));
    out.push_str(&format!(
        "requested_effort: {}\n",
        fmt_labelled_text(&report.requested_effort)
    ));
    out.push_str(&format!(
        "effective_effort: {}\n",
        fmt_labelled_text(&report.effective_effort)
    ));
    out.push_str(&render_cost(&report.cost));
    out.push_str(&format!(
        "task_outcome: {}\n",
        fmt_labelled_text(&report.task_outcome)
    ));
    for (name, value) in [
        ("attempts", &report.attempts),
        ("retries", &report.retries),
        ("restarts", &report.restarts),
        ("tool_calls", &report.tool_calls),
        ("errors", &report.errors),
        ("timeouts", &report.timeouts),
        ("compressions", &report.compressions),
        ("compression_signals", &report.compression_signals),
        ("checkpoints", &report.checkpoints),
        ("rotations", &report.rotations),
        ("failovers", &report.failovers),
        ("confirmed_effects", &report.confirmed_effects),
        ("rejected_effects", &report.rejected_effects),
        ("uncertain_effects", &report.uncertain_effects),
        ("subagent_spans", &report.subagent_spans),
        ("subagent_open", &report.subagent_open),
        (
            "subagent_aggregate_seconds",
            &report.subagent_aggregate_seconds,
        ),
        (
            "subagent_parallel_seconds",
            &report.subagent_parallel_seconds,
        ),
    ] {
        out.push_str(&format!("{name}: {}\n", fmt_labelled_count(value)));
    }
    out.push_str("missing_evidence:\n");
    for row in &report.missing_evidence {
        out.push_str(&format!(
            "  {}: {}\n",
            row.flag,
            fmt_labelled_count(&row.count)
        ));
    }
    out.push_str("retry_reconciliation:\n");
    for (name, value) in [
        ("attempts", &report.retry_reconciliation.attempts),
        (
            "initial_attempts",
            &report.retry_reconciliation.initial_attempts,
        ),
        (
            "retry_attempts",
            &report.retry_reconciliation.retry_attempts,
        ),
        (
            "restart_attempts",
            &report.retry_reconciliation.restart_attempts,
        ),
        (
            "handover_attempts",
            &report.retry_reconciliation.handover_attempts,
        ),
        (
            "handover_records",
            &report.retry_reconciliation.handover_records,
        ),
        (
            "failover_decisions",
            &report.retry_reconciliation.failover_decisions,
        ),
        (
            "failure_outcomes",
            &report.retry_reconciliation.failure_outcomes,
        ),
        (
            "restart_recoveries",
            &report.retry_reconciliation.restart_recoveries,
        ),
        (
            "retrying_transitions",
            &report.retry_reconciliation.retrying_transitions,
        ),
    ] {
        out.push_str(&format!("  {name}: {}\n", fmt_labelled_count(value)));
    }
    out
}

fn render_cache_row(row: &CacheUsageByLabel) -> String {
    format!(
        "  {}: records={} cache_read={} cache_write={} uncached_input={} estimated_input={}",
        row.label.as_str(),
        row.records,
        opt_number(row.cache_read_tokens),
        opt_number(row.cache_write_tokens),
        opt_number(row.uncached_input_tokens),
        opt_number(row.estimated_input_tokens),
    )
}

fn render_cost(cost: &CostUsageReport) -> String {
    let mut out = String::from("cost:\n");
    out.push_str("  records_by_label:\n");
    for row in &cost.records_by_label {
        out.push_str(&format!("    {}: {}\n", row.label.as_str(), row.records));
    }
    out.push_str("  buckets:\n");
    if cost.buckets.is_empty() {
        out.push_str("    none\n");
    }
    for bucket in &cost.buckets {
        out.push_str(&format!(
            "    {} {} {} records={} cost_micros={}\n",
            bucket.currency,
            bucket.pricing_snapshot_version,
            bucket.label.as_str(),
            bucket.records,
            bucket.cost_micros,
        ));
    }
    out
}

fn render_trace(trace: &TaskTrace) -> String {
    let mut out = String::new();
    out.push_str("impkeeper task trace (telemetry contract ");
    out.push_str(&trace.contract_version.to_string());
    out.push_str(")\n");
    out.push_str(&format!("project: {}\n", trace.project_id));
    out.push_str(&format!("task: {}\n", trace.task_id));
    out.push_str(&format!("limit: {}\n", trace.limit));
    out.push_str(&format!("truncated: {}\n", trace.truncated));
    out.push_str(&format!("entries: {}\n", trace.entries.len()));
    for entry in &trace.entries {
        out.push_str(&render_trace_entry(entry));
        out.push('\n');
    }
    out
}

fn opt_text(value: Option<&str>) -> &str {
    value.unwrap_or("unknown")
}

fn render_trace_entry(entry: &TaskTraceEntry) -> String {
    format!(
        "  {} {} {}/{} label={} recorded_at={} state_version={} phase={} attempt={} session={} subagent={} tool={} request={} workflow={}",
        entry.ordinal,
        entry.source_ref,
        entry.source.as_str(),
        entry.kind,
        entry.label.as_str(),
        entry.recorded_at,
        entry
            .state_version
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".to_string()),
        entry.correlation.phase.as_str(),
        entry
            .correlation
            .attempt
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".to_string()),
        opt_text(entry.correlation.session.as_deref()),
        opt_text(entry.correlation.subagent.as_deref()),
        opt_text(entry.correlation.tool.as_deref()),
        opt_text(entry.correlation.request.as_deref()),
        opt_text(entry.correlation.workflow.as_deref()),
    )
}

pub(crate) fn write_export(path: &PathBuf, bytes: &[u8]) -> Result<(), &'static str> {
    debug_assert!(!bytes.contains(&b'\n'));
    let mut file = match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err("telemetry_export_exists");
        }
        Err(_) => return Err("telemetry_io"),
    };
    if file.write_all(bytes).is_err() || file.sync_all().is_err() {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err("telemetry_io");
    }
    Ok(())
}

pub fn usage_report_command(args: &UsageReportArgs) -> ExitCode {
    let task = match &args.task {
        Some(task) => task.as_str(),
        None => return fail("telemetry_identity"),
    };
    if !valid_telemetry_token(&args.project, MAX_TELEMETRY_CORRELATION_CHARS)
        || !valid_telemetry_token(task, MAX_TELEMETRY_CORRELATION_CHARS)
    {
        return fail("telemetry_identity");
    }
    if args.limit == 0 || args.limit > MAX_TELEMETRY_TRACE_LIMIT {
        return fail("telemetry_limit");
    }
    if let Err(label) = canary_count_gate(&args.canary) {
        return fail(label);
    }
    let db = match open_existing_read_only(&args.db) {
        Ok(db) => db,
        Err(label) => return fail(label),
    };
    if let Err(error) = db.require_telemetry_schema() {
        return fail(storage_label(&error));
    }
    let result = if args.trace {
        let trace = match db.task_trace(&args.project, task, args.limit) {
            Ok(trace) => trace,
            Err(error) => return fail(storage_label(&error)),
        };
        emit_report(args, &db, task, &trace, render_trace)
    } else {
        let report = match db.task_usage_report(&args.project, task) {
            Ok(report) => report,
            Err(error) => return fail(storage_label(&error)),
        };
        emit_report(args, &db, task, &report, render_usage_report)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(label) => fail(label),
    }
}

fn emit_report<T: serde::Serialize>(
    args: &UsageReportArgs,
    db: &Database,
    task: &str,
    record: &T,
    render_human: fn(&T) -> String,
) -> Result<(), &'static str> {
    let (redactor, scanner) = canary_gates(&args.canary)?;
    let render = || -> Result<String, &'static str> {
        if args.json {
            let mut text = serde_json::to_string(record).map_err(|_| "telemetry_payload")?;
            text.push('\n');
            Ok(text)
        } else {
            Ok(render_human(record))
        }
    };

    let guarded_stdout = if args.canary.is_empty() {
        None
    } else {
        let text = render()?;
        guard_stdout(&text, args.json, &redactor, &scanner)?;
        Some(text)
    };
    if args.export.is_some() {
        export_telemetry(
            db,
            &args.project,
            task,
            args.limit,
            &args.export,
            &redactor,
            &scanner,
        )?;
    }
    let text = match guarded_stdout {
        Some(text) => text,
        None => render()?,
    };
    print!("{text}");
    Ok(())
}

pub(crate) fn guard_stdout(
    text: &str,
    json: bool,
    redactor: &Redactor,
    scanner: &SecretScanner,
) -> Result<(), &'static str> {
    if redactor.contains_secret(text) || scanner.scan_bytes(text.as_bytes()) {
        return Err("telemetry_redaction");
    }
    if json {
        // Check decoded keys and values too: JSON escaping can hide a match
        // from the byte scan. Like export, refuse rather than alter the record.
        let value = serde_json::from_str(text).map_err(|_| "telemetry_redaction")?;
        if redactor
            .redact_json(&value)
            .map_err(|_| "telemetry_redaction")?
            != value
        {
            return Err("telemetry_redaction");
        }
    }
    Ok(())
}

fn export_telemetry(
    db: &Database,
    project: &str,
    task: &str,
    limit: u32,
    export: &Option<PathBuf>,
    redactor: &Redactor,
    scanner: &SecretScanner,
) -> Result<(), &'static str> {
    let export_path = export.as_ref().ok_or("telemetry_payload")?;
    let document = db
        .export_task_telemetry(project, task, limit, redactor)
        .map_err(|error| storage_label(&error))?;
    let value = serde_json::to_value(&document).map_err(|_| "telemetry_payload")?;
    let expected = serde_json::to_string(&document).map_err(|_| "telemetry_payload")?;
    let expected_bytes = expected.as_bytes();
    if expected_bytes.contains(&b'\n') || scanner.scan_bytes(expected_bytes) {
        return Err("telemetry_redaction");
    }
    let gate_bytes =
        guarded_export(&value, redactor, scanner).map_err(|_| "telemetry_redaction")?;
    let gate_value: serde_json::Value =
        serde_json::from_slice(&gate_bytes).map_err(|_| "telemetry_redaction")?;
    if gate_value != value || scanner.scan_bytes(&gate_bytes) {
        return Err("telemetry_redaction");
    }
    if export_path.exists() {
        return Err("telemetry_export_exists");
    }
    write_export(export_path, expected_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdout_guard_checks_decoded_json_as_well_as_rendered_bytes() {
        let canary = r#"synthetic"marker"#.to_string();
        let text = serde_json::json!({"value": &canary}).to_string();
        let (redactor, scanner) = canary_gates(&[canary]).expect("valid canary");
        assert!(!redactor.contains_secret(&text));
        assert!(!scanner.scan_bytes(text.as_bytes()));
        assert_eq!(
            guard_stdout(&text, true, &redactor, &scanner),
            Err("telemetry_redaction")
        );
    }
}
