//! WP10 Model Performance Registry read model (beta D5, telemetry contract 7,
//! ADR 0204): a derived, project-scoped, read-only projection of workload-class
//! performance records over retained task rows. It writes nothing, reads no
//! prompt, goal, output or reasoning content and invokes no provider.

use std::collections::BTreeMap;

use impkeeper_core::TELEMETRY_CONTRACT_VERSION;
use impkeeper_core::performance_registry::{
    CalibrationStatus, EvidenceClass, MAX_PERFORMANCE_REGISTRY_RECORDS,
    MIN_PERFORMANCE_EVIDENCE_SAMPLES, PerformanceCalibrationRow, PerformanceRecord,
    PerformanceRegistry, PerformanceRegistryRequest, PerformanceUncertainty,
    wilson_interval_percent,
};
use impkeeper_core::quota::TelemetryLabel;
use impkeeper_core::task::TaskStatus;
use impkeeper_core::telemetry::{
    CostUsageBucket, CostUsageReport, LabelRecordCount, LabelledCount, LabelledText,
    MAX_TELEMETRY_CORRELATION_CHARS, MAX_TELEMETRY_COST_BUCKETS, TELEMETRY_LABEL_ORDER,
    valid_telemetry_token,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::db::Database;
use crate::error::StorageError;
use crate::task_telemetry::{parse_status_payload, require_telemetry_schema};
use crate::telemetry::{CostEvidencePayload, parse_payload};

const ROUTE_MODES: [&str; 8] = [
    "automatic",
    "quality",
    "balanced",
    "economy",
    "subscription_first",
    "local_first",
    "manual",
    "pinned",
];
const ATTEMPT_MODES: [&str; 4] = ["initial", "retry", "restart", "handover"];

fn payload_error<T>() -> Result<T, StorageError> {
    Err(StorageError::Quota("telemetry_payload"))
}

fn overflow<T>() -> Result<T, StorageError> {
    Err(StorageError::Quota("telemetry_overflow"))
}

fn checked_add(target: &mut u64, value: u64) -> Result<(), StorageError> {
    *target = target
        .checked_add(value)
        .ok_or(StorageError::Quota("telemetry_overflow"))?;
    Ok(())
}

fn label_index(label: TelemetryLabel) -> usize {
    TELEMETRY_LABEL_ORDER
        .iter()
        .position(|candidate| *candidate == label)
        .unwrap_or(TELEMETRY_LABEL_ORDER.len() - 1)
}

fn track_timestamp(
    earliest: &mut Option<i64>,
    latest: &mut Option<i64>,
    at: i64,
    captured_at: i64,
) -> Result<(), StorageError> {
    if at < 0 {
        return payload_error();
    }
    if at <= captured_at {
        *earliest = Some(earliest.map_or(at, |current| current.min(at)));
        *latest = Some(latest.map_or(at, |current| current.max(at)));
    }
    Ok(())
}

/// Validated metadata of one task ready for grouping.
struct TaskFacts {
    workload_class: String,
    template_version: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    route_mode: Option<String>,
    /// `(status, terminal_at)` when the latest recorded status is terminal at
    /// or before `captured_at`.
    terminal: Option<(TaskStatus, i64)>,
    attempts: u64,
    retries: u64,
    has_extra_attempt: bool,
    elapsed: Option<u64>,
    costs: Vec<CostEvidencePayload>,
}

fn valid_optional_token(value: Option<&str>) -> Result<Option<String>, StorageError> {
    match value {
        None => Ok(None),
        Some(text) if valid_telemetry_token(text, MAX_TELEMETRY_CORRELATION_CHARS) => {
            Ok(Some(text.to_string()))
        }
        Some(_) => payload_error(),
    }
}

fn valid_route_mode(value: &str) -> Result<String, StorageError> {
    if ROUTE_MODES.contains(&value) {
        Ok(value.to_string())
    } else {
        payload_error()
    }
}

/// Latest recorded route context of one task at or before `captured_at`.
struct RouteContext {
    provider: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    route_mode: Option<String>,
}

fn load_route_context(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    captured_at: i64,
) -> Result<RouteContext, StorageError> {
    // Every retained route row is validated; only rows recorded at or before
    // `captured_at` can become the latest context.
    let mut best: Option<(i64, u8, i64, RouteContext)> = None;
    let mut stmt = conn.prepare(
        "SELECT seq, selected_provider, selected_model, selected_effort, effective_json,
                recorded_at
         FROM route_selection_explanations
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, i64>(5)?,
        ))
    })?;
    for row in rows {
        let (seq, provider, model, effort, effective_json, recorded_at) = row?;
        if seq < 1 || recorded_at < 0 {
            return payload_error();
        }
        let parsed: Value = serde_json::from_str(&effective_json)
            .map_err(|_| StorageError::Quota("telemetry_payload"))?;
        let route_mode = parsed
            .get("route_mode")
            .and_then(Value::as_str)
            .ok_or(StorageError::Quota("telemetry_payload"))?;
        let context = RouteContext {
            provider: valid_optional_token(provider.as_deref())?,
            model: valid_optional_token(model.as_deref())?,
            effort: valid_optional_token(effort.as_deref())?,
            route_mode: Some(valid_route_mode(route_mode)?),
        };
        if recorded_at <= captured_at
            && best
                .as_ref()
                .is_none_or(|current| (recorded_at, 0u8, seq) > (current.0, current.1, current.2))
        {
            best = Some((recorded_at, 0, seq, context));
        }
    }
    let mut stmt = conn.prepare(
        "SELECT seq, selected_provider, selected_model, selected_effort, route_mode, recorded_at
         FROM failover_decisions
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, i64>(5)?,
        ))
    })?;
    for row in rows {
        let (seq, provider, model, effort, route_mode, recorded_at) = row?;
        if seq < 1 || recorded_at < 0 {
            return payload_error();
        }
        let context = RouteContext {
            provider: valid_optional_token(provider.as_deref())?,
            model: valid_optional_token(model.as_deref())?,
            effort: valid_optional_token(effort.as_deref())?,
            route_mode: Some(valid_route_mode(&route_mode)?),
        };
        if recorded_at <= captured_at
            && best
                .as_ref()
                .is_none_or(|current| (recorded_at, 1u8, seq) > (current.0, current.1, current.2))
        {
            best = Some((recorded_at, 1, seq, context));
        }
    }
    Ok(match best {
        Some((_, _, _, context)) => context,
        None => RouteContext {
            provider: None,
            model: None,
            effort: None,
            route_mode: None,
        },
    })
}

