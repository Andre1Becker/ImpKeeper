//! WP10 project Model Performance Registry command (`impkeeper
//! performance-registry`, telemetry contract 8). Opens an existing SQLite
//! database read-only, never creates or migrates one, writes nothing and makes
//! no network or provider call.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_core::performance_registry::{
    PerformanceCalibrationRow, PerformanceRecord, PerformanceRegistry, PerformanceRegistryRequest,
};

use crate::telemetry_report::{fail, open_existing_read_only, storage_label};

#[derive(Debug, Args)]
pub struct PerformanceRegistryArgs {
    /// Existing SQLite database to read (never created or migrated).
    #[arg(long)]
    pub db: PathBuf,
    /// Project whose retained tasks are aggregated.
    #[arg(long)]
    pub project: String,
    /// Unix second splitting estimation outcomes before it from held-out
    /// outcomes at or after it.
    #[arg(long, allow_negative_numbers = true)]
    pub held_out_start: i64,
    /// Print the compact versioned JSON record instead of human text.
    #[arg(long)]
    pub json: bool,
}

pub fn performance_registry_command(args: &PerformanceRegistryArgs) -> ExitCode {
    match run(args) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(label) => fail(label),
    }
}

fn run(args: &PerformanceRegistryArgs) -> Result<String, &'static str> {
    let request = PerformanceRegistryRequest {
        project_id: args.project.clone(),
        captured_at: SystemClock.now_unix_seconds(),
        held_out_start: args.held_out_start,
    };
    request.validate()?;
    let db = open_existing_read_only(&args.db)?;
    let registry = db
        .performance_registry(&request)
        .map_err(|error| storage_label(&error))?;
    if args.json {
        let mut text = serde_json::to_string(&registry).map_err(|_| "telemetry_payload")?;
        text.push('\n');
        Ok(text)
    } else {
        Ok(render(&registry))
    }
}

fn render_percent(value: &impkeeper_core::telemetry::LabelledCount) -> String {
    match value.value {
        Some(number) => format!("{}={number}", value.label.as_str()),
        None => "unknown".to_string(),
    }
}

fn render_count(value: &impkeeper_core::telemetry::LabelledCount) -> String {
    render_percent(value)
}

fn render_record(record: &PerformanceRecord) -> String {
    let text = |value: &impkeeper_core::telemetry::LabelledText| match &value.value {
        Some(text) => format!("{}={text}", value.label.as_str()),
        None => "unknown".to_string(),
    };
    let mut out = format!(
        "record workload_class={} template_version={} provider={} model={} effort={} route_mode={}\n",
        record.workload_class,
        text(&record.template_version),
        text(&record.provider),
        text(&record.model),
        text(&record.effort),
        text(&record.route_mode),
    );
    out.push_str(&format!(
        "  evidence_class={} samples={} successes={} partial_results={} failures={} cancelled={} in_progress={} attempts={} retries={} success_rate_percent={} uncertainty_lower={} uncertainty_upper={}\n",
        record.evidence_class.as_str(),
        render_count(&record.samples),
        render_count(&record.successes),
        render_count(&record.partial_results),
        render_count(&record.failures),
        render_count(&record.cancelled),
        render_count(&record.in_progress),
        render_count(&record.attempts),
        render_count(&record.retries),
        render_percent(&record.success_rate_percent),
        render_percent(&record.uncertainty.success_rate_lower_percent),
        render_percent(&record.uncertainty.success_rate_upper_percent),
    ));
    out.push_str(&format!(
        "  elapsed_seconds={}\n",
        render_count(&record.elapsed_seconds)
    ));
    for count in &record.cost.records_by_label {
        out.push_str(&format!(
            "  cost_records label={} records={}\n",
            count.label.as_str(),
            count.records
        ));
    }
    for bucket in &record.cost.buckets {
        out.push_str(&format!(
            "  cost {} {} {} records={} cost_micros={}\n",
            bucket.currency,
            bucket.pricing_snapshot_version,
            bucket.label.as_str(),
            bucket.records,
            bucket.cost_micros
        ));
    }
    out
}

fn render_calibration(row: &PerformanceCalibrationRow) -> String {
    format!(
        "calibration workload_class={} status={} estimated_success_percent={} observed_success_percent={} error_percent_points={} estimation_samples={} held_out_samples={}\n",
        row.workload_class,
        row.status.as_str(),
        render_percent(&row.estimated_success_percent),
        render_percent(&row.observed_success_percent),
        render_percent(&row.error_percent_points),
        render_count(&row.estimation_samples),
        render_count(&row.held_out_samples),
    )
}

fn render(registry: &PerformanceRegistry) -> String {
    let mut out = format!(
        "impkeeper performance registry (telemetry contract {})\nproject: {}\ncaptured_at: {}\nheld_out_start: {}\ntruncated: {}\nrecords: {}\n",
        registry.contract_version,
        registry.project_id,
        registry.captured_at,
        registry.held_out_start,
        registry.truncated,
        registry.records.len(),
    );
    for record in &registry.records {
        out.push_str(&render_record(record));
    }
    for row in &registry.calibration {
        out.push_str(&render_calibration(row));
    }
    out
}
