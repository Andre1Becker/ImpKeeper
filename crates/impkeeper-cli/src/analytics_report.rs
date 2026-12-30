//! WP10 project analytics read model command (`impkeeper analytics-report`,
//! telemetry contract 8). Opens an existing SQLite database read-only, never
//! creates or migrates one, writes nothing to the database and makes no
//! network or provider call. The only write is the explicit `--export` file
//! after all validation and redaction gates passed.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_core::redaction::Redactor;
use impkeeper_core::telemetry::{
    AnalyticsFilter, AnalyticsReadModel, AnalyticsRequest, AnalyticsWindow, LabelledCount,
};
use impkeeper_security::scanner::{SecretScanner, guarded_export};

use crate::telemetry_report::{
    canary_count_gate, canary_gates, fail, guard_stdout, open_existing_read_only, storage_label,
    write_export,
};

#[derive(Debug, Args)]
pub struct AnalyticsReportArgs {
    /// Existing SQLite database to read (never created or migrated).
    #[arg(long)]
    pub db: PathBuf,
    /// Project to aggregate.
    #[arg(long)]
    pub project: String,
    /// Inclusive window start in unix seconds.
    #[arg(long, allow_negative_numbers = true)]
    pub window_start: i64,
    /// Exclusive window end in unix seconds, not after the current time.
    #[arg(long, allow_negative_numbers = true)]
    pub window_end: i64,
    /// Inclusive start of an earlier comparison window.
    #[arg(long, allow_negative_numbers = true, requires = "comparison_end")]
    pub comparison_start: Option<i64>,
    /// Exclusive end of the comparison window, not after the window start.
    #[arg(long, allow_negative_numbers = true, requires = "comparison_start")]
    pub comparison_end: Option<i64>,
    /// `DIMENSION=VALUE`; repeatable (`provider`, `model`, `task_status` or `task`).
    #[arg(long = "filter", value_name = "DIMENSION=VALUE")]
    pub filter: Vec<String>,
    /// Print the compact versioned JSON record instead of human text.
    #[arg(long)]
    pub json: bool,
    /// Write the redacted single-line AnalyticsReadModel JSON to this new file.
    #[arg(long)]
    pub export: Option<PathBuf>,
    /// Guard stdout and any export with a canary secret; repeatable, never echoed.
    #[arg(long = "canary", value_name = "VALUE")]
    pub canary: Vec<String>,
}

pub fn analytics_report_command(args: &AnalyticsReportArgs) -> ExitCode {
    match run(args) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(label) => fail(label),
    }
}

fn parse_filter(text: &str) -> Result<AnalyticsFilter, &'static str> {
    let (dimension, value) = text.split_once('=').ok_or("telemetry_analytics")?;
    Ok(AnalyticsFilter {
        dimension: dimension.parse()?,
        value: value.to_string(),
    })
}

fn run(args: &AnalyticsReportArgs) -> Result<String, &'static str> {
    let request = AnalyticsRequest {
        project_id: args.project.clone(),
        captured_at: SystemClock.now_unix_seconds(),
        window: AnalyticsWindow {
            start_at: args.window_start,
            end_at: args.window_end,
        },
        comparison: args
            .comparison_start
            .zip(args.comparison_end)
            .map(|(start_at, end_at)| AnalyticsWindow { start_at, end_at }),
        filters: args
            .filter
            .iter()
            .map(|text| parse_filter(text))
            .collect::<Result<_, _>>()?,
    };
    request.validate()?;
    canary_count_gate(&args.canary)?;
    let db = open_existing_read_only(&args.db)?;
    let model = db
        .project_analytics_read_model(&request)
        .map_err(|error| storage_label(&error))?;
    let (redactor, scanner) = canary_gates(&args.canary)?;
    let render_model = || -> Result<String, &'static str> {
        if args.json {
            let mut text = serde_json::to_string(&model).map_err(|_| "telemetry_payload")?;
            text.push('\n');
            Ok(text)
        } else {
            Ok(render(&model))
        }
    };
    let guarded_stdout = if args.canary.is_empty() {
        None
    } else {
        let text = render_model()?;
        guard_stdout(&text, args.json, &redactor, &scanner)?;
        Some(text)
    };
    if args.export.is_some() {
        export_analytics(&model, &args.export, &redactor, &scanner)?;
    }
    match guarded_stdout {
        Some(text) => Ok(text),
        None => render_model(),
    }
}

fn export_analytics(
    model: &AnalyticsReadModel,
    export: &Option<PathBuf>,
    redactor: &Redactor,
    scanner: &SecretScanner,
) -> Result<(), &'static str> {
    let export_path = export.as_ref().ok_or("telemetry_payload")?;
    let value = serde_json::to_value(model).map_err(|_| "telemetry_payload")?;
    let expected = serde_json::to_string(model).map_err(|_| "telemetry_payload")?;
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

fn render_totals(totals: &[LabelledCount]) -> String {
    if totals.is_empty() {
        return "none".to_string();
    }
    totals
        .iter()
        .map(|total| match total.value {
            Some(value) => format!("{}={value}", total.label.as_str()),
            None => "unknown".to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn render_window(window: AnalyticsWindow) -> String {
    format!("[{}, {})", window.start_at, window.end_at)
}

fn render(model: &AnalyticsReadModel) -> String {
    let mut out = format!(
        "impkeeper analytics report (telemetry contract {})\nproject: {}\ncaptured_at: {}\nwindow: {}\ncomparison: {}\nfilters: ",
        model.contract_version,
        model.project_id,
        model.captured_at,
        render_window(model.window),
        model
            .comparison
            .map_or_else(|| "none".to_string(), render_window),
    );
    if model.filters.is_empty() {
        out.push_str("none");
    }
    for filter in &model.filters {
        out.push_str(&format!("{}={} ", filter.dimension.as_str(), filter.value));
    }
    out.push('\n');
    for row in &model.categories {
        out.push_str(&format!("{}:\n", row.category.as_str()));
        if row.metrics.is_empty() {
            out.push_str("  no metrics\n");
        }
        for metric in &row.metrics {
            out.push_str(&format!(
                "  {} ({}): {}",
                metric.id.as_str(),
                metric.unit.as_str(),
                render_totals(&metric.totals)
            ));
            if model.comparison.is_some() {
                out.push_str(&format!(
                    " | comparison: {}",
                    render_totals(&metric.comparison)
                ));
            }
            out.push('\n');
        }
        for entry in &row.breakdown {
            let total = LabelledCount {
                label: entry.label,
                value: entry.value,
            };
            out.push_str(&format!("  - {}: {}\n", entry.key, render_totals(&[total])));
        }
        if row.truncated {
            out.push_str("  breakdown truncated\n");
        }
    }
    out
}
