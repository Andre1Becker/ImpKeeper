//! WP10 Model Performance Registry (beta D5, telemetry contract 8, ADR 0204):
//! workload-class performance records derived from retained task rows, their
//! evidence classes, Wilson uncertainty bounds and held-out calibration.
//! Read-only record shapes and fail-closed validation; no network or provider.

use serde::{Deserialize, Serialize};

use crate::TELEMETRY_CONTRACT_VERSION;
use crate::quota::TelemetryLabel;
use crate::telemetry::{
    CostUsageReport, LabelledCount, LabelledText, MAX_TELEMETRY_CORRELATION_CHARS,
    valid_telemetry_token,
};

/// Most performance records a registry read returns.
pub const MAX_PERFORMANCE_REGISTRY_RECORDS: usize = 64;
/// Estimation samples below this threshold never yield a calibrated estimate.
pub const MIN_PERFORMANCE_EVIDENCE_SAMPLES: u64 = 5;
/// Samples at or above this threshold count as `established` evidence.
pub const DEVELOPING_EVIDENCE_SAMPLES: u64 = 20;
/// Age in seconds after which the latest sample makes evidence `stale`.
pub const MAX_PERFORMANCE_STALE_AGE_SECONDS: i64 = 2_592_000;
/// Absolute success-rate error in percentage points still counted calibrated.
pub const CALIBRATION_TOLERANCE_PERCENT_POINTS: u64 = 10;

const INVALID: &str = "telemetry_registry";

/// Q101 evidence class of one record, derived from samples and age.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceClass {
    Unknown,
    Preliminary,
    Developing,
    Established,
    Stale,
}

impl EvidenceClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Preliminary => "preliminary",
            Self::Developing => "developing",
            Self::Established => "established",
            Self::Stale => "stale",
        }
    }

    /// Class of a record with `samples` terminal outcomes and `latest_at` the
    /// recorded time of its most recent terminal outcome.
    pub fn classify(samples: u64, latest_at: Option<i64>, captured_at: i64) -> Self {
        if samples == 0 {
            return Self::Unknown;
        }
        if let Some(latest_at) = latest_at
            && captured_at.saturating_sub(latest_at) > MAX_PERFORMANCE_STALE_AGE_SECONDS
        {
            return Self::Stale;
        }
        if samples >= DEVELOPING_EVIDENCE_SAMPLES {
            Self::Established
        } else if samples >= MIN_PERFORMANCE_EVIDENCE_SAMPLES {
            Self::Developing
        } else {
            Self::Preliminary
        }
    }
}

/// Calibration outcome of one workload class against held-out outcomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationStatus {
    Calibrated,
    Miscalibrated,
    Unknown,
}

impl CalibrationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Calibrated => "calibrated",
            Self::Miscalibrated => "miscalibrated",
            Self::Unknown => "unknown",
        }
    }
}

/// Input of one project Model Performance Registry read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerformanceRegistryRequest {
    pub project_id: String,
    pub captured_at: i64,
    pub held_out_start: i64,
}

impl PerformanceRegistryRequest {
    /// Fail-closed request validation with the fixed label `telemetry_registry`.
    pub fn validate(&self) -> Result<(), &'static str> {
        let project_id = &self.project_id;
        if !valid_telemetry_token(project_id, MAX_TELEMETRY_CORRELATION_CHARS)
            || project_id == "global"
            || self.captured_at < 0
            || self.held_out_start < 0
            || self.held_out_start > self.captured_at
        {
            return Err(INVALID);
        }
        Ok(())
    }
}