fn load_task_facts(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    captured_at: i64,
) -> Result<TaskFacts, StorageError> {
    if !valid_telemetry_token(task_id, MAX_TELEMETRY_CORRELATION_CHARS) {
        return payload_error();
    }
    let mut earliest: Option<i64> = None;
    let mut latest: Option<i64> = None;

    // Events: status timeline and cost evidence.
    let mut stmt = conn.prepare(
        "SELECT type, payload_json, created_at
         FROM events
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    let mut created = false;
    let mut statuses: Vec<(i64, TaskStatus)> = Vec::new();
    let mut costs = Vec::new();
    for row in rows {
        let (event_type, payload_json, created_at) = row?;
        track_timestamp(&mut earliest, &mut latest, created_at, captured_at)?;
        match event_type.as_str() {
            "task_created" => {
                if created || !statuses.is_empty() {
                    return payload_error();
                }
                created = true;
                statuses.push((created_at, TaskStatus::Queued));
            }
            "task_status_changed" => {
                let (status, _) = parse_status_payload(&payload_json)?;
                statuses.push((created_at, status));
            }
            "cost_evidence_recorded" => {
                let payload = parse_payload(&payload_json)?;
                if created_at <= captured_at {
                    costs.push(payload);
                }
            }
            _ => {}
        }
    }
    let terminal = statuses.last().and_then(|(at, status)| {
        (status.is_terminal() && *at <= captured_at).then_some((*status, *at))
    });

    // Attempts: mode validation, counts and timestamp span.
    let mut stmt = conn.prepare(
        "SELECT mode, created_at, ended_at
         FROM task_attempts
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY attempt_number ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, Option<i64>>(2)?,
        ))
    })?;
    let mut attempts = 0u64;
    let mut retries = 0u64;
    let mut has_extra_attempt = false;
    for row in rows {
        let (mode, created_at, ended_at) = row?;
        if !ATTEMPT_MODES.contains(&mode.as_str()) {
            return payload_error();
        }
        track_timestamp(&mut earliest, &mut latest, created_at, captured_at)?;
        if let Some(ended_at) = ended_at {
            track_timestamp(&mut earliest, &mut latest, ended_at, captured_at)?;
        }
        if created_at <= captured_at {
            checked_add(&mut attempts, 1)?;
            if mode == "retry" {
                checked_add(&mut retries, 1)?;
            }
            if mode != "initial" {
                has_extra_attempt = true;
            }
        }
    }

    // Handover, cache observation and step-outcome timestamps.
    for (table, column) in [
        ("task_handovers", "recorded_at"),
        ("context_cache_observations", "created_at"),
        ("step_outcomes", "recorded_at"),
    ] {
        let mut stmt = conn.prepare(&format!(
            "SELECT {column} FROM {table} WHERE project_id = ?1 AND task_id = ?2 ORDER BY {column} ASC"
        ))?;
        let rows = stmt.query_map(params![project_id, task_id], |row| row.get::<_, i64>(0))?;
        for row in rows {
            track_timestamp(&mut earliest, &mut latest, row?, captured_at)?;
        }
    }

    let elapsed = match (earliest, latest) {
        (Some(earliest), Some(latest)) if latest >= earliest => Some((latest - earliest) as u64),
        (Some(_), Some(_)) => return payload_error(),
        _ => None,
    };

    let route = load_route_context(conn, project_id, task_id, captured_at)?;

    let template: Option<(String, String)> = conn
        .query_row(
            "SELECT extension_id, version FROM extension_workflow_runs
             WHERE project_id = ?1 AND task_id = ?2",
            params![project_id, task_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    let (workload_class, template_version) = match template {
        Some((extension_id, version)) => {
            if !valid_telemetry_token(&extension_id, MAX_TELEMETRY_CORRELATION_CHARS) {
                return payload_error();
            }
            let version = valid_optional_token(Some(version.as_str()))?
                .ok_or(StorageError::Quota("telemetry_payload"))?;
            (format!("workflow:{extension_id}"), Some(version))
        }
        None => ("general".to_string(), None),
    };

    Ok(TaskFacts {
        workload_class,
        template_version,
        provider: route.provider,
        model: route.model,
        effort: route.effort,
        route_mode: route.route_mode,
        terminal,
        attempts,
        retries,
        has_extra_attempt,
        elapsed,
        costs,
    })
}

type GroupKey = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

#[derive(Default)]
struct GroupAccum {
    samples: u64,
    successes: u64,
    partial_results: u64,
    failures: u64,
    cancelled: u64,
    in_progress: u64,
    attempts: u64,
    retries: u64,
    elapsed: Option<u64>,
    latest_terminal_at: Option<i64>,
    cost_records: [u64; 5],
    cost_buckets: BTreeMap<(String, String, usize), (u64, u64)>,
}

#[derive(Default, Clone, Copy)]
struct ClassAccum {
    estimation_samples: u64,
    estimation_successes: u64,
    held_out_samples: u64,
    held_out_successes: u64,
}

fn add_cost(accum: &mut GroupAccum, payload: &CostEvidencePayload) -> Result<(), StorageError> {
    checked_add(&mut accum.cost_records[label_index(payload.cost_label)], 1)?;
    if payload.cost_label == TelemetryLabel::Unknown {
        return Ok(());
    }
    let currency = payload
        .pricing_currency
        .clone()
        .ok_or(StorageError::Quota("telemetry_payload"))?;
    let version = payload
        .pricing_snapshot_version
        .clone()
        .ok_or(StorageError::Quota("telemetry_payload"))?;
    let cost = payload
        .cost_micros
        .ok_or(StorageError::Quota("telemetry_payload"))?;
    let entry = accum
        .cost_buckets
        .entry((currency, version, label_index(payload.cost_label)))
        .or_insert((0, 0));
    checked_add(&mut entry.0, 1)?;
    checked_add(&mut entry.1, cost)?;
    Ok(())
}

fn cost_report(accum: &GroupAccum) -> Result<CostUsageReport, StorageError> {
    if accum.cost_buckets.len() > MAX_TELEMETRY_COST_BUCKETS {
        return overflow();
    }
    let buckets = accum
        .cost_buckets
        .iter()
        .map(
            |((currency, pricing_snapshot_version, rank), (records, cost_micros))| {
                CostUsageBucket {
                    currency: currency.clone(),
                    pricing_snapshot_version: pricing_snapshot_version.clone(),
                    label: TELEMETRY_LABEL_ORDER[*rank],
                    records: *records,
                    cost_micros: *cost_micros,
                }
            },
        )
        .collect();
    let records_by_label = TELEMETRY_LABEL_ORDER
        .iter()
        .enumerate()
        .map(|(index, label)| LabelRecordCount {
            label: *label,
            records: accum.cost_records[index],
        })
        .collect();
    Ok(CostUsageReport {
        buckets,
        records_by_label,
    })
}

fn accumulate(
    groups: &mut BTreeMap<GroupKey, GroupAccum>,
    classes: &mut BTreeMap<String, ClassAccum>,
    facts: TaskFacts,
    request: &PerformanceRegistryRequest,
) -> Result<(), StorageError> {
    let key: GroupKey = (
        facts.workload_class.clone(),
        facts.template_version.clone(),
        facts.provider.clone(),
        facts.model.clone(),
        facts.effort.clone(),
        facts.route_mode.clone(),
    );
    let group = groups.entry(key).or_default();
    let class = classes.entry(facts.workload_class.clone()).or_default();
    match facts.terminal {
        Some((status, terminal_at)) => {
            checked_add(&mut group.samples, 1)?;
            match status {
                TaskStatus::Completed => {
                    checked_add(&mut group.successes, 1)?;
                    if facts.has_extra_attempt {
                        checked_add(&mut group.partial_results, 1)?;
                    }
                }
                TaskStatus::Failed => checked_add(&mut group.failures, 1)?,
                TaskStatus::Cancelled => checked_add(&mut group.cancelled, 1)?,
                _ => return payload_error(),
            }
            group.latest_terminal_at = Some(
                group
                    .latest_terminal_at
                    .map_or(terminal_at, |current| current.max(terminal_at)),
            );
            if terminal_at < request.held_out_start {
                checked_add(&mut class.estimation_samples, 1)?;
                if status == TaskStatus::Completed {
                    checked_add(&mut class.estimation_successes, 1)?;
                }
            } else {
                checked_add(&mut class.held_out_samples, 1)?;
                if status == TaskStatus::Completed {
                    checked_add(&mut class.held_out_successes, 1)?;
                }
            }
        }
        None => checked_add(&mut group.in_progress, 1)?,
    }
    checked_add(&mut group.attempts, facts.attempts)?;
    checked_add(&mut group.retries, facts.retries)?;
    if let Some(elapsed) = facts.elapsed {
        group.elapsed = Some(match group.elapsed {
            Some(current) => current
                .checked_add(elapsed)
                .ok_or(StorageError::Quota("telemetry_overflow"))?,
            None => elapsed,
        });
    }
    for payload in &facts.costs {
        add_cost(group, payload)?;
    }
    Ok(())
}

fn build_record(
    key: &GroupKey,
    accum: &GroupAccum,
    captured_at: i64,
) -> Result<PerformanceRecord, StorageError> {
    let samples = accum.samples;
    let (rate, uncertainty) = if samples == 0 {
        (
            LabelledCount::unknown(),
            PerformanceUncertainty {
                success_rate_lower_percent: LabelledCount::unknown(),
                success_rate_upper_percent: LabelledCount::unknown(),
            },
        )
    } else {
        let rate = u64::try_from((u128::from(accum.successes) * 100) / u128::from(samples))
            .map_err(|_| StorageError::Quota("telemetry_overflow"))?;
        let (lower, upper) = wilson_interval_percent(accum.successes, samples)
            .ok_or(StorageError::Quota("telemetry_overflow"))?;
        (
            LabelledCount::calculated(rate),
            PerformanceUncertainty {
                success_rate_lower_percent: LabelledCount::calculated(lower),
                success_rate_upper_percent: LabelledCount::calculated(upper),
            },
        )
    };
    let text = |value: &Option<String>| match value {
        Some(value) => LabelledText::measured(value.clone()),
        None => LabelledText::unknown(),
    };
    Ok(PerformanceRecord {
        workload_class: key.0.clone(),
        template_version: text(&key.1),
        provider: text(&key.2),
        model: text(&key.3),
        effort: text(&key.4),
        route_mode: text(&key.5),
        samples: LabelledCount::calculated(accum.samples),
        successes: LabelledCount::calculated(accum.successes),
        partial_results: LabelledCount::calculated(accum.partial_results),
        failures: LabelledCount::calculated(accum.failures),
        cancelled: LabelledCount::calculated(accum.cancelled),
        in_progress: LabelledCount::calculated(accum.in_progress),
        attempts: LabelledCount::calculated(accum.attempts),
        retries: LabelledCount::calculated(accum.retries),
        elapsed_seconds: match accum.elapsed {
            Some(elapsed) => LabelledCount::calculated(elapsed),
            None => LabelledCount::unknown(),
        },
        success_rate_percent: rate,
        uncertainty,
        evidence_class: EvidenceClass::classify(samples, accum.latest_terminal_at, captured_at),
        cost: cost_report(accum)?,
    })
}

fn success_percent(successes: u64, samples: u64) -> Result<LabelledCount, StorageError> {
    if samples == 0 {
        return Ok(LabelledCount::unknown());
    }
    let percent = u64::try_from((u128::from(successes) * 100) / u128::from(samples))
        .map_err(|_| StorageError::Quota("telemetry_overflow"))?;
    Ok(LabelledCount::calculated(percent))
}

fn calibration_row(
    workload_class: &str,
    accum: ClassAccum,
) -> Result<PerformanceCalibrationRow, StorageError> {
    let estimated = if accum.estimation_samples >= MIN_PERFORMANCE_EVIDENCE_SAMPLES {
        success_percent(accum.estimation_successes, accum.estimation_samples)?
    } else {
        LabelledCount::unknown()
    };
    let observed = success_percent(accum.held_out_successes, accum.held_out_samples)?;
    let (error, status) = match (estimated.value, observed.value) {
        (Some(estimated), Some(observed)) => {
            let error = estimated.abs_diff(observed);
            let status = if error
                <= impkeeper_core::performance_registry::CALIBRATION_TOLERANCE_PERCENT_POINTS
            {
                CalibrationStatus::Calibrated
            } else {
                CalibrationStatus::Miscalibrated
            };
            (LabelledCount::calculated(error), status)
        }
        _ => (LabelledCount::unknown(), CalibrationStatus::Unknown),
    };
    Ok(PerformanceCalibrationRow {
        workload_class: workload_class.to_string(),
        estimated_success_percent: estimated,
        observed_success_percent: observed,
        error_percent_points: error,
        status,
        estimation_samples: LabelledCount::calculated(accum.estimation_samples),
        held_out_samples: LabelledCount::calculated(accum.held_out_samples),
    })
}

fn build_registry(
    request: &PerformanceRegistryRequest,
    groups: BTreeMap<GroupKey, GroupAccum>,
    classes: BTreeMap<String, ClassAccum>,
) -> Result<PerformanceRegistry, StorageError> {
    let total_groups = groups.len();
    let mut records = Vec::new();
    for (key, accum) in groups.iter().take(MAX_PERFORMANCE_REGISTRY_RECORDS) {
        records.push(build_record(key, accum, request.captured_at)?);
    }
    let mut calibration = Vec::new();
    for (class, accum) in classes {
        calibration.push(calibration_row(&class, accum)?);
    }
    let registry = PerformanceRegistry {
        contract_version: TELEMETRY_CONTRACT_VERSION,
        project_id: request.project_id.clone(),
        captured_at: request.captured_at,
        held_out_start: request.held_out_start,
        records,
        calibration,
        truncated: total_groups > MAX_PERFORMANCE_REGISTRY_RECORDS,
    };
    registry
        .validate()
        .map_err(|_| StorageError::Quota("telemetry_payload"))?;
    Ok(registry)
}

impl Database {
    /// Derived project Model Performance Registry over the retained rows of one
    /// project. Reads one consistent snapshot; writes nothing, invokes no
    /// provider and returns no partial model on a malformed stored row.
    pub fn performance_registry(
        &self,
        request: &PerformanceRegistryRequest,
    ) -> Result<PerformanceRegistry, StorageError> {
        request.validate().map_err(StorageError::Quota)?;
        require_telemetry_schema(&self.conn)?;
        // Dropped without commit: nothing is written.
        let tx = self.conn.unchecked_transaction()?;
        let task_ids = tx
            .prepare("SELECT task_id FROM tasks WHERE project_id = ?1 ORDER BY task_id ASC")?
            .query_map(params![request.project_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut groups: BTreeMap<GroupKey, GroupAccum> = BTreeMap::new();
        let mut classes: BTreeMap<String, ClassAccum> = BTreeMap::new();
        for task_id in task_ids {
            let facts = load_task_facts(&tx, &request.project_id, &task_id, request.captured_at)?;
            accumulate(&mut groups, &mut classes, facts, request)?;
        }
        drop(tx);
        build_registry(request, groups, classes)
    }
}