/// Wilson 95% score interval (`z = 1.96`) as whole percent bounds in integer
/// arithmetic. `None` when `samples = 0`, `successes > samples` or the
/// intermediate integers overflow.
pub fn wilson_interval_percent(successes: u64, samples: u64) -> Option<(u64, u64)> {
    if samples == 0 || successes > samples {
        return None;
    }
    // z = 196/100, z^2 = 38416/10000.
    const Z2: u128 = 38_416;
    let s = u128::from(successes);
    let n = u128::from(samples);
    // center = (2*10000*s + Z2) / (2*(10000*n + Z2)) as a fraction; stored as
    // center * 10^4 (hundredths of a percent).
    let center_num = (2 * 10_000u128.checked_mul(s)? + Z2).checked_mul(10_000)?;
    let center_den = 2 * (10_000u128.checked_mul(n)?.checked_add(Z2)?);
    let center_floor = center_num / center_den;
    let center_ceil = center_num.div_ceil(center_den);
    // half^2 = Z2 * (40000*s*(n-s) + Z2*n) / (4 * n * (10000*n + Z2)^2);
    // half in hundredths of a percent = sqrt(10^8 * A / B).
    let inner = 40_000u128
        .checked_mul(s)?
        .checked_mul(n - s)?
        .checked_add(Z2.checked_mul(n)?)?;
    let a = Z2.checked_mul(inner)?;
    let base = 10_000u128.checked_mul(n)?.checked_add(Z2)?;
    let b = 4u128.checked_mul(n)?.checked_mul(base.checked_mul(base)?)?;
    let scale = 100_000_000u128;
    let scaled = scale.checked_mul(a)?;
    let half_floor = isqrt_u128(scaled / b);
    let half_ceil = if half_floor.checked_mul(half_floor)?.checked_mul(b)? == scaled {
        half_floor
    } else {
        half_floor + 1
    };
    let lower = center_floor.saturating_sub(half_ceil) / 100;
    let upper = (center_ceil.checked_add(half_ceil)?).div_ceil(100).min(100);
    Some((u64::try_from(lower).ok()?, u64::try_from(upper).ok()?))
}

fn isqrt_u128(value: u128) -> u128 {
    if value < 2 {
        return value;
    }
    let mut x = 1u128 << ((128 - value.leading_zeros()).div_ceil(2));
    loop {
        let next = (x + value / x) / 2;
        if next >= x {
            return x;
        }
        x = next;
    }
}

/// Uncertainty interval of the success rate of one record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerformanceUncertainty {
    pub success_rate_lower_percent: LabelledCount,
    pub success_rate_upper_percent: LabelledCount,
}

/// One workload-class and route performance record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerformanceRecord {
    pub workload_class: String,
    pub template_version: LabelledText,
    pub provider: LabelledText,
    pub model: LabelledText,
    pub effort: LabelledText,
    pub route_mode: LabelledText,
    pub samples: LabelledCount,
    pub successes: LabelledCount,
    pub partial_results: LabelledCount,
    pub failures: LabelledCount,
    pub cancelled: LabelledCount,
    pub in_progress: LabelledCount,
    pub attempts: LabelledCount,
    pub retries: LabelledCount,
    pub elapsed_seconds: LabelledCount,
    pub success_rate_percent: LabelledCount,
    pub uncertainty: PerformanceUncertainty,
    pub evidence_class: EvidenceClass,
    pub cost: CostUsageReport,
}

/// One held-out calibration row per workload class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerformanceCalibrationRow {
    pub workload_class: String,
    pub estimated_success_percent: LabelledCount,
    pub observed_success_percent: LabelledCount,
    pub error_percent_points: LabelledCount,
    pub status: CalibrationStatus,
    pub estimation_samples: LabelledCount,
    pub held_out_samples: LabelledCount,
}

/// Derived project Model Performance Registry read model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerformanceRegistry {
    pub contract_version: u32,
    pub project_id: String,
    pub captured_at: i64,
    pub held_out_start: i64,
    pub records: Vec<PerformanceRecord>,
    pub calibration: Vec<PerformanceCalibrationRow>,
    pub truncated: bool,
}

impl PerformanceRegistry {
    /// Fail-closed record validation; returns the fixed label
    /// `telemetry_registry` for any violation.
    pub fn validate(&self) -> Result<(), &'static str> {
        validate_performance_registry(self)
    }
}

/// Fail-closed validation of one registry record and all of its invariants.
pub fn validate_performance_registry(registry: &PerformanceRegistry) -> Result<(), &'static str> {
    let request = PerformanceRegistryRequest {
        project_id: registry.project_id.clone(),
        captured_at: registry.captured_at,
        held_out_start: registry.held_out_start,
    };
    request.validate()?;
    if registry.contract_version != TELEMETRY_CONTRACT_VERSION
        || registry.records.len() > MAX_PERFORMANCE_REGISTRY_RECORDS
        || (registry.truncated && registry.records.len() != MAX_PERFORMANCE_REGISTRY_RECORDS)
    {
        return Err(INVALID);
    }
    let key = |record: &PerformanceRecord| {
        (
            record.workload_class.clone(),
            record.template_version.value.clone(),
            record.provider.value.clone(),
            record.model.value.clone(),
            record.effort.value.clone(),
            record.route_mode.value.clone(),
        )
    };
    let mut previous_key: Option<_> = None;
    for record in &registry.records {
        validate_record(record)?;
        let current = key(record);
        if let Some(previous) = &previous_key
            && *previous >= current
        {
            return Err(INVALID);
        }
        previous_key = Some(current);
    }
    let mut previous_class: Option<&str> = None;
    for row in &registry.calibration {
        validate_calibration_row(row)?;
        if let Some(previous) = previous_class
            && previous >= row.workload_class.as_str()
        {
            return Err(INVALID);
        }
        previous_class = Some(row.workload_class.as_str());
    }
    let mut classes: Vec<&str> = registry
        .records
        .iter()
        .map(|record| record.workload_class.as_str())
        .collect();
    classes.sort_unstable();
    classes.dedup();
    let calibration_classes: Vec<&str> = registry
        .calibration
        .iter()
        .map(|row| row.workload_class.as_str())
        .collect();
    let classes_match = if registry.truncated {
        // Truncation drops whole groups in key order and can drop every record
        // of a later class while its calibration row stays: every distinct
        // class still present in `records` must match one calibration row in
        // order, and further calibration rows are allowed for dropped classes.
        let mut remaining = calibration_classes.iter();
        classes
            .iter()
            .all(|class| remaining.any(|candidate| candidate == class))
    } else {
        classes == calibration_classes
    };
    if !classes_match {
        return Err(INVALID);
    }
    Ok(())
}

fn valid_workload_class(value: &str) -> bool {
    if value == "general" {
        return true;
    }
    value.strip_prefix("workflow:").is_some_and(|extension_id| {
        valid_telemetry_token(extension_id, MAX_TELEMETRY_CORRELATION_CHARS)
    })
}

fn valid_measured_text(text: &LabelledText) -> bool {
    match (text.label, &text.value) {
        (TelemetryLabel::Unknown, None) => true,
        (TelemetryLabel::Measured, Some(value)) => {
            valid_telemetry_token(value, MAX_TELEMETRY_CORRELATION_CHARS)
        }
        _ => false,
    }
}

fn calculated_value(count: &LabelledCount) -> Result<u64, &'static str> {
    if count.label != TelemetryLabel::Calculated {
        return Err(INVALID);
    }
    count.value.ok_or(INVALID)
}

fn validate_record(record: &PerformanceRecord) -> Result<(), &'static str> {
    if !valid_workload_class(&record.workload_class)
        || !valid_measured_text(&record.template_version)
        || !valid_measured_text(&record.provider)
        || !valid_measured_text(&record.model)
        || !valid_measured_text(&record.effort)
        || !valid_measured_text(&record.route_mode)
        || record.elapsed_seconds.validate().is_err()
        || record
            .uncertainty
            .success_rate_lower_percent
            .validate()
            .is_err()
        || record
            .uncertainty
            .success_rate_upper_percent
            .validate()
            .is_err()
        || record.cost.validate().is_err()
    {
        return Err(INVALID);
    }
    if record.elapsed_seconds.label != TelemetryLabel::Unknown
        && record.elapsed_seconds.label != TelemetryLabel::Calculated
    {
        return Err(INVALID);
    }
    let samples = calculated_value(&record.samples)?;
    let successes = calculated_value(&record.successes)?;
    let partial = calculated_value(&record.partial_results)?;
    let failures = calculated_value(&record.failures)?;
    let cancelled = calculated_value(&record.cancelled)?;
    calculated_value(&record.in_progress)?;
    let attempts = calculated_value(&record.attempts)?;
    let retries = calculated_value(&record.retries)?;
    let terminal = successes
        .checked_add(failures)
        .and_then(|sum| sum.checked_add(cancelled))
        .ok_or(INVALID)?;
    if terminal != samples || partial > successes || retries > attempts {
        return Err(INVALID);
    }
    let rate = record.success_rate_percent;
    let lower = record.uncertainty.success_rate_lower_percent;
    let upper = record.uncertainty.success_rate_upper_percent;
    if samples == 0 {
        if record.evidence_class != EvidenceClass::Unknown
            || rate.label != TelemetryLabel::Unknown
            || lower.label != TelemetryLabel::Unknown
            || upper.label != TelemetryLabel::Unknown
        {
            return Err(INVALID);
        }
        return Ok(());
    }
    let expected_rate =
        u64::try_from((u128::from(successes) * 100) / u128::from(samples)).map_err(|_| INVALID)?;
    let (expected_lower, expected_upper) =
        wilson_interval_percent(successes, samples).ok_or(INVALID)?;
    if rate.label != TelemetryLabel::Calculated
        || rate.value != Some(expected_rate)
        || lower.label != TelemetryLabel::Calculated
        || lower.value != Some(expected_lower)
        || upper.label != TelemetryLabel::Calculated
        || upper.value != Some(expected_upper)
        || expected_lower > expected_rate
        || expected_rate > expected_upper
    {
        return Err(INVALID);
    }
    let expected_class = match record.evidence_class {
        EvidenceClass::Unknown => return Err(INVALID),
        EvidenceClass::Stale => EvidenceClass::Stale,
        EvidenceClass::Preliminary if samples < MIN_PERFORMANCE_EVIDENCE_SAMPLES => {
            EvidenceClass::Preliminary
        }
        EvidenceClass::Developing
            if (MIN_PERFORMANCE_EVIDENCE_SAMPLES..DEVELOPING_EVIDENCE_SAMPLES)
                .contains(&samples) =>
        {
            EvidenceClass::Developing
        }
        EvidenceClass::Established if samples >= DEVELOPING_EVIDENCE_SAMPLES => {
            EvidenceClass::Established
        }
        _ => return Err(INVALID),
    };
    if record.evidence_class != expected_class {
        return Err(INVALID);
    }
    Ok(())
}

fn validate_calibration_row(row: &PerformanceCalibrationRow) -> Result<(), &'static str> {
    if !valid_workload_class(&row.workload_class) {
        return Err(INVALID);
    }
    let estimation = calculated_value(&row.estimation_samples)?;
    let held_out = calculated_value(&row.held_out_samples)?;
    if row.estimated_success_percent.validate().is_err()
        || row.observed_success_percent.validate().is_err()
        || row.error_percent_points.validate().is_err()
    {
        return Err(INVALID);
    }
    if [
        &row.estimated_success_percent,
        &row.observed_success_percent,
        &row.error_percent_points,
    ]
    .iter()
    .any(|count| count.value.is_some_and(|percent| percent > 100))
    {
        return Err(INVALID);
    }
    let estimated = match row.estimated_success_percent.label {
        TelemetryLabel::Unknown if estimation < MIN_PERFORMANCE_EVIDENCE_SAMPLES => None,
        TelemetryLabel::Calculated if estimation >= MIN_PERFORMANCE_EVIDENCE_SAMPLES => {
            Some(row.estimated_success_percent.value.ok_or(INVALID)?)
        }
        _ => return Err(INVALID),
    };
    let observed = match row.observed_success_percent.label {
        TelemetryLabel::Unknown if held_out == 0 => None,
        TelemetryLabel::Calculated if held_out > 0 => {
            Some(row.observed_success_percent.value.ok_or(INVALID)?)
        }
        _ => return Err(INVALID),
    };
    match (estimated, observed) {
        (Some(estimated), Some(observed)) => {
            let error = estimated.abs_diff(observed);
            let status = if error <= CALIBRATION_TOLERANCE_PERCENT_POINTS {
                CalibrationStatus::Calibrated
            } else {
                CalibrationStatus::Miscalibrated
            };
            if row.error_percent_points.label != TelemetryLabel::Calculated
                || row.error_percent_points.value != Some(error)
                || row.status != status
            {
                return Err(INVALID);
            }
        }
        _ => {
            if row.error_percent_points.label != TelemetryLabel::Unknown
                || row.status != CalibrationStatus::Unknown
            {
                return Err(INVALID);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::{CostUsageReport, LabelRecordCount, TELEMETRY_LABEL_ORDER};

    fn cost_empty() -> CostUsageReport {
        CostUsageReport {
            buckets: Vec::new(),
            records_by_label: TELEMETRY_LABEL_ORDER
                .iter()
                .map(|label| LabelRecordCount {
                    label: *label,
                    records: 0,
                })
                .collect(),
        }
    }

    fn record(samples: u64, successes: u64) -> PerformanceRecord {
        let (lower, upper) = wilson_interval_percent(successes, samples).unwrap_or((0, 0));
        PerformanceRecord {
            workload_class: "general".to_string(),
            template_version: LabelledText::unknown(),
            provider: LabelledText::measured("provider-a"),
            model: LabelledText::measured("model-a"),
            effort: LabelledText::unknown(),
            route_mode: LabelledText::measured("balanced"),
            samples: LabelledCount::calculated(samples),
            successes: LabelledCount::calculated(successes),
            partial_results: LabelledCount::calculated(0),
            failures: LabelledCount::calculated(samples - successes),
            cancelled: LabelledCount::calculated(0),
            in_progress: LabelledCount::calculated(0),
            attempts: LabelledCount::calculated(samples),
            retries: LabelledCount::calculated(0),
            elapsed_seconds: LabelledCount::calculated(10),
            success_rate_percent: if samples == 0 {
                LabelledCount::unknown()
            } else {
                let rate = successes
                    .checked_mul(100)
                    .and_then(|value| value.checked_div(samples))
                    .expect("rate");
                LabelledCount::calculated(rate)
            },
            uncertainty: PerformanceUncertainty {
                success_rate_lower_percent: if samples == 0 {
                    LabelledCount::unknown()
                } else {
                    LabelledCount::calculated(lower)
                },
                success_rate_upper_percent: if samples == 0 {
                    LabelledCount::unknown()
                } else {
                    LabelledCount::calculated(upper)
                },
            },
            evidence_class: EvidenceClass::classify(samples, Some(100), 100),
            cost: cost_empty(),
        }
    }

    fn calibration(
        class: &str,
        estimation: u64,
        estimated: Option<u64>,
        held_out: u64,
        observed: Option<u64>,
    ) -> PerformanceCalibrationRow {
        let error = estimated.zip(observed).map(|(a, b)| a.abs_diff(b));
        PerformanceCalibrationRow {
            workload_class: class.to_string(),
            estimated_success_percent: match estimated {
                Some(value) => LabelledCount::calculated(value),
                None => LabelledCount::unknown(),
            },
            observed_success_percent: match observed {
                Some(value) => LabelledCount::calculated(value),
                None => LabelledCount::unknown(),
            },
            error_percent_points: match error {
                Some(value) => LabelledCount::calculated(value),
                None => LabelledCount::unknown(),
            },
            status: match error {
                Some(value) if value <= CALIBRATION_TOLERANCE_PERCENT_POINTS => {
                    CalibrationStatus::Calibrated
                }
                Some(_) => CalibrationStatus::Miscalibrated,
                None => CalibrationStatus::Unknown,
            },
            estimation_samples: LabelledCount::calculated(estimation),
            held_out_samples: LabelledCount::calculated(held_out),
        }
    }

    fn registry() -> PerformanceRegistry {
        PerformanceRegistry {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: "project-a".to_string(),
            captured_at: 1_000,
            held_out_start: 500,
            records: vec![record(5, 3)],
            calibration: vec![calibration("general", 5, Some(60), 5, Some(60))],
            truncated: false,
        }
    }

    #[test]
    fn wilson_interval_hand_computed_values() {
        assert_eq!(wilson_interval_percent(3, 5), Some((23, 89)));
        assert_eq!(wilson_interval_percent(0, 5), Some((0, 44)));
        assert_eq!(wilson_interval_percent(5, 5), Some((56, 100)));
        assert_eq!(wilson_interval_percent(16, 20), Some((58, 92)));
        assert_eq!(wilson_interval_percent(0, 1), Some((0, 80)));
        assert_eq!(wilson_interval_percent(0, 0), None);
        assert_eq!(wilson_interval_percent(6, 5), None);
    }

    #[test]
    fn wilson_interval_checked_arithmetic_refuses_overflow() {
        // Intermediate products overflow u128 for huge sample counts: the
        // checked arithmetic refuses with None instead of wrapping, and
        // storage maps a refused interval to `telemetry_overflow`.
        assert_eq!(wilson_interval_percent(u64::MAX, u64::MAX), None);
        assert_eq!(wilson_interval_percent(u64::MAX - 1, u64::MAX), None);
        assert_eq!(wilson_interval_percent(u64::MAX / 2, u64::MAX), None);
    }

    #[test]
    fn request_validation_is_fail_closed() {
        let valid = PerformanceRegistryRequest {
            project_id: "project-a".to_string(),
            captured_at: 100,
            held_out_start: 50,
        };
        assert!(valid.validate().is_ok());
        for invalid in [
            PerformanceRegistryRequest {
                project_id: "global".to_string(),
                ..valid.clone()
            },
            PerformanceRegistryRequest {
                project_id: "bad project!".to_string(),
                ..valid.clone()
            },
            PerformanceRegistryRequest {
                captured_at: -1,
                ..valid.clone()
            },
            PerformanceRegistryRequest {
                held_out_start: -1,
                ..valid.clone()
            },
            PerformanceRegistryRequest {
                held_out_start: 101,
                ..valid.clone()
            },
        ] {
            assert_eq!(invalid.validate(), Err("telemetry_registry"));
        }
    }

    #[test]
    fn registry_validation_accepts_valid_and_fails_closed_on_breaks() {
        assert!(registry().validate().is_ok());
        let sparse = PerformanceRegistry {
            records: vec![record(0, 0)],
            calibration: vec![calibration("general", 0, None, 0, None)],
            ..registry()
        };
        assert!(sparse.validate().is_ok());
        assert_eq!(sparse.records[0].evidence_class, EvidenceClass::Unknown);

        let stale = PerformanceRegistry {
            records: vec![PerformanceRecord {
                evidence_class: EvidenceClass::Stale,
                ..record(5, 3)
            }],
            ..registry()
        };
        assert!(stale.validate().is_ok());

        // Truncation keeps the first 64 groups (all of class `general` here)
        // while calibration keeps the row of every class in the project.
        let truncated_multi_class = PerformanceRegistry {
            records: (0..MAX_PERFORMANCE_REGISTRY_RECORDS)
                .map(|index| PerformanceRecord {
                    model: LabelledText::measured(format!("model-{index:02}")),
                    ..record(5, 3)
                })
                .collect(),
            calibration: vec![
                calibration("general", 5, Some(60), 5, Some(60)),
                calibration("workflow:alpha", 5, Some(20), 5, Some(20)),
            ],
            truncated: true,
            ..registry()
        };
        assert!(truncated_multi_class.validate().is_ok());

        let mut breaks: Vec<PerformanceRegistry> = Vec::new();
        let mut wrong_version = registry();
        wrong_version.contract_version += 1;
        breaks.push(wrong_version);
        let mut unordered = registry();
        unordered.records = vec![record(5, 3), record(5, 2)];
        unordered.calibration = vec![calibration("general", 5, Some(60), 5, Some(60))];
        breaks.push(unordered);
        let mut truncated = registry();
        truncated.truncated = true;
        breaks.push(truncated);
        let mut sample_mismatch = registry();
        sample_mismatch.records[0].samples = LabelledCount::calculated(6);
        breaks.push(sample_mismatch);
        let mut rate_mismatch = registry();
        rate_mismatch.records[0].success_rate_percent = LabelledCount::calculated(61);
        breaks.push(rate_mismatch);
        let mut bounds_mismatch = registry();
        bounds_mismatch.records[0]
            .uncertainty
            .success_rate_lower_percent = LabelledCount::calculated(0);
        breaks.push(bounds_mismatch);
        let mut class_mismatch = registry();
        class_mismatch.records[0].evidence_class = EvidenceClass::Established;
        breaks.push(class_mismatch);
        let mut unknown_class = registry();
        unknown_class.records[0].evidence_class = EvidenceClass::Unknown;
        breaks.push(unknown_class);
        let mut retries = registry();
        retries.records[0].retries = LabelledCount::calculated(99);
        breaks.push(retries);
        let mut text_label = registry();
        text_label.records[0].provider = LabelledText {
            label: TelemetryLabel::Calculated,
            value: Some("provider-a".to_string()),
        };
        breaks.push(text_label);
        let mut bad_class = registry();
        bad_class.records[0].workload_class = "workflow:".to_string();
        breaks.push(bad_class);
        let mut calibration_status = registry();
        calibration_status.calibration[0].status = CalibrationStatus::Miscalibrated;
        breaks.push(calibration_status);
        let mut calibration_error = registry();
        calibration_error.calibration[0].error_percent_points = LabelledCount::calculated(1);
        breaks.push(calibration_error);
        let mut missing_calibration = registry();
        missing_calibration.calibration.clear();
        breaks.push(missing_calibration);
        let mut extra_calibration = registry();
        extra_calibration
            .calibration
            .push(calibration("workflow:alpha", 5, Some(20), 5, Some(20)));
        breaks.push(extra_calibration);
        let mut sparse_with_estimate = registry();
        sparse_with_estimate.calibration[0] = calibration("general", 4, Some(60), 5, Some(60));
        breaks.push(sparse_with_estimate);
        let mut truncated_missing_class = truncated_multi_class.clone();
        truncated_missing_class.calibration.remove(0);
        breaks.push(truncated_missing_class);
        let mut calibration_over_100 = registry();
        calibration_over_100.calibration[0] = calibration("general", 5, Some(500), 5, Some(500));
        breaks.push(calibration_over_100);
        let mut observed_over_100 = registry();
        observed_over_100.calibration[0] = calibration("general", 5, Some(60), 5, Some(160));
        breaks.push(observed_over_100);
        for broken in breaks {
            assert_eq!(broken.validate(), Err("telemetry_registry"));
        }
    }

    #[test]
    fn registry_record_serializes_exact_keys_and_refuses_unknown_fields() {
        let value = serde_json::to_value(record(5, 3)).expect("serialize");
        let object = value.as_object().expect("object");
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec![
                "attempts",
                "cancelled",
                "cost",
                "effort",
                "elapsed_seconds",
                "evidence_class",
                "failures",
                "in_progress",
                "model",
                "partial_results",
                "provider",
                "retries",
                "route_mode",
                "samples",
                "success_rate_percent",
                "successes",
                "template_version",
                "uncertainty",
                "workload_class",
            ]
        );
        assert_eq!(value["evidence_class"], serde_json::json!("developing"));
        let mut extra = value.clone();
        extra
            .as_object_mut()
            .expect("object")
            .insert("extra".to_string(), serde_json::json!(1));
        assert!(serde_json::from_value::<PerformanceRecord>(extra).is_err());
        let registry_value = serde_json::to_value(registry()).expect("serialize");
        assert_eq!(
            registry_value["calibration"][0]["status"],
            serde_json::json!("calibrated")
        );
    }
}
