//! WP10 telemetry storage: derived linked task trace, labelled usage report,
//! redacted export, bounded task-event deletion and per-project retention
//! policy records over the existing event ledger and boundary telemetry rows.
//! The read APIs and the policy read path write nothing and make no provider,
//! model, worker, network or live call; the explicit policy writes and the
//! bounded confirmed prune are the only write paths.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

use impkeeper_context::pressure::RotationReason;
use impkeeper_core::DB_SCHEMA_VERSION;
use impkeeper_core::TELEMETRY_CONTRACT_VERSION;
use impkeeper_core::event::EventType;
use impkeeper_core::quota::{MAX_QUOTA_TOKEN_CHARS, TelemetryLabel, TelemetryTokens};
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_core::task::{TaskStatus, WaitReason};
use impkeeper_core::telemetry::telemetry_retention_cutoff;
use impkeeper_core::telemetry::{
    ANALYTICS_CATEGORY_ORDER, AnalyticsBreakdownRow, AnalyticsCategory, AnalyticsCategoryRow,
    AnalyticsFilterDimension, AnalyticsMetric, AnalyticsMetricId, AnalyticsReadModel,
    AnalyticsRequest, AnalyticsWindow, MAX_ANALYTICS_BREAKDOWN_ROWS,
};
use impkeeper_core::telemetry::{
    CacheUsageByLabel, CostUsageBucket, CostUsageReport, LabelRecordCount, LabelledCount,
    LabelledText, MAX_TELEMETRY_CORRELATION_CHARS, MAX_TELEMETRY_COST_BUCKETS,
    MAX_TELEMETRY_DELEGATION_SLOT_CHARS, MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
    MAX_TELEMETRY_PRUNE_ROWS, MAX_TELEMETRY_RETENTION_AGE_SECONDS, MAX_TELEMETRY_TRACE_LIMIT,
    MissingEvidenceRow, NonEventPruneTableRow, RetryReconciliation, ScheduleTickStatus,
    TELEMETRY_CACHE_LABELS, TELEMETRY_LABEL_ORDER, TELEMETRY_MISSING_EVIDENCE_FLAGS,
    TELEMETRY_NON_EVENT_PRUNE_TABLES, TELEMETRY_STEP_KINDS, TELEMETRY_WAITING_REASONS, TaskTrace,
    TaskTraceEntry, TelemetryExport, TelemetryExportFormat, TelemetryNonEventPruneReport,
    TelemetryPruneReport, TelemetryRetentionPolicy, TelemetryRetentionSchedule,
    TelemetryScheduleTickReport, TokenUsageByLabel, TraceCorrelation, TracePhase, TraceSource,
    UsageReport, WaitingReasonTotal, trace_phase_for_status, validate_task_trace,
    validate_telemetry_export, validate_telemetry_non_event_prune_report,
    validate_telemetry_prune_report, validate_telemetry_retention_policy,
    validate_telemetry_retention_schedule, validate_telemetry_schedule_tick_report,
    validate_usage_report,
};
use impkeeper_core::telemetry::{is_waiting_status, valid_telemetry_token};
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::TransactionBehavior;
use rusqlite::params;
use serde_json::Value;

use crate::db::{Database, load_task};
use crate::error::StorageError;
use crate::orchestrator::{column_exists, table_exists};
use crate::quota::validate_token;
use crate::telemetry::{CostEvidencePayload, parse_payload};

const REQUIRED_SCHEMA: &[(&str, &[&str])] = &[
    (
        "tasks",
        &[
            "task_id",
            "project_id",
            "status",
            "step",
            "version",
            "wait_reason",
            "updated_at",
            "resume_policy",
            "next_eligible_at",
            "attempt",
            "lease_epoch",
            "steering_version",
        ],
    ),
    (
        "events",
        &[
            "seq",
            "project_id",
            "task_id",
            "type",
            "payload_json",
            "state_version",
            "created_at",
        ],
    ),
    (
        "task_attempts",
        &[
            "project_id",
            "task_id",
            "attempt_number",
            "mode",
            "created_at",
            "ended_at",
        ],
    ),
    (
        "task_delegations",
        &[
            "project_id",
            "task_id",
            "slot",
            "attempt",
            "state",
            "started_at",
            "finished_at",
        ],
    ),
    (
        "delegation_receipts",
        &[
            "project_id",
            "task_id",
            "slot",
            "criterion_index",
            "evidence_id",
        ],
    ),
    (
        "checkpoint_delegation_links",
        &["project_id", "task_id", "checkpoint_version", "slot"],
    ),
    (
        "task_handovers",
        &[
            "project_id",
            "task_id",
            "handover_seq",
            "target_session",
            "recorded_at",
        ],
    ),
    (
        "step_outcomes",
        &[
            "project_id",
            "task_id",
            "attempt",
            "seq",
            "kind",
            "fingerprint",
            "recorded_at",
        ],
    ),
    (
        "context_cache_observations",
        &[
            "project_id",
            "task_id",
            "observation_seq",
            "label",
            "cache_read_tokens",
            "cache_write_tokens",
            "uncached_input_tokens",
            "estimated_input_tokens",
            "created_at",
        ],
    ),
    (
        "context_compression_signals",
        &[
            "project_id",
            "signal_seq",
            "task_id",
            "model",
            "action",
            "actor",
            "created_at",
            "cleared_at",
            "cleared_by",
        ],
    ),
    (
        "context_compression_saturations",
        &[
            "project_id",
            "marker_seq",
            "scope",
            "task_id",
            "model",
            "action",
            "actor",
            "created_at",
            "cleared_at",
            "cleared_by",
        ],
    ),
    (
        "route_selection_explanations",
        &[
            "project_id",
            "task_id",
            "seq",
            "selected_provider",
            "selected_model",
            "selected_effort",
            "effective_json",
            "recorded_at",
        ],
    ),
    (
        "failover_decisions",
        &[
            "project_id",
            "task_id",
            "seq",
            "selected_provider",
            "selected_model",
            "selected_effort",
            "route_mode",
            "recorded_at",
        ],
    ),
    (
        "extension_workflow_runs",
        &["project_id", "task_id", "extension_id", "version"],
    ),
    (
        "extension_worker_runs",
        &["project_id", "scope_kind", "scope_id", "outcome"],
    ),
    (
        "telemetry_retention_policies",
        &[
            "project_id",
            "max_event_age_seconds",
            "policy_version",
            "updated_at",
            "schema_version",
        ],
    ),
    (
        "telemetry_retention_schedules",
        &[
            "project_id",
            "task_id",
            "max_age_seconds",
            "interval_seconds",
            "next_due_at",
            "last_tick_at",
            "tick_count",
            "schedule_version",
            "updated_at",
            "schema_version",
        ],
    ),
    (
        "audit_log",
        &[
            "seq",
            "project_id",
            "actor",
            "action",
            "target",
            "outcome",
            "detail_json",
            "created_at",
            "prev_hash",
            "hash",
            "schema_version",
        ],
    ),
];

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

fn add_option(target: &mut Option<u64>, value: Option<u64>) -> Result<(), StorageError> {
    if let Some(value) = value {
        *target = Some(match *target {
            Some(current) => current
                .checked_add(value)
                .ok_or(StorageError::Quota("telemetry_overflow"))?,
            None => value,
        });
    }
    Ok(())
}

fn non_negative(value: Option<i64>) -> Result<Option<u64>, StorageError> {
    match value {
        None => Ok(None),
        Some(value) if value >= 0 => Ok(Some(value as u64)),
        Some(_) => payload_error(),
    }
}

pub(crate) fn require_telemetry_schema(conn: &Connection) -> Result<(), StorageError> {
    if !table_exists(conn, "schema_migrations")? {
        return Err(StorageError::Quota("telemetry_schema"));
    }
    let version: Option<i64> =
        conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get(0)
        })?;
    if version != Some(i64::from(DB_SCHEMA_VERSION)) {
        return Err(StorageError::Quota("telemetry_schema"));
    }
    for (table, columns) in REQUIRED_SCHEMA {
        if !table_exists(conn, table)? {
            return Err(StorageError::Quota("telemetry_schema"));
        }
        for column in *columns {
            if !column_exists(conn, table, column)? {
                return Err(StorageError::Quota("telemetry_schema"));
            }
        }
    }
    Ok(())
}

fn validate_identity(project_id: &str, task_id: &str) -> Result<(), StorageError> {
    validate_token("telemetry_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
    validate_token("telemetry_identity", task_id, MAX_QUOTA_TOKEN_CHARS)?;
    Ok(())
}

fn policy_error<T>() -> Result<T, StorageError> {
    Err(StorageError::Quota("telemetry_policy"))
}

/// Reads and fail-closed validates the stored retention policy row of one
/// project. Returns `None` when no row is stored and `telemetry_policy` for a
/// malformed or inconsistent row (including a non-`1` stored `schema_version`).
fn read_telemetry_retention_policy(
    conn: &Connection,
    project_id: &str,
) -> Result<Option<TelemetryRetentionPolicy>, StorageError> {
    let row = conn
        .query_row(
            "SELECT max_event_age_seconds, policy_version, updated_at, schema_version
             FROM telemetry_retention_policies WHERE project_id = ?1",
            params![project_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((max_event_age_seconds, policy_version, updated_at, schema_version)) = row else {
        return Ok(None);
    };
    if schema_version != 1 {
        return policy_error();
    }
    let max_event_age_seconds = u64::try_from(max_event_age_seconds).or_else(|_| policy_error())?;
    let policy_version = u64::try_from(policy_version).or_else(|_| policy_error())?;
    let policy = TelemetryRetentionPolicy {
        contract_version: TELEMETRY_CONTRACT_VERSION,
        project_id: project_id.to_string(),
        max_event_age_seconds,
        policy_version,
        updated_at,
    };
    validate_telemetry_retention_policy(&policy)
        .map_err(|_| StorageError::Quota("telemetry_policy"))?;
    Ok(Some(policy))
}

#[derive(Debug, Clone)]
struct RawEvent {
    seq: i64,
    event_type: EventType,
    payload_json: String,
    state_version: u32,
    created_at: i64,
}

#[derive(Debug, Clone)]
struct RawAttempt {
    attempt_number: u32,
    mode: String,
    created_at: i64,
    ended_at: Option<i64>,
}

#[derive(Debug, Clone)]
struct RawDelegation {
    slot: String,
    attempt: u32,
    state: String,
    started_at: i64,
    finished_at: Option<i64>,
}

#[derive(Debug, Clone)]
struct RawHandover {
    handover_seq: u32,
    target_session: String,
    recorded_at: i64,
}

#[derive(Debug, Clone)]
struct RawCacheObservation {
    observation_seq: u32,
    label: TelemetryLabel,
    cache_read_tokens: Option<u64>,
    cache_write_tokens: Option<u64>,
    uncached_input_tokens: Option<u64>,
    estimated_input_tokens: Option<u64>,
    created_at: i64,
}

#[derive(Debug, Clone)]
struct RawStepOutcome {
    attempt: u32,
    seq: i64,
    kind: String,
    fingerprint: String,
    recorded_at: i64,
}

#[derive(Debug, Clone)]
struct RawEffortRow {
    recorded_at: i64,
    source_rank: usize,
    seq: i64,
    selected_effort: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct Transition {
    seq: i64,
    at: i64,
    status: TaskStatus,
    reason_index: Option<usize>,
}

/// Status timeline. `complete` is true only when the retained timeline starts
/// at the task's `task_created` event; waiting time is `unknown` without a
/// complete timeline because pruned status transitions are not reconstructed.
struct Timeline {
    transitions: Vec<Transition>,
    complete: bool,
}

struct RawData {
    events: Vec<RawEvent>,
    attempts: Vec<RawAttempt>,
    delegations: Vec<RawDelegation>,
    handovers: Vec<RawHandover>,
    cache_observations: Vec<RawCacheObservation>,
    step_outcomes: Vec<RawStepOutcome>,
    efforts: Vec<RawEffortRow>,
    timeout_runs: u64,
    compression_signals: u64,
}

fn load_events(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Vec<RawEvent>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT seq, type, payload_json, state_version, created_at
         FROM events
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, i64>(4)?,
        ))
    })?;
    let mut events = Vec::new();
    for row in rows {
        let (seq, type_text, payload_json, state_version, created_at) = row?;
        // Events are ordered by `seq`. The effective-clock writers (wait,
        // failover, handover and quota-wait transitions) can stamp a later
        // event ahead of the raw clock of the next event while the forward
        // clock watermark is ahead, so a decreasing `created_at` is readable
        // telemetry, not corruption (ADR 0164). Sequence positivity and
        // non-negative timestamps stay fail-closed.
        if seq <= 0 || created_at < 0 {
            return payload_error();
        }
        let event_type = EventType::from_str(&type_text)
            .map_err(|_| StorageError::Quota("telemetry_payload"))?;
        let state_version =
            u32::try_from(state_version).map_err(|_| StorageError::Quota("telemetry_payload"))?;
        events.push(RawEvent {
            seq,
            event_type,
            payload_json,
            state_version,
            created_at,
        });
    }
    Ok(events)
}

fn load_attempts(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Vec<RawAttempt>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT attempt_number, mode, created_at, ended_at
         FROM task_attempts
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY attempt_number ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, Option<i64>>(3)?,
        ))
    })?;
    let mut attempts = Vec::new();
    for row in rows {
        let (number, mode, created_at, ended_at) = row?;
        let attempt_number =
            u32::try_from(number).map_err(|_| StorageError::Quota("telemetry_payload"))?;
        if attempt_number == 0
            || !matches!(mode.as_str(), "initial" | "retry" | "restart" | "handover")
        {
            return payload_error();
        }
        // A handover attempt is opened on the effective clock (apply_failover)
        // and closed on the raw clock (finish_task), so `ended_at` can precede
        // `created_at` while the forward-only watermark is ahead (ADR 0164).
        // Negative timestamps stay fail-closed.
        if created_at < 0 || ended_at.is_some_and(|ended| ended < 0) {
            return payload_error();
        }
        attempts.push(RawAttempt {
            attempt_number,
            mode,
            created_at,
            ended_at,
        });
    }
    Ok(attempts)
}

fn load_delegations(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Vec<RawDelegation>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT slot, attempt, state, started_at, finished_at
         FROM task_delegations
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY started_at ASC, slot ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, Option<i64>>(4)?,
        ))
    })?;
    let mut delegations = Vec::new();
    for row in rows {
        let (slot, attempt, state, started_at, finished_at) = row?;
        let attempt =
            u32::try_from(attempt).map_err(|_| StorageError::Quota("telemetry_payload"))?;
        if attempt == 0
            || !valid_telemetry_token(&slot, MAX_TELEMETRY_DELEGATION_SLOT_CHARS)
            || !matches!(
                state.as_str(),
                "started" | "verified" | "required_failed" | "optional_failed"
            )
        {
            return payload_error();
        }
        let started = state == "started";
        if started != finished_at.is_none() {
            return payload_error();
        }
        if started_at < 0 || finished_at.is_some_and(|finished| finished < started_at) {
            return payload_error();
        }
        delegations.push(RawDelegation {
            slot,
            attempt,
            state,
            started_at,
            finished_at,
        });
    }
    Ok(delegations)
}

fn load_handovers(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Vec<RawHandover>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT handover_seq, target_session, recorded_at
         FROM task_handovers
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY handover_seq ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    let mut handovers = Vec::new();
    for row in rows {
        let (seq, target_session, recorded_at) = row?;
        let handover_seq =
            u32::try_from(seq).map_err(|_| StorageError::Quota("telemetry_payload"))?;
        if handover_seq == 0
            || recorded_at < 0
            || !valid_telemetry_token(&target_session, MAX_TELEMETRY_CORRELATION_CHARS)
        {
            return payload_error();
        }
        handovers.push(RawHandover {
            handover_seq,
            target_session,
            recorded_at,
        });
    }
    Ok(handovers)
}

fn load_cache_observations(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Vec<RawCacheObservation>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT observation_seq, label, cache_read_tokens, cache_write_tokens,
                uncached_input_tokens, estimated_input_tokens, created_at
         FROM context_cache_observations
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY observation_seq ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<i64>>(2)?,
            row.get::<_, Option<i64>>(3)?,
            row.get::<_, Option<i64>>(4)?,
            row.get::<_, Option<i64>>(5)?,
            row.get::<_, i64>(6)?,
        ))
    })?;
    let mut observations = Vec::new();
    for row in rows {
        let (seq, label, cache_read, cache_write, uncached, estimated, created_at) = row?;
        let observation_seq =
            u32::try_from(seq).map_err(|_| StorageError::Quota("telemetry_payload"))?;
        let label = match label.as_str() {
            "provider_reported" => TelemetryLabel::ProviderReported,
            "estimated" => TelemetryLabel::Estimated,
            _ => return payload_error(),
        };
        let observations_row = RawCacheObservation {
            observation_seq,
            label,
            cache_read_tokens: non_negative(cache_read)?,
            cache_write_tokens: non_negative(cache_write)?,
            uncached_input_tokens: non_negative(uncached)?,
            estimated_input_tokens: non_negative(estimated)?,
            created_at,
        };
        let consistent = match label {
            TelemetryLabel::ProviderReported => {
                observations_row.cache_read_tokens.is_some()
                    && observations_row.cache_write_tokens.is_some()
                    && observations_row.uncached_input_tokens.is_some()
                    && observations_row.estimated_input_tokens.is_none()
            }
            TelemetryLabel::Estimated => {
                observations_row.cache_read_tokens.is_none()
                    && observations_row.cache_write_tokens.is_none()
                    && observations_row.uncached_input_tokens.is_none()
                    && observations_row
                        .estimated_input_tokens
                        .is_some_and(|value| value > 0)
            }
            _ => false,
        };
        if observation_seq == 0 || created_at < 0 || !consistent {
            return payload_error();
        }
        observations.push(observations_row);
    }
    Ok(observations)
}

fn load_step_outcomes(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Vec<RawStepOutcome>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT attempt, seq, kind, fingerprint, recorded_at
         FROM step_outcomes
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
        ))
    })?;
    let mut outcomes = Vec::new();
    for row in rows {
        let (attempt, seq, kind, fingerprint, recorded_at) = row?;
        let attempt =
            u32::try_from(attempt).map_err(|_| StorageError::Quota("telemetry_payload"))?;
        if attempt == 0
            || seq <= 0
            || recorded_at < 0
            || !TELEMETRY_STEP_KINDS.contains(&kind.as_str())
            || !valid_telemetry_token(&fingerprint, MAX_TELEMETRY_CORRELATION_CHARS)
        {
            return payload_error();
        }
        outcomes.push(RawStepOutcome {
            attempt,
            seq,
            kind,
            fingerprint,
            recorded_at,
        });
    }
    Ok(outcomes)
}

fn load_efforts(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Vec<RawEffortRow>, StorageError> {
    let mut efforts = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT seq, selected_effort, recorded_at
         FROM route_selection_explanations
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (seq, selected_effort, recorded_at) = row?;
        validate_effort_row(seq, selected_effort.as_deref(), recorded_at)?;
        efforts.push(RawEffortRow {
            recorded_at,
            source_rank: 0,
            seq,
            selected_effort,
        });
    }
    let mut stmt = conn.prepare(
        "SELECT seq, selected_effort, recorded_at
         FROM failover_decisions
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (seq, selected_effort, recorded_at) = row?;
        validate_effort_row(seq, selected_effort.as_deref(), recorded_at)?;
        efforts.push(RawEffortRow {
            recorded_at,
            source_rank: 1,
            seq,
            selected_effort,
        });
    }
    Ok(efforts)
}

fn validate_effort_row(
    seq: i64,
    selected_effort: Option<&str>,
    recorded_at: i64,
) -> Result<(), StorageError> {
    if seq <= 0 || recorded_at < 0 {
        return payload_error();
    }
    if let Some(effort) = selected_effort
        && !valid_telemetry_token(effort, MAX_TELEMETRY_CORRELATION_CHARS)
    {
        return payload_error();
    }
    Ok(())
}

fn load_timeout_runs(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<u64, StorageError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM extension_worker_runs
         WHERE project_id = ?1 AND scope_kind = 'task' AND scope_id = ?2
           AND outcome = 'timeout'",
        params![project_id, task_id],
        |row| row.get(0),
    )?;
    u64::try_from(count).map_err(|_| StorageError::Quota("telemetry_payload"))
}

fn load_raw_data(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<RawData, StorageError> {
    Ok(RawData {
        events: load_events(conn, project_id, task_id)?,
        attempts: load_attempts(conn, project_id, task_id)?,
        delegations: load_delegations(conn, project_id, task_id)?,
        handovers: load_handovers(conn, project_id, task_id)?,
        cache_observations: load_cache_observations(conn, project_id, task_id)?,
        step_outcomes: load_step_outcomes(conn, project_id, task_id)?,
        efforts: load_efforts(conn, project_id, task_id)?,
        timeout_runs: load_timeout_runs(conn, project_id, task_id)?,
        compression_signals: load_compression_signals(conn, project_id, task_id)?,
    })
}

/// Active compatibility signals of the task's project plus the active
/// saturation markers applying to the task (project scope and its own task
/// scope). Count only: model, action and actor never leave this query.
fn load_compression_signals(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<u64, StorageError> {
    let count: i64 = conn.query_row(
        "SELECT (SELECT COUNT(*) FROM context_compression_signals
                  WHERE project_id = ?1 AND cleared_at IS NULL)
              + (SELECT COUNT(*) FROM context_compression_saturations
                  WHERE project_id = ?1 AND cleared_at IS NULL
                    AND (scope = 'project' OR task_id = ?2))",
        params![project_id, task_id],
        |row| row.get(0),
    )?;
    u64::try_from(count).map_err(|_| StorageError::Quota("telemetry_payload"))
}

pub(crate) fn parse_status_payload(
    payload_json: &str,
) -> Result<(TaskStatus, Option<String>), StorageError> {
    let value: Value =
        serde_json::from_str(payload_json).map_err(|_| StorageError::Quota("telemetry_payload"))?;
    let object = value
        .as_object()
        .ok_or(StorageError::Quota("telemetry_payload"))?;
    let to = object
        .get("to")
        .and_then(Value::as_str)
        .ok_or(StorageError::Quota("telemetry_payload"))?;
    let status = TaskStatus::from_str(to).map_err(|_| StorageError::Quota("telemetry_payload"))?;
    let reason = match object.get("reason") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => {
            if !valid_telemetry_token(text, MAX_QUOTA_TOKEN_CHARS) {
                return payload_error();
            }
            Some(text.clone())
        }
        Some(_) => return payload_error(),
    };
    Ok((status, reason))
}

fn wait_reason_index(
    status: TaskStatus,
    payload_reason: Option<&str>,
) -> Result<Option<usize>, StorageError> {
    let reason = match status {
        TaskStatus::Waiting => {
            let Some(text) = payload_reason else {
                return payload_error();
            };
            match WaitReason::from_str(text) {
                Ok(reason) => reason.as_str(),
                Err(_) => return payload_error(),
            }
        }
        TaskStatus::WaitingForApproval => "approval",
        TaskStatus::WaitingForQuota => "quota",
        TaskStatus::Paused => "paused",
        TaskStatus::Blocked => "blocked",
        TaskStatus::Retrying => "retry",
        _ => return Ok(None),
    };
    TELEMETRY_WAITING_REASONS
        .iter()
        .position(|candidate| *candidate == reason)
        .map(Some)
        .ok_or(StorageError::Quota("telemetry_payload"))
}

fn build_transitions(data: &RawData) -> Result<Timeline, StorageError> {
    let mut transitions: Vec<Transition> = Vec::new();
    let mut created = false;
    for event in &data.events {
        if event.created_at < 0 {
            return payload_error();
        }
        match event.event_type {
            EventType::TaskCreated => {
                if created || !transitions.is_empty() {
                    return payload_error();
                }
                created = true;
                transitions.push(Transition {
                    seq: event.seq,
                    at: event.created_at,
                    status: TaskStatus::Queued,
                    reason_index: None,
                });
            }
            EventType::TaskStatusChanged => {
                let (status, reason) = parse_status_payload(&event.payload_json)?;
                let reason_index = wait_reason_index(status, reason.as_deref())?;
                // Sequence order is authoritative; a watermark-ahead effective
                // stamp on an earlier transition can exceed the next one
                // (ADR 0164). Negative timestamps were refused on load.
                transitions.push(Transition {
                    seq: event.seq,
                    at: event.created_at,
                    status,
                    reason_index,
                });
            }
            _ => {}
        }
    }
    Ok(Timeline {
        complete: created,
        transitions,
    })
}

fn phase_for_event(timeline: &Timeline, event: &RawEvent) -> TracePhase {
    if event.event_type == EventType::TaskStatusChanged {
        if let Some(transition) = timeline
            .transitions
            .iter()
            .find(|transition| transition.seq == event.seq)
        {
            return trace_phase_for_status(transition.status);
        }
        if let Ok((status, _)) = parse_status_payload(&event.payload_json) {
            return trace_phase_for_status(status);
        }
    }
    if event.event_type == EventType::TaskCreated {
        return TracePhase::Queue;
    }
    timeline
        .transitions
        .iter()
        .rev()
        .find(|transition| transition.seq <= event.seq)
        .map(|transition| trace_phase_for_status(transition.status))
        .unwrap_or(TracePhase::Queue)
}

fn phase_for_time(timeline: &Timeline, at: i64) -> TracePhase {
    timeline
        .transitions
        .iter()
        .rev()
        .find(|transition| transition.at <= at)
        .map(|transition| trace_phase_for_status(transition.status))
        .unwrap_or(TracePhase::Queue)
}

fn attempt_for_time(attempts: &[RawAttempt], at: i64) -> Option<u32> {
    attempts
        .iter()
        .filter(|attempt| attempt.created_at <= at)
        .map(|attempt| attempt.attempt_number)
        .max()
}

fn session_for_time(handovers: &[RawHandover], at: i64) -> Option<String> {
    handovers
        .iter()
        .filter(|handover| handover.recorded_at <= at)
        .max_by_key(|handover| (handover.recorded_at, handover.handover_seq))
        .map(|handover| handover.target_session.clone())
}

fn correlation(
    project_id: &str,
    task_id: &str,
    attempt: Option<u32>,
    session: Option<String>,
    phase: TracePhase,
    tool: Option<String>,
    subagent: Option<String>,
) -> TraceCorrelation {
    TraceCorrelation {
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        attempt,
        session,
        phase,
        request: None,
        tool,
        subagent,
        workflow: None,
    }
}

struct DraftEntry {
    recorded_at: i64,
    rank: usize,
    tie: i64,
    tie_text: String,
    source: TraceSource,
    source_ref: String,
    kind: String,
    label: TelemetryLabel,
    state_version: Option<u32>,
    correlation: TraceCorrelation,
}

fn build_draft_entries(
    project_id: &str,
    task_id: &str,
    data: &RawData,
    timeline: &Timeline,
) -> Vec<DraftEntry> {
    let mut drafts = Vec::new();
    for event in &data.events {
        drafts.push(DraftEntry {
            recorded_at: event.created_at,
            rank: TraceSource::Event.rank(),
            tie: event.seq,
            tie_text: String::new(),
            source: TraceSource::Event,
            source_ref: format!("event:{}", event.seq),
            kind: event.event_type.as_str().to_string(),
            label: TelemetryLabel::Measured,
            state_version: Some(event.state_version),
            correlation: correlation(
                project_id,
                task_id,
                attempt_for_time(&data.attempts, event.created_at),
                session_for_time(&data.handovers, event.created_at),
                phase_for_event(timeline, event),
                None,
                None,
            ),
        });
    }
    for attempt in &data.attempts {
        drafts.push(DraftEntry {
            recorded_at: attempt.created_at,
            rank: TraceSource::Attempt.rank(),
            tie: i64::from(attempt.attempt_number) * 2 - 1,
            tie_text: String::new(),
            source: TraceSource::Attempt,
            source_ref: format!("attempt:{}:opened", attempt.attempt_number),
            kind: "attempt_opened".to_string(),
            label: TelemetryLabel::Measured,
            state_version: None,
            correlation: correlation(
                project_id,
                task_id,
                Some(attempt.attempt_number),
                session_for_time(&data.handovers, attempt.created_at),
                phase_for_time(timeline, attempt.created_at),
                None,
                None,
            ),
        });
        if let Some(ended_at) = attempt.ended_at {
            drafts.push(DraftEntry {
                recorded_at: ended_at,
                rank: TraceSource::Attempt.rank(),
                tie: i64::from(attempt.attempt_number) * 2,
                tie_text: String::new(),
                source: TraceSource::Attempt,
                source_ref: format!("attempt:{}:closed", attempt.attempt_number),
                kind: "attempt_closed".to_string(),
                label: TelemetryLabel::Measured,
                state_version: None,
                correlation: correlation(
                    project_id,
                    task_id,
                    Some(attempt.attempt_number),
                    session_for_time(&data.handovers, ended_at),
                    phase_for_time(timeline, ended_at),
                    None,
                    None,
                ),
            });
        }
    }
    for delegation in &data.delegations {
        drafts.push(DraftEntry {
            recorded_at: delegation.started_at,
            rank: TraceSource::Delegation.rank(),
            tie: 0,
            tie_text: delegation.slot.clone(),
            source: TraceSource::Delegation,
            source_ref: format!("subagent:{}:started", delegation.slot),
            kind: "subagent_started".to_string(),
            label: TelemetryLabel::Measured,
            state_version: None,
            correlation: correlation(
                project_id,
                task_id,
                Some(delegation.attempt),
                session_for_time(&data.handovers, delegation.started_at),
                phase_for_time(timeline, delegation.started_at),
                None,
                Some(delegation.slot.clone()),
            ),
        });
        if let Some(finished_at) = delegation.finished_at {
            drafts.push(DraftEntry {
                recorded_at: finished_at,
                rank: TraceSource::Delegation.rank(),
                tie: 1,
                tie_text: delegation.slot.clone(),
                source: TraceSource::Delegation,
                source_ref: format!("subagent:{}:finished", delegation.slot),
                kind: "subagent_finished".to_string(),
                label: TelemetryLabel::Measured,
                state_version: None,
                correlation: correlation(
                    project_id,
                    task_id,
                    Some(delegation.attempt),
                    session_for_time(&data.handovers, finished_at),
                    phase_for_time(timeline, finished_at),
                    None,
                    Some(delegation.slot.clone()),
                ),
            });
        }
    }
    for observation in &data.cache_observations {
        drafts.push(DraftEntry {
            recorded_at: observation.created_at,
            rank: TraceSource::CacheObservation.rank(),
            tie: i64::from(observation.observation_seq),
            tie_text: String::new(),
            source: TraceSource::CacheObservation,
            source_ref: format!("cache:{}", observation.observation_seq),
            kind: "cache_observation".to_string(),
            label: observation.label,
            state_version: None,
            correlation: correlation(
                project_id,
                task_id,
                attempt_for_time(&data.attempts, observation.created_at),
                session_for_time(&data.handovers, observation.created_at),
                phase_for_time(timeline, observation.created_at),
                None,
                None,
            ),
        });
    }
    for outcome in &data.step_outcomes {
        drafts.push(DraftEntry {
            recorded_at: outcome.recorded_at,
            rank: TraceSource::StepOutcome.rank(),
            tie: outcome.seq,
            tie_text: String::new(),
            source: TraceSource::StepOutcome,
            source_ref: format!("step:{}:{}", outcome.attempt, outcome.seq),
            kind: outcome.kind.clone(),
            label: TelemetryLabel::Measured,
            state_version: None,
            correlation: correlation(
                project_id,
                task_id,
                Some(outcome.attempt),
                session_for_time(&data.handovers, outcome.recorded_at),
                phase_for_time(timeline, outcome.recorded_at),
                (outcome.kind == "tool_call").then(|| outcome.fingerprint.clone()),
                None,
            ),
        });
    }
    drafts.sort_by(|left, right| {
        (
            left.recorded_at,
            left.rank,
            left.tie,
            left.tie_text.as_str(),
        )
            .cmp(&(
                right.recorded_at,
                right.rank,
                right.tie,
                right.tie_text.as_str(),
            ))
    });
    drafts
}

fn latest_timestamp(data: &RawData) -> Result<Option<i64>, StorageError> {
    let mut latest: Option<i64> = None;
    let mut consider = |at: i64| -> Result<(), StorageError> {
        if at < 0 {
            return payload_error();
        }
        latest = Some(latest.map_or(at, |current| current.max(at)));
        Ok(())
    };
    for event in &data.events {
        consider(event.created_at)?;
    }
    for attempt in &data.attempts {
        consider(attempt.created_at)?;
        if let Some(ended_at) = attempt.ended_at {
            consider(ended_at)?;
        }
    }
    for delegation in &data.delegations {
        consider(delegation.started_at)?;
        if let Some(finished_at) = delegation.finished_at {
            consider(finished_at)?;
        }
    }
    for observation in &data.cache_observations {
        consider(observation.created_at)?;
    }
    for outcome in &data.step_outcomes {
        consider(outcome.recorded_at)?;
    }
    for handover in &data.handovers {
        consider(handover.recorded_at)?;
    }
    Ok(latest)
}

fn timestamps_for_elapsed(data: &RawData) -> Result<Vec<i64>, StorageError> {
    let mut times = Vec::new();
    let mut push = |at: i64| -> Result<(), StorageError> {
        if at < 0 {
            return payload_error();
        }
        times.push(at);
        Ok(())
    };
    for event in &data.events {
        push(event.created_at)?;
    }
    for attempt in &data.attempts {
        push(attempt.created_at)?;
        if let Some(ended_at) = attempt.ended_at {
            push(ended_at)?;
        }
    }
    for delegation in &data.delegations {
        push(delegation.started_at)?;
        if let Some(finished_at) = delegation.finished_at {
            push(finished_at)?;
        }
    }
    for observation in &data.cache_observations {
        push(observation.created_at)?;
    }
    for outcome in &data.step_outcomes {
        push(outcome.recorded_at)?;
    }
    for handover in &data.handovers {
        push(handover.recorded_at)?;
    }
    Ok(times)
}

fn label_index(label: TelemetryLabel) -> usize {
    TELEMETRY_LABEL_ORDER
        .iter()
        .position(|candidate| *candidate == label)
        .unwrap_or(TELEMETRY_LABEL_ORDER.len() - 1)
}

fn build_report(
    project_id: &str,
    task_id: &str,
    data: &RawData,
    timeline: &Timeline,
) -> Result<UsageReport, StorageError> {
    // Validate every stored cost evidence payload before any accumulation so a
    // malformed row always reports `telemetry_payload` ahead of `telemetry_overflow`.
    let mut cost_payloads: Vec<CostEvidencePayload> = Vec::new();
    for event in &data.events {
        if event.event_type == EventType::CostEvidenceRecorded {
            cost_payloads.push(parse_payload(&event.payload_json)?);
        }
    }

    // Elapsed span over every retained timestamp.
    let times = timestamps_for_elapsed(data)?;
    let elapsed_seconds = match (times.iter().min(), times.iter().max()) {
        (Some(earliest), Some(latest)) if *latest >= *earliest => {
            LabelledCount::calculated((*latest - *earliest) as u64)
        }
        (Some(_), Some(_)) => return payload_error(),
        _ => LabelledCount::unknown(),
    };
    let last_at = latest_timestamp(data)?;

    // Waiting intervals and reasons from the status timeline.
    let mut waiting_by_reason = vec![
        WaitingReasonTotal {
            reason: String::new(),
            seconds: LabelledCount::unknown(),
        };
        TELEMETRY_WAITING_REASONS.len()
    ];
    let waiting_seconds;
    if !timeline.complete {
        waiting_seconds = LabelledCount::unknown();
        for (index, reason) in TELEMETRY_WAITING_REASONS.iter().enumerate() {
            waiting_by_reason[index].reason = (*reason).to_string();
        }
    } else {
        let transitions = &timeline.transitions;
        let end = last_at.ok_or(StorageError::Quota("telemetry_payload"))?;
        let mut totals = [0u64; 10];
        // Effective timeline: raise each transition to the running maximum
        // timestamp in sequence order. An effective-clock stamp ahead of later
        // raw-clock stamps would otherwise create overlapping waiting intervals
        // (ADR 0164). Intervals never overlap and a transition below the
        // running maximum closes its predecessor at zero seconds.
        let mut envelope = transitions.first().map_or(end, |transition| transition.at);
        for (index, transition) in transitions.iter().enumerate() {
            envelope = envelope.max(transition.at);
            let next_at = transitions.get(index + 1).map_or(end, |next| next.at);
            let close = next_at.max(envelope);
            let duration = close - envelope;
            if is_waiting_status(transition.status) {
                let reason_index = transition
                    .reason_index
                    .ok_or(StorageError::Quota("telemetry_payload"))?;
                checked_add(&mut totals[reason_index], duration as u64)?;
            }
        }
        let mut total = 0u64;
        for (index, reason) in TELEMETRY_WAITING_REASONS.iter().enumerate() {
            checked_add(&mut total, totals[index])?;
            waiting_by_reason[index] = WaitingReasonTotal {
                reason: (*reason).to_string(),
                seconds: LabelledCount::calculated(totals[index]),
            };
        }
        waiting_seconds = LabelledCount::calculated(total);
    }

    // Token and cost evidence: strict 16-key payloads were all validated above.
    let mut token_totals = [TelemetryTokens::default(); 5];
    let mut token_records = [0u64; 5];
    let mut cost_records = [0u64; 5];
    let mut cost_buckets: BTreeMap<(String, String, usize), (u64, u64)> = BTreeMap::new();
    for payload in &cost_payloads {
        let token_index = label_index(payload.token_label);
        checked_add(&mut token_records[token_index], 1)?;
        add_option(
            &mut token_totals[token_index].input_tokens,
            payload.input_tokens,
        )?;
        add_option(
            &mut token_totals[token_index].output_tokens,
            payload.output_tokens,
        )?;
        add_option(
            &mut token_totals[token_index].reasoning_tokens,
            payload.reasoning_tokens,
        )?;
        add_option(
            &mut token_totals[token_index].cache_read_tokens,
            payload.cache_read_tokens,
        )?;
        add_option(
            &mut token_totals[token_index].cache_write_tokens,
            payload.cache_write_tokens,
        )?;
        add_option(
            &mut token_totals[token_index].uncached_tokens,
            payload.uncached_tokens,
        )?;
        let cost_index = label_index(payload.cost_label);
        checked_add(&mut cost_records[cost_index], 1)?;
        if payload.cost_label == TelemetryLabel::Unknown {
            continue;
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
        let entry = cost_buckets
            .entry((currency, version, cost_index))
            .or_insert((0, 0));
        checked_add(&mut entry.0, 1)?;
        checked_add(&mut entry.1, cost)?;
    }
    if cost_buckets.len() > MAX_TELEMETRY_COST_BUCKETS {
        return overflow();
    }
    let buckets = cost_buckets
        .into_iter()
        .map(
            |((currency, pricing_snapshot_version, rank), (records, cost_micros))| {
                CostUsageBucket {
                    currency,
                    pricing_snapshot_version,
                    label: TELEMETRY_LABEL_ORDER[rank],
                    records,
                    cost_micros,
                }
            },
        )
        .collect();
    let records_by_label = TELEMETRY_LABEL_ORDER
        .iter()
        .enumerate()
        .map(|(index, label)| LabelRecordCount {
            label: *label,
            records: cost_records[index],
        })
        .collect();

    // Context cache observations of the task, per label.
    let mut cache_rows = TELEMETRY_CACHE_LABELS
        .iter()
        .map(|label| CacheUsageByLabel {
            label: *label,
            records: 0,
            cache_read_tokens: None,
            cache_write_tokens: None,
            uncached_input_tokens: None,
            estimated_input_tokens: None,
        })
        .collect::<Vec<_>>();
    for observation in &data.cache_observations {
        let index = if observation.label == TelemetryLabel::ProviderReported {
            0
        } else {
            1
        };
        let row = &mut cache_rows[index];
        checked_add(&mut row.records, 1)?;
        add_option(&mut row.cache_read_tokens, observation.cache_read_tokens)?;
        add_option(&mut row.cache_write_tokens, observation.cache_write_tokens)?;
        add_option(
            &mut row.uncached_input_tokens,
            observation.uncached_input_tokens,
        )?;
        add_option(
            &mut row.estimated_input_tokens,
            observation.estimated_input_tokens,
        )?;
    }
    let cache_hit_rate_percent = if cache_rows[0].records == 0 {
        LabelledCount::unknown()
    } else {
        let cache_read = cache_rows[0]
            .cache_read_tokens
            .ok_or(StorageError::Quota("telemetry_payload"))?;
        let uncached = cache_rows[0]
            .uncached_input_tokens
            .ok_or(StorageError::Quota("telemetry_payload"))?;
        let denominator = cache_read
            .checked_add(uncached)
            .ok_or(StorageError::Quota("telemetry_overflow"))?;
        if denominator == 0 {
            LabelledCount::unknown()
        } else {
            let rate = (u128::from(cache_read) * 100) / u128::from(denominator);
            let rate =
                u64::try_from(rate).map_err(|_| StorageError::Quota("telemetry_overflow"))?;
            LabelledCount::calculated(rate)
        }
    };

    // Effective effort: latest recorded non-null selected effort.
    let mut effort_rows = data.efforts.clone();
    effort_rows.sort_by_key(|row| (row.recorded_at, row.source_rank, row.seq));
    let mut effective_effort = LabelledText::unknown();
    for row in &effort_rows {
        if let Some(effort) = &row.selected_effort {
            if !valid_telemetry_token(effort, MAX_TELEMETRY_CORRELATION_CHARS) {
                return payload_error();
            }
            effective_effort = LabelledText::measured(effort.clone());
        }
    }

    // Event-derived counts.
    let mut checkpoints = 0u64;
    let mut rotations = 0u64;
    let mut failovers = 0u64;
    let mut confirmed_effects = 0u64;
    let mut rejected_effects = 0u64;
    let mut uncertain_effects = 0u64;
    let mut effect_prepared = 0u64;
    let mut effect_dispatched = 0u64;
    let mut effect_results = 0u64;
    let mut restart_recoveries = 0u64;
    for event in &data.events {
        match event.event_type {
            EventType::CheckpointSaved => checked_add(&mut checkpoints, 1)?,
            EventType::ContextRotated => checked_add(&mut rotations, 1)?,
            EventType::FailoverDecisionRecorded => checked_add(&mut failovers, 1)?,
            EventType::EffectPrepared => checked_add(&mut effect_prepared, 1)?,
            EventType::EffectDispatched => checked_add(&mut effect_dispatched, 1)?,
            EventType::EffectConfirmed => {
                checked_add(&mut confirmed_effects, 1)?;
                checked_add(&mut effect_results, 1)?;
            }
            EventType::EffectRejected => {
                checked_add(&mut rejected_effects, 1)?;
                checked_add(&mut effect_results, 1)?;
            }
            EventType::EffectUncertain => {
                checked_add(&mut uncertain_effects, 1)?;
                checked_add(&mut effect_results, 1)?;
            }
            EventType::EffectReconciled | EventType::EffectCompensated => {
                checked_add(&mut effect_results, 1)?
            }
            EventType::RestartRecoveryRecorded => checked_add(&mut restart_recoveries, 1)?,
            _ => {}
        }
    }

    // Attempt partition: every attempt has exactly one mode, so the four mode
    // counts sum to `attempts` and no attempt is counted twice.
    let step_attempts: BTreeSet<u32> = data
        .step_outcomes
        .iter()
        .map(|outcome| outcome.attempt)
        .collect();
    let mut attempts = 0u64;
    let mut initial_attempts = 0u64;
    let mut retries = 0u64;
    let mut restarts = 0u64;
    let mut handover_attempts = 0u64;
    let mut attempts_without_close = 0u64;
    let mut attempts_without_step = 0u64;
    for attempt in &data.attempts {
        checked_add(&mut attempts, 1)?;
        match attempt.mode.as_str() {
            "initial" => checked_add(&mut initial_attempts, 1)?,
            "retry" => checked_add(&mut retries, 1)?,
            "restart" => checked_add(&mut restarts, 1)?,
            "handover" => checked_add(&mut handover_attempts, 1)?,
            _ => {}
        }
        if attempt.ended_at.is_none() {
            checked_add(&mut attempts_without_close, 1)?;
        }
        if !step_attempts.contains(&attempt.attempt_number) {
            checked_add(&mut attempts_without_step, 1)?;
        }
    }
    let handover_records = u64::try_from(data.handovers.len())
        .map_err(|_| StorageError::Quota("telemetry_overflow"))?;
    let mut retrying_transitions = 0u64;
    for transition in &timeline.transitions {
        if transition.status == TaskStatus::Retrying {
            checked_add(&mut retrying_transitions, 1)?;
        }
    }

    // Step outcome counts (kinds were validated on load).
    let mut tool_calls = 0u64;
    let mut errors = 0u64;
    let mut compressions = 0u64;
    for outcome in &data.step_outcomes {
        match outcome.kind.as_str() {
            "tool_call" => checked_add(&mut tool_calls, 1)?,
            "failure" => checked_add(&mut errors, 1)?,
            "compression" => checked_add(&mut compressions, 1)?,
            _ => {}
        }
    }

    // Subagent spans and aggregate/parallel seconds.
    let mut subagent_spans = 0u64;
    let mut subagent_open = 0u64;
    let mut intervals: Vec<(i64, i64)> = Vec::new();
    for delegation in &data.delegations {
        checked_add(&mut subagent_spans, 1)?;
        if delegation.state == "started" {
            checked_add(&mut subagent_open, 1)?;
        }
        if let Some(finished_at) = delegation.finished_at {
            intervals.push((delegation.started_at, finished_at));
        }
    }
    let (subagent_aggregate_seconds, subagent_parallel_seconds) = if intervals.is_empty() {
        (LabelledCount::unknown(), LabelledCount::unknown())
    } else {
        let mut aggregate = 0u64;
        for (start, end) in &intervals {
            checked_add(&mut aggregate, (*end - *start) as u64)?;
        }
        intervals.sort_unstable();
        let mut parallel = 0u64;
        let mut current_start = intervals[0].0;
        let mut current_end = intervals[0].1;
        for (start, end) in intervals.iter().skip(1) {
            if *start > current_end {
                checked_add(&mut parallel, (current_end - current_start) as u64)?;
                current_start = *start;
                current_end = *end;
            } else {
                current_end = current_end.max(*end);
            }
        }
        checked_add(&mut parallel, (current_end - current_start) as u64)?;
        (
            LabelledCount::calculated(aggregate),
            LabelledCount::calculated(parallel),
        )
    };

    let task_outcome = match timeline.transitions.last() {
        Some(transition) if transition.status.is_terminal() => {
            LabelledText::measured(transition.status.as_str())
        }
        _ => LabelledText::unknown(),
    };

    let token_rows = TELEMETRY_LABEL_ORDER
        .iter()
        .enumerate()
        .map(|(index, label)| {
            TokenUsageByLabel::from_totals(*label, token_records[index], &token_totals[index])
        })
        .collect();

    // Missing evidence: count-only flags where expected evidence is absent.
    // Effect results include explicitly uncertain outcomes; reconciled and
    // compensated results also resolve a started effect.
    let effect_without_result = effect_prepared
        .max(effect_dispatched)
        .saturating_sub(effect_results);
    let missing_counts = [
        attempts_without_close,
        attempts_without_step,
        effect_without_result,
        handover_attempts.saturating_sub(handover_records),
        handover_records.saturating_sub(handover_attempts),
        u64::from(task_outcome.label == TelemetryLabel::Unknown),
    ];
    let missing_evidence = TELEMETRY_MISSING_EVIDENCE_FLAGS
        .iter()
        .zip(missing_counts)
        .map(|(flag, count)| MissingEvidenceRow {
            flag: (*flag).to_string(),
            count: LabelledCount::calculated(count),
        })
        .collect();

    let retry_reconciliation = RetryReconciliation {
        attempts: LabelledCount::calculated(attempts),
        initial_attempts: LabelledCount::calculated(initial_attempts),
        retry_attempts: LabelledCount::calculated(retries),
        restart_attempts: LabelledCount::calculated(restarts),
        handover_attempts: LabelledCount::calculated(handover_attempts),
        handover_records: LabelledCount::calculated(handover_records),
        failover_decisions: LabelledCount::calculated(failovers),
        failure_outcomes: LabelledCount::calculated(errors),
        restart_recoveries: LabelledCount::calculated(restart_recoveries),
        retrying_transitions: LabelledCount::calculated(retrying_transitions),
    };

    let report = UsageReport {
        contract_version: TELEMETRY_CONTRACT_VERSION,
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        elapsed_seconds,
        waiting_seconds,
        waiting_by_reason,
        token_totals: token_rows,
        cache_observations: cache_rows,
        cache_hit_rate_percent,
        requested_effort: LabelledText::unknown(),
        effective_effort,
        cost: CostUsageReport {
            buckets,
            records_by_label,
        },
        task_outcome,
        attempts: LabelledCount::calculated(attempts),
        retries: LabelledCount::calculated(retries),
        restarts: LabelledCount::calculated(restarts),
        tool_calls: LabelledCount::calculated(tool_calls),
        errors: LabelledCount::calculated(errors),
        timeouts: LabelledCount::calculated(data.timeout_runs),
        compressions: LabelledCount::calculated(compressions),
        compression_signals: LabelledCount::calculated(data.compression_signals),
        checkpoints: LabelledCount::calculated(checkpoints),
        rotations: LabelledCount::calculated(rotations),
        failovers: LabelledCount::calculated(failovers),
        confirmed_effects: LabelledCount::calculated(confirmed_effects),
        rejected_effects: LabelledCount::calculated(rejected_effects),
        uncertain_effects: LabelledCount::calculated(uncertain_effects),
        subagent_spans: LabelledCount::calculated(subagent_spans),
        subagent_open: LabelledCount::calculated(subagent_open),
        subagent_aggregate_seconds,
        subagent_parallel_seconds,
        missing_evidence,
        retry_reconciliation,
    };
    validate_usage_report(&report).map_err(|_| StorageError::Quota("telemetry_payload"))?;
    Ok(report)
}

/// Label-separated sums of one evidence metric. A record without a value only
/// marks the metric as holding unvalued rows.
#[derive(Default, Clone, Copy)]
struct LabelSums {
    values: [Option<u64>; 5],
    unvalued: bool,
}

impl LabelSums {
    fn add(&mut self, label: TelemetryLabel, value: Option<u64>) -> Result<(), StorageError> {
        match value {
            Some(value) if label != TelemetryLabel::Unknown => {
                add_option(&mut self.values[label_index(label)], Some(value))
            }
            _ => {
                self.unvalued = true;
                Ok(())
            }
        }
    }

    fn totals(&self, include_values: bool) -> Vec<LabelledCount> {
        let mut totals: Vec<LabelledCount> = TELEMETRY_LABEL_ORDER
            .iter()
            .zip(self.values)
            .filter(|_| include_values)
            .filter_map(|(label, value)| {
                value.map(|value| LabelledCount {
                    label: *label,
                    value: Some(value),
                })
            })
            .collect();
        if self.unvalued {
            totals.push(LabelledCount::unknown());
        }
        totals
    }
}

#[derive(Default)]
struct WindowTotals {
    records: u64,
    tasks_completed: u64,
    tasks_failed: u64,
    attempts: u64,
    retries: u64,
    tool_calls: u64,
    errors: u64,
    context_rotations: u64,
    input_tokens: LabelSums,
    output_tokens: LabelSums,
    cache_read_tokens: LabelSums,
    cost_micros: LabelSums,
    /// `(cache_read, input)` over records carrying both values, per label.
    cache_pairs: [Option<(u64, u64)>; 5],
    cost_records: u64,
    task_events: BTreeMap<String, u64>,
    rotation_reasons: BTreeMap<String, u64>,
    currency_costs: BTreeMap<(String, usize), u64>,
}

impl WindowTotals {
    fn cache_hit_rate(&self) -> Result<Vec<LabelledCount>, StorageError> {
        // Estimated evidence never feeds a rate.
        for label in [TelemetryLabel::Measured, TelemetryLabel::ProviderReported] {
            if let Some((cache_read, input)) = self.cache_pairs[label_index(label)]
                && input > 0
            {
                let rate = u128::from(cache_read) * 100 / u128::from(input);
                let rate = u64::try_from(rate).or_else(|_| overflow())?;
                return Ok(vec![LabelledCount::calculated(rate)]);
            }
        }
        Ok(if self.cost_records == 0 {
            Vec::new()
        } else {
            vec![LabelledCount::unknown()]
        })
    }

    fn totals(
        &self,
        metric: AnalyticsMetricId,
        single_currency: bool,
    ) -> Result<Vec<LabelledCount>, StorageError> {
        use AnalyticsMetricId as Id;
        let count = |value: u64| Ok(vec![LabelledCount::calculated(value)]);
        match metric {
            Id::Records => count(self.records),
            Id::TasksCompleted => count(self.tasks_completed),
            Id::TasksFailed => count(self.tasks_failed),
            Id::Attempts => count(self.attempts),
            Id::Retries => count(self.retries),
            Id::ToolCalls => count(self.tool_calls),
            Id::Errors => count(self.errors),
            Id::ContextRotations => count(self.context_rotations),
            Id::InputTokens => Ok(self.input_tokens.totals(true)),
            Id::OutputTokens => Ok(self.output_tokens.totals(true)),
            Id::CacheReadTokens => Ok(self.cache_read_tokens.totals(true)),
            Id::CostMicros => Ok(self.cost_micros.totals(single_currency)),
            Id::CacheHitRatePercent => self.cache_hit_rate(),
            // Carried forward: no retained row supports these yet.
            Id::ElapsedSeconds
            | Id::WaitingSeconds
            | Id::WorkerRuns
            | Id::OptimizationProposals
            | Id::ResourceSeconds => Ok(Vec::new()),
        }
    }
}

/// Validated rows of one task, ready for window aggregation.
struct AnalyticsTask {
    task_id: String,
    events: Vec<RawEvent>,
    attempts: Vec<RawAttempt>,
    step_outcomes: Vec<RawStepOutcome>,
    /// `(created_at, status)` in sequence order.
    statuses: Vec<(i64, TaskStatus)>,
    costs: Vec<(i64, CostEvidencePayload)>,
    rotations: Vec<(i64, RotationReason)>,
    routes: Vec<RawRouteRow>,
}

/// Validated route-selection or failover row used for model/provider
/// attribution. `source_rank` is 0 for `route_selection_explanations` and 1
/// for `failover_decisions`, matching the effective-effort order.
#[derive(Debug, Clone)]
struct RawRouteRow {
    recorded_at: i64,
    source_rank: u8,
    seq: i64,
    provider: Option<String>,
    model: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct RouteAttribution {
    provider: Option<String>,
    model: Option<String>,
}

fn validate_route_row(
    seq: i64,
    provider: Option<&str>,
    model: Option<&str>,
    recorded_at: i64,
) -> Result<(), StorageError> {
    if seq <= 0 || recorded_at < 0 {
        return payload_error();
    }
    for token in [provider, model].into_iter().flatten() {
        if !valid_telemetry_token(token, MAX_TELEMETRY_CORRELATION_CHARS) {
            return payload_error();
        }
    }
    Ok(())
}

fn load_analytics_routes(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Vec<RawRouteRow>, StorageError> {
    let mut routes = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT seq, selected_provider, selected_model, recorded_at
         FROM route_selection_explanations
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, i64>(3)?,
        ))
    })?;
    for row in rows {
        let (seq, provider, model, recorded_at) = row?;
        validate_route_row(seq, provider.as_deref(), model.as_deref(), recorded_at)?;
        routes.push(RawRouteRow {
            recorded_at,
            source_rank: 0,
            seq,
            provider,
            model,
        });
    }
    let mut stmt = conn.prepare(
        "SELECT seq, selected_provider, selected_model, recorded_at
         FROM failover_decisions
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, i64>(3)?,
        ))
    })?;
    for row in rows {
        let (seq, provider, model, recorded_at) = row?;
        validate_route_row(seq, provider.as_deref(), model.as_deref(), recorded_at)?;
        routes.push(RawRouteRow {
            recorded_at,
            source_rank: 1,
            seq,
            provider,
            model,
        });
    }
    Ok(routes)
}

fn route_attribution_at(routes: &[RawRouteRow], at: i64) -> RouteAttribution {
    let mut best: Option<(&RawRouteRow, (i64, u8, i64))> = None;
    for row in routes {
        if row.recorded_at > at {
            continue;
        }
        let key = (row.recorded_at, row.source_rank, row.seq);
        if best.is_none_or(|(_, current)| key > current) {
            best = Some((row, key));
        }
    }
    match best {
        Some((row, _)) => RouteAttribution {
            provider: row.provider.clone(),
            model: row.model.clone(),
        },
        None => RouteAttribution::default(),
    }
}

fn load_analytics_task(
    conn: &Connection,
    project_id: &str,
    task_id: String,
) -> Result<AnalyticsTask, StorageError> {
    if !valid_telemetry_token(&task_id, MAX_TELEMETRY_CORRELATION_CHARS) {
        return payload_error();
    }
    let events = load_events(conn, project_id, &task_id)?;
    let attempts = load_attempts(conn, project_id, &task_id)?;
    let step_outcomes = load_step_outcomes(conn, project_id, &task_id)?;
    let routes = load_analytics_routes(conn, project_id, &task_id)?;
    let mut statuses = Vec::new();
    let mut costs = Vec::new();
    let mut rotations = Vec::new();
    let mut created = false;
    for event in &events {
        if event.created_at < 0 {
            return payload_error();
        }
        match event.event_type {
            EventType::TaskCreated => {
                if created || !statuses.is_empty() {
                    return payload_error();
                }
                created = true;
                statuses.push((event.created_at, TaskStatus::Queued));
            }
            EventType::TaskStatusChanged => {
                let (status, reason) = parse_status_payload(&event.payload_json)?;
                wait_reason_index(status, reason.as_deref())?;
                statuses.push((event.created_at, status));
            }
            EventType::CostEvidenceRecorded => {
                costs.push((event.created_at, parse_payload(&event.payload_json)?));
            }
            EventType::ContextRotated => {
                let reason = serde_json::from_str::<Value>(&event.payload_json)
                    .ok()
                    .and_then(|value| RotationReason::parse(value.get("reason")?.as_str()?))
                    .ok_or(StorageError::Quota("telemetry_payload"))?;
                rotations.push((event.created_at, reason));
            }
            _ => {}
        }
    }
    Ok(AnalyticsTask {
        task_id,
        events,
        attempts,
        step_outcomes,
        statuses,
        costs,
        rotations,
        routes,
    })
}

fn accumulate_window(
    tasks: &[AnalyticsTask],
    window: AnalyticsWindow,
) -> Result<WindowTotals, StorageError> {
    let mut totals = WindowTotals::default();
    for task in tasks {
        for event in &task.events {
            if window.contains(event.created_at) {
                checked_add(&mut totals.records, 1)?;
                checked_add(
                    totals.task_events.entry(task.task_id.clone()).or_default(),
                    1,
                )?;
            }
        }
        for (at, status) in &task.statuses {
            match status {
                TaskStatus::Completed if window.contains(*at) => {
                    checked_add(&mut totals.tasks_completed, 1)?;
                }
                TaskStatus::Failed if window.contains(*at) => {
                    checked_add(&mut totals.tasks_failed, 1)?;
                }
                _ => {}
            }
        }
        for attempt in &task.attempts {
            if window.contains(attempt.created_at) {
                checked_add(&mut totals.attempts, 1)?;
                if attempt.mode == "retry" {
                    checked_add(&mut totals.retries, 1)?;
                }
            }
        }
        for outcome in &task.step_outcomes {
            if window.contains(outcome.recorded_at) {
                match outcome.kind.as_str() {
                    "tool_call" => checked_add(&mut totals.tool_calls, 1)?,
                    "failure" => checked_add(&mut totals.errors, 1)?,
                    _ => {}
                }
            }
        }
        for (at, reason) in &task.rotations {
            if window.contains(*at) {
                checked_add(&mut totals.context_rotations, 1)?;
                checked_add(
                    totals
                        .rotation_reasons
                        .entry(reason.as_str().to_string())
                        .or_default(),
                    1,
                )?;
            }
        }
        for (at, cost) in &task.costs {
            if !window.contains(*at) {
                continue;
            }
            checked_add(&mut totals.cost_records, 1)?;
            totals
                .input_tokens
                .add(cost.token_label, cost.input_tokens)?;
            totals
                .output_tokens
                .add(cost.token_label, cost.output_tokens)?;
            totals
                .cache_read_tokens
                .add(cost.token_label, cost.cache_read_tokens)?;
            totals.cost_micros.add(cost.cost_label, cost.cost_micros)?;
            if let (Some(cache_read), Some(input)) = (cost.cache_read_tokens, cost.input_tokens) {
                let pair = totals.cache_pairs[label_index(cost.token_label)].get_or_insert((0, 0));
                checked_add(&mut pair.0, cache_read)?;
                checked_add(&mut pair.1, input)?;
            }
            if let (Some(currency), Some(micros)) = (&cost.pricing_currency, cost.cost_micros) {
                checked_add(
                    totals
                        .currency_costs
                        .entry((currency.clone(), label_index(cost.cost_label)))
                        .or_default(),
                    micros,
                )?;
            }
        }
    }
    Ok(totals)
}

fn breakdown_rows(rows: BTreeMap<String, (TelemetryLabel, u64)>) -> Vec<AnalyticsBreakdownRow> {
    rows.into_iter()
        .take(MAX_ANALYTICS_BREAKDOWN_ROWS)
        .map(|(key, (label, value))| AnalyticsBreakdownRow {
            key,
            label,
            value: Some(value),
        })
        .collect()
}

fn calculated_rows(rows: &BTreeMap<String, u64>) -> Vec<AnalyticsBreakdownRow> {
    breakdown_rows(
        rows.iter()
            .map(|(key, value)| (key.clone(), (TelemetryLabel::Calculated, *value)))
            .collect(),
    )
}

/// Fixed metric placement per category, each list in metric order.
fn category_metrics(category: AnalyticsCategory) -> &'static [AnalyticsMetricId] {
    use AnalyticsMetricId as Id;
    match category {
        AnalyticsCategory::Overview => &[Id::Records, Id::TasksCompleted, Id::TasksFailed],
        AnalyticsCategory::Tasks => &[
            Id::TasksCompleted,
            Id::TasksFailed,
            Id::Attempts,
            Id::Retries,
        ],
        AnalyticsCategory::Context => &[Id::CacheHitRatePercent, Id::ContextRotations],
        AnalyticsCategory::Tools => &[Id::ToolCalls, Id::Errors],
        AnalyticsCategory::Financial => &[
            Id::InputTokens,
            Id::OutputTokens,
            Id::CacheReadTokens,
            Id::CostMicros,
        ],
        _ => &[],
    }
}

fn build_analytics(
    request: &AnalyticsRequest,
    tasks: &[AnalyticsTask],
) -> Result<AnalyticsReadModel, StorageError> {
    let current = accumulate_window(tasks, request.window)?;
    let earlier = request
        .comparison
        .map(|window| accumulate_window(tasks, window))
        .transpose()?;
    // Model and provider breakdowns: selected tasks attributed at the primary
    // window end.
    let mut model_tasks: BTreeMap<String, u64> = BTreeMap::new();
    let mut provider_tasks: BTreeMap<String, u64> = BTreeMap::new();
    for task in tasks {
        let attribution = route_attribution_at(&task.routes, request.window.end_at);
        if let Some(model) = attribution.model {
            checked_add(model_tasks.entry(model).or_default(), 1)?;
        }
        if let Some(provider) = attribution.provider {
            checked_add(provider_tasks.entry(provider).or_default(), 1)?;
        }
    }
    // Currencies of both windows: a comparison never crosses currencies.
    let currencies: BTreeSet<&str> = std::iter::once(&current)
        .chain(earlier.as_ref())
        .flat_map(|totals| totals.currency_costs.keys())
        .map(|(currency, _)| currency.as_str())
        .collect();
    let single_currency = currencies.len() <= 1;
    let mut categories = Vec::with_capacity(ANALYTICS_CATEGORY_ORDER.len());
    for category in ANALYTICS_CATEGORY_ORDER {
        let mut metrics = Vec::new();
        for id in category_metrics(category) {
            let totals = current.totals(*id, single_currency)?;
            let comparison = match &earlier {
                Some(earlier) => earlier.totals(*id, single_currency)?,
                None => Vec::new(),
            };
            if !totals.is_empty() || !comparison.is_empty() {
                metrics.push(AnalyticsMetric {
                    id: *id,
                    unit: id.unit(),
                    totals,
                    comparison,
                });
            }
        }
        let breakdown = match category {
            AnalyticsCategory::Tasks => calculated_rows(&current.task_events),
            AnalyticsCategory::Models => calculated_rows(&model_tasks),
            AnalyticsCategory::Providers => calculated_rows(&provider_tasks),
            AnalyticsCategory::Context => calculated_rows(&current.rotation_reasons),
            AnalyticsCategory::Financial => breakdown_rows(
                current
                    .currency_costs
                    .iter()
                    .map(|((currency, rank), micros)| {
                        let label = TELEMETRY_LABEL_ORDER[*rank];
                        (format!("{currency}:{}", label.as_str()), (label, *micros))
                    })
                    .collect(),
            ),
            _ => Vec::new(),
        };
        categories.push(AnalyticsCategoryRow {
            category,
            metrics,
            truncated: breakdown.len() == MAX_ANALYTICS_BREAKDOWN_ROWS,
            breakdown,
        });
    }
    let model = AnalyticsReadModel {
        contract_version: TELEMETRY_CONTRACT_VERSION,
        project_id: request.project_id.clone(),
        captured_at: request.captured_at,
        window: request.window,
        comparison: request.comparison,
        filters: request.filters.clone(),
        categories,
    };
    model
        .validate()
        .map_err(|_| StorageError::Quota("telemetry_payload"))?;
    Ok(model)
}

fn schedule_error<T>() -> Result<T, StorageError> {
    Err(StorageError::Quota("telemetry_schedule"))
}

/// Reads and fail-closed validates the stored retention schedule row of one
/// project task. Returns `None` when no row is stored and `telemetry_schedule`
/// for a malformed or inconsistent row (including a non-`1` stored
/// `schema_version`).
fn read_telemetry_retention_schedule(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Option<TelemetryRetentionSchedule>, StorageError> {
    let row = conn
        .query_row(
            "SELECT max_age_seconds, interval_seconds, next_due_at, last_tick_at,
                    tick_count, schedule_version, updated_at, schema_version
             FROM telemetry_retention_schedules
             WHERE project_id = ?1 AND task_id = ?2",
            params![project_id, task_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, i64>(7)?,
                ))
            },
        )
        .optional()?;
    let Some((
        max_age_seconds,
        interval_seconds,
        next_due_at,
        last_tick_at,
        tick_count,
        schedule_version,
        updated_at,
        stored_schema,
    )) = row
    else {
        return Ok(None);
    };
    if stored_schema != 1 {
        return schedule_error();
    }
    let max_age_seconds =
        u64::try_from(max_age_seconds).map_err(|_| StorageError::Quota("telemetry_schedule"))?;
    let interval_seconds =
        u64::try_from(interval_seconds).map_err(|_| StorageError::Quota("telemetry_schedule"))?;
    let next_due_at =
        u64::try_from(next_due_at).map_err(|_| StorageError::Quota("telemetry_schedule"))?;
    let last_tick_at = match last_tick_at {
        Some(value) => {
            Some(u64::try_from(value).map_err(|_| StorageError::Quota("telemetry_schedule"))?)
        }
        None => None,
    };
    let tick_count =
        u64::try_from(tick_count).map_err(|_| StorageError::Quota("telemetry_schedule"))?;
    let schedule_version =
        u64::try_from(schedule_version).map_err(|_| StorageError::Quota("telemetry_schedule"))?;
    let updated_at =
        u64::try_from(updated_at).map_err(|_| StorageError::Quota("telemetry_schedule"))?;
    let schedule = TelemetryRetentionSchedule {
        contract_version: TELEMETRY_CONTRACT_VERSION,
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        max_age_seconds,
        interval_seconds,
        next_due_at,
        last_tick_at,
        tick_count,
        schedule_version,
        updated_at,
    };
    validate_telemetry_retention_schedule(&schedule)
        .map_err(|_| StorageError::Quota("telemetry_schedule"))?;
    Ok(Some(schedule))
}

/// Counts the eligible non-event rows of one task and applies the referential
/// and row-bound refusals without deleting anything. A task attempt older than
/// the cutoff with a delegation of the task that is not older than the cutoff
/// is an ambiguous boundary and refuses `telemetry_prune_refused`.
fn plan_non_event_prune(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    before_unix_seconds: i64,
    max_rows: u32,
) -> Result<Vec<NonEventPruneTableRow>, StorageError> {
    let boundary: i64 = conn.query_row(
        "SELECT COUNT(*) FROM task_delegations d
         JOIN task_attempts a
           ON a.project_id = d.project_id AND a.task_id = d.task_id
          AND a.attempt_number = d.attempt
         WHERE d.project_id = ?1 AND d.task_id = ?2
           AND d.started_at >= ?3 AND a.created_at < ?3",
        params![project_id, task_id, before_unix_seconds],
        |row| row.get(0),
    )?;
    if boundary > 0 {
        return Err(StorageError::Quota("telemetry_prune_refused"));
    }
    let count = |sql: &str| -> Result<u64, StorageError> {
        let value: i64 = conn.query_row(
            sql,
            params![project_id, task_id, before_unix_seconds],
            |row| row.get(0),
        )?;
        u64::try_from(value).map_err(|_| StorageError::Quota("telemetry_payload"))
    };
    let delegation_slots = "SELECT slot FROM task_delegations
         WHERE project_id = ?1 AND task_id = ?2 AND started_at < ?3";
    let eligible = [
        count(
            "SELECT COUNT(*) FROM task_attempts
             WHERE project_id = ?1 AND task_id = ?2 AND created_at < ?3",
        )?,
        count(
            "SELECT COUNT(*) FROM task_delegations
             WHERE project_id = ?1 AND task_id = ?2 AND started_at < ?3",
        )?,
        count(&format!(
            "SELECT COUNT(*) FROM delegation_receipts
                 WHERE project_id = ?1 AND task_id = ?2 AND slot IN ({delegation_slots})"
        ))?,
        count(&format!(
            "SELECT COUNT(*) FROM checkpoint_delegation_links
                 WHERE project_id = ?1 AND task_id = ?2 AND slot IN ({delegation_slots})"
        ))?,
        count(
            "SELECT COUNT(*) FROM task_handovers
             WHERE project_id = ?1 AND task_id = ?2 AND recorded_at < ?3",
        )?,
        count(
            "SELECT COUNT(*) FROM step_outcomes
             WHERE project_id = ?1 AND task_id = ?2 AND recorded_at < ?3",
        )?,
        count(
            "SELECT COUNT(*) FROM context_cache_observations
             WHERE project_id = ?1 AND task_id = ?2 AND created_at < ?3",
        )?,
        count(
            "SELECT COUNT(*) FROM route_selection_explanations
             WHERE project_id = ?1 AND task_id = ?2 AND recorded_at < ?3",
        )?,
        count(
            "SELECT COUNT(*) FROM failover_decisions
             WHERE project_id = ?1 AND task_id = ?2 AND recorded_at < ?3",
        )?,
        count(
            "SELECT COUNT(*) FROM extension_worker_runs
             WHERE project_id = ?1 AND created_at < ?3
               AND scope_kind = 'task' AND scope_id = ?2",
        )?,
    ];
    let mut total = 0u64;
    let mut rows = Vec::with_capacity(TELEMETRY_NON_EVENT_PRUNE_TABLES.len());
    for (index, table) in TELEMETRY_NON_EVENT_PRUNE_TABLES.iter().enumerate() {
        total = total
            .checked_add(eligible[index])
            .ok_or(StorageError::Quota("telemetry_overflow"))?;
        rows.push(NonEventPruneTableRow {
            table: (*table).to_string(),
            eligible: eligible[index],
            pruned: 0,
        });
    }
    if total > u64::from(max_rows) {
        return Err(StorageError::Quota("telemetry_limit"));
    }
    Ok(rows)
}

/// Deletes one planned bounded non-event batch in dependency order inside the
/// caller's transaction and verifies every per-table deleted count.
fn delete_non_event_prune(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    before_unix_seconds: i64,
    rows: &[NonEventPruneTableRow],
) -> Result<(), StorageError> {
    let delegation_slots = "SELECT slot FROM task_delegations
         WHERE project_id = ?1 AND task_id = ?2 AND started_at < ?3";
    let deletes = [
        format!(
            "DELETE FROM delegation_receipts
             WHERE project_id = ?1 AND task_id = ?2 AND slot IN ({delegation_slots})"
        ),
        format!(
            "DELETE FROM checkpoint_delegation_links
             WHERE project_id = ?1 AND task_id = ?2 AND slot IN ({delegation_slots})"
        ),
        "DELETE FROM task_delegations
         WHERE project_id = ?1 AND task_id = ?2 AND started_at < ?3"
            .to_string(),
        "DELETE FROM task_attempts
         WHERE project_id = ?1 AND task_id = ?2 AND created_at < ?3"
            .to_string(),
        "DELETE FROM task_handovers
         WHERE project_id = ?1 AND task_id = ?2 AND recorded_at < ?3"
            .to_string(),
        "DELETE FROM step_outcomes
         WHERE project_id = ?1 AND task_id = ?2 AND recorded_at < ?3"
            .to_string(),
        "DELETE FROM context_cache_observations
         WHERE project_id = ?1 AND task_id = ?2 AND created_at < ?3"
            .to_string(),
        "DELETE FROM route_selection_explanations
         WHERE project_id = ?1 AND task_id = ?2 AND recorded_at < ?3"
            .to_string(),
        "DELETE FROM failover_decisions
         WHERE project_id = ?1 AND task_id = ?2 AND recorded_at < ?3"
            .to_string(),
        "DELETE FROM extension_worker_runs
         WHERE project_id = ?1 AND created_at < ?3
           AND scope_kind = 'task' AND scope_id = ?2"
            .to_string(),
    ];
    // Report order is attempts, delegations, receipts, links, handovers, step
    // outcomes, cache observations, route explanations, failover decisions and
    // worker runs; deletion runs receipts and links before their delegations
    // and delegations before their attempts.
    const REPORT_ORDER: [usize; 10] = [2, 3, 1, 0, 4, 5, 6, 7, 8, 9];
    for (index, sql) in deletes.iter().enumerate() {
        let deleted = conn.execute(sql, params![project_id, task_id, before_unix_seconds])?;
        if deleted as u64 != rows[REPORT_ORDER[index]].eligible {
            return Err(StorageError::Quota("telemetry_payload"));
        }
    }
    Ok(())
}

/// Builds the validated non-event prune report from a planned batch.
fn non_event_prune_report(
    project_id: &str,
    task_id: &str,
    before_unix_seconds: i64,
    max_rows: u32,
    mut rows: Vec<NonEventPruneTableRow>,
    confirmed: bool,
) -> Result<TelemetryNonEventPruneReport, StorageError> {
    let mut eligible_rows = 0u64;
    let mut pruned_rows = 0u64;
    for row in &mut rows {
        row.pruned = if confirmed { row.eligible } else { 0 };
        eligible_rows = eligible_rows
            .checked_add(row.eligible)
            .ok_or(StorageError::Quota("telemetry_overflow"))?;
        pruned_rows = pruned_rows
            .checked_add(row.pruned)
            .ok_or(StorageError::Quota("telemetry_overflow"))?;
    }
    let report = TelemetryNonEventPruneReport {
        contract_version: TELEMETRY_CONTRACT_VERSION,
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        before_unix_seconds,
        max_rows,
        dry_run: !confirmed,
        eligible_rows,
        pruned_rows,
        tables: rows,
    };
    validate_telemetry_non_event_prune_report(&report)
        .map_err(|_| StorageError::Quota("telemetry_payload"))?;
    Ok(report)
}

impl Database {
    /// Shared fail-closed telemetry schema guard for the CLI precheck and the
    /// telemetry read/prune paths: a missing `schema_migrations` table, a
    /// schema-version mismatch or any missing required table or column fails
    /// with the fixed label `telemetry_schema`.
    pub fn require_telemetry_schema(&self) -> Result<(), StorageError> {
        require_telemetry_schema(&self.conn)
    }

    /// Deterministic bounded task trace over the retained events, attempts,
    /// subagent slots, handovers, cache observations and step outcomes of one
    /// project task. Read-only; writes nothing and invokes no provider.
    pub fn task_trace(
        &self,
        project_id: &str,
        task_id: &str,
        limit: u32,
    ) -> Result<TaskTrace, StorageError> {
        validate_identity(project_id, task_id)?;
        if limit == 0 || limit > MAX_TELEMETRY_TRACE_LIMIT {
            return Err(StorageError::Quota("telemetry_limit"));
        }
        require_telemetry_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        let data = load_raw_data(&self.conn, project_id, task_id)?;
        let timeline = build_transitions(&data)?;
        let mut drafts = build_draft_entries(project_id, task_id, &data, &timeline);
        let truncated = drafts.len() > limit as usize;
        drafts.truncate(limit as usize);
        let entries = drafts
            .into_iter()
            .enumerate()
            .map(|(index, draft)| TaskTraceEntry {
                ordinal: index as u64 + 1,
                source: draft.source,
                source_ref: draft.source_ref,
                kind: draft.kind,
                label: draft.label,
                recorded_at: draft.recorded_at,
                state_version: draft.state_version,
                correlation: draft.correlation,
            })
            .collect();
        let trace = TaskTrace {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: project_id.to_string(),
            task_id: task_id.to_string(),
            limit,
            truncated,
            entries,
        };
        validate_task_trace(&trace).map_err(|_| StorageError::Quota("telemetry_payload"))?;
        Ok(trace)
    }

    /// All-history labelled usage report of one project task over the retained
    /// rows. Not affected by the trace listing limit. Read-only; writes
    /// nothing and invokes no provider.
    pub fn task_usage_report(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<UsageReport, StorageError> {
        validate_identity(project_id, task_id)?;
        require_telemetry_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        let data = load_raw_data(&self.conn, project_id, task_id)?;
        let timeline = build_transitions(&data)?;
        build_report(project_id, task_id, &data, &timeline)
    }

    /// Project analytics read model over the retained rows of one project's
    /// tasks (telemetry contract 9). Reads one consistent snapshot; writes
    /// nothing and invokes no provider.
    pub fn project_analytics_read_model(
        &self,
        request: &AnalyticsRequest,
    ) -> Result<AnalyticsReadModel, StorageError> {
        request.validate().map_err(StorageError::Quota)?;
        require_telemetry_schema(&self.conn)?;
        // Dropped without commit: nothing is written.
        let tx = self.conn.unchecked_transaction()?;
        let task_ids = tx
            .prepare("SELECT task_id FROM tasks WHERE project_id = ?1 ORDER BY task_id ASC")?
            .query_map(params![request.project_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut tasks = Vec::new();
        for task_id in task_ids {
            let task = load_analytics_task(&tx, &request.project_id, task_id)?;
            // Latest status by sequence order at or before the window end.
            let status = task
                .statuses
                .iter()
                .rev()
                .find(|(at, _)| *at <= request.window.end_at)
                .map(|(_, status)| status.as_str());
            let attribution = route_attribution_at(&task.routes, request.window.end_at);
            let matches = request.filters.is_empty()
                || request.filters.iter().any(|filter| match filter.dimension {
                    AnalyticsFilterDimension::TaskStatus => status == Some(filter.value.as_str()),
                    AnalyticsFilterDimension::Provider => {
                        attribution.provider.as_deref() == Some(filter.value.as_str())
                    }
                    AnalyticsFilterDimension::Model => {
                        attribution.model.as_deref() == Some(filter.value.as_str())
                    }
                    AnalyticsFilterDimension::Task => task.task_id == filter.value,
                    AnalyticsFilterDimension::Agent
                    | AnalyticsFilterDimension::Tool
                    | AnalyticsFilterDimension::Extension => false,
                });
            if matches {
                tasks.push(task);
            }
        }
        build_analytics(request, &tasks)
    }

    /// Single-line JSON export of the bounded task trace and its labelled usage
    /// report after a fail-closed redaction check over the complete export
    /// value. Read-only; writes nothing and invokes no provider.
    pub fn export_task_telemetry(
        &self,
        project_id: &str,
        task_id: &str,
        limit: u32,
        redactor: &dyn PayloadRedactor,
    ) -> Result<TelemetryExport, StorageError> {
        let trace = self.task_trace(project_id, task_id, limit)?;
        let usage_report = self.task_usage_report(project_id, task_id)?;
        let export = TelemetryExport {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            export_format: TelemetryExportFormat::Json,
            project_id: project_id.to_string(),
            task_id: task_id.to_string(),
            trace,
            usage_report,
        };
        validate_telemetry_export(&export).map_err(|_| StorageError::Quota("telemetry_payload"))?;
        let value = serde_json::to_value(&export)?;
        let redacted = redactor
            .redact(&value)
            .map_err(|_| StorageError::Quota("telemetry_redaction"))?;
        if redacted != value {
            return Err(StorageError::Quota("telemetry_redaction"));
        }
        Ok(export)
    }

    /// Bounded, explicit retention/deletion over the named task's retained
    /// events older than `before_unix_seconds`. Dry-run unless `confirmed`;
    /// removes at most `max_rows` (bounded by `MAX_TELEMETRY_PRUNE_ROWS`)
    /// events with their FTS rows and records the task-scoped retention floor
    /// in one transaction. Rows of other projects or tasks stay untouched.
    pub fn prune_task_telemetry_events(
        &mut self,
        project_id: &str,
        task_id: &str,
        before_unix_seconds: i64,
        max_rows: u32,
        confirmed: bool,
    ) -> Result<TelemetryPruneReport, StorageError> {
        validate_identity(project_id, task_id)?;
        if before_unix_seconds <= 0 || max_rows == 0 {
            return Err(StorageError::Quota("telemetry_prune_refused"));
        }
        if max_rows > MAX_TELEMETRY_PRUNE_ROWS {
            return Err(StorageError::Quota("telemetry_limit"));
        }
        require_telemetry_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        let tx = self.conn.unchecked_transaction()?;
        let mut stmt = tx.prepare(
            "SELECT seq, type FROM events
             WHERE project_id = ?1 AND task_id = ?2 AND created_at < ?3
             ORDER BY seq
             LIMIT ?4",
        )?;
        let fetched = stmt.query_map(
            params![
                project_id,
                task_id,
                before_unix_seconds,
                i64::from(max_rows) + 1
            ],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )?;
        let mut eligible = Vec::new();
        for row in fetched {
            eligible.push(row?);
        }
        drop(stmt);
        if eligible.len() > max_rows as usize {
            return Err(StorageError::Quota("telemetry_limit"));
        }
        let eligible_events = eligible.len() as u64;
        let eligible_cost_evidence = eligible
            .iter()
            .filter(|(_, event_type)| event_type == "cost_evidence_recorded")
            .count() as u64;
        let last_seq = eligible.last().map(|(seq, _)| *seq);
        if let Some(last_seq) = last_seq {
            let non_prefix: i64 = tx.query_row(
                "SELECT COUNT(*) FROM events
                 WHERE project_id = ?1 AND task_id = ?2
                   AND seq < ?3 AND created_at >= ?4",
                params![
                    project_id,
                    task_id,
                    last_seq.saturating_add(1),
                    before_unix_seconds
                ],
                |row| row.get(0),
            )?;
            if non_prefix > 0 {
                return Err(StorageError::Quota("telemetry_prune_refused"));
            }
        }
        let cutoff_seq = last_seq.and_then(|seq| u64::try_from(seq.saturating_add(1)).ok());
        let current_floor: Option<i64> = tx
            .query_row(
                "SELECT min_seq FROM retention_floor
                 WHERE project_id = ?1 AND task_id = ?2",
                params![project_id, task_id],
                |row| row.get(0),
            )
            .optional()?;
        let mut pruned_events = 0u64;
        let mut floor_after = current_floor;
        if confirmed && let Some(last_seq) = last_seq {
            let cutoff = last_seq.saturating_add(1);
            tx.execute(
                "DELETE FROM events_fts WHERE rowid IN (
                    SELECT seq FROM events
                    WHERE project_id = ?1 AND task_id = ?2 AND seq < ?3
                 )",
                params![project_id, task_id, cutoff],
            )?;
            let deleted = tx.execute(
                "DELETE FROM events
                 WHERE project_id = ?1 AND task_id = ?2 AND seq < ?3",
                params![project_id, task_id, cutoff],
            )?;
            if deleted as u64 != eligible_events {
                return Err(StorageError::Quota("telemetry_payload"));
            }
            tx.execute(
                "INSERT INTO retention_floor (project_id, task_id, min_seq)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(project_id, task_id) DO UPDATE SET
                    min_seq = MAX(min_seq, excluded.min_seq)",
                params![project_id, task_id, cutoff],
            )?;
            pruned_events = deleted as u64;
            floor_after = tx.query_row(
                "SELECT min_seq FROM retention_floor
                 WHERE project_id = ?1 AND task_id = ?2",
                params![project_id, task_id],
                |row| row.get(0),
            )?;
        }
        let report = TelemetryPruneReport {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: project_id.to_string(),
            task_id: task_id.to_string(),
            before_unix_seconds,
            max_rows,
            dry_run: !confirmed,
            eligible_events,
            pruned_events,
            eligible_cost_evidence,
            cutoff_seq,
            retention_floor_min_seq: floor_after.and_then(|value| u64::try_from(value).ok()),
        };
        validate_telemetry_prune_report(&report)
            .map_err(|_| StorageError::Quota("telemetry_payload"))?;
        tx.commit()?;
        Ok(report)
    }

    /// Per-project telemetry retention policy (schema 35). Read-only: writes
    /// nothing, never deletes events and validates the stored row fail-closed
    /// with `telemetry_policy`.
    pub fn telemetry_retention_policy(
        &self,
        project_id: &str,
    ) -> Result<Option<TelemetryRetentionPolicy>, StorageError> {
        validate_token(
            "telemetry_identity",
            project_id,
            MAX_TELEMETRY_CORRELATION_CHARS,
        )?;
        require_telemetry_schema(&self.conn)?;
        read_telemetry_retention_policy(&self.conn, project_id)
    }

    /// Sets the per-project telemetry retention policy in one immediate
    /// transaction: `policy_version` `1` for a new row and `policy_version + 1`
    /// for an existing row with `updated_at = now_unix_seconds`. Never deletes
    /// events and never runs on a schedule or in the background.
    pub fn set_telemetry_retention_policy(
        &mut self,
        project_id: &str,
        max_event_age_seconds: u64,
        now_unix_seconds: i64,
    ) -> Result<TelemetryRetentionPolicy, StorageError> {
        validate_token(
            "telemetry_identity",
            project_id,
            MAX_TELEMETRY_CORRELATION_CHARS,
        )?;
        if max_event_age_seconds == 0 || max_event_age_seconds > MAX_TELEMETRY_RETENTION_AGE_SECONDS
        {
            return Err(StorageError::Quota("telemetry_limit"));
        }
        require_telemetry_schema(&self.conn)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = read_telemetry_retention_policy(&tx, project_id)?;
        let policy_version = match existing {
            Some(existing) => existing
                .policy_version
                .checked_add(1)
                .ok_or(StorageError::Quota("telemetry_policy"))?,
            None => 1,
        };
        let policy = TelemetryRetentionPolicy {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: project_id.to_string(),
            max_event_age_seconds,
            policy_version,
            updated_at: now_unix_seconds,
        };
        validate_telemetry_retention_policy(&policy)
            .map_err(|_| StorageError::Quota("telemetry_policy"))?;
        let max_event_age_seconds = i64::try_from(max_event_age_seconds)
            .map_err(|_| StorageError::Quota("telemetry_limit"))?;
        let policy_version =
            i64::try_from(policy_version).map_err(|_| StorageError::Quota("telemetry_policy"))?;
        tx.execute(
            "INSERT INTO telemetry_retention_policies
             (project_id, max_event_age_seconds, policy_version, updated_at, schema_version)
             VALUES (?1, ?2, ?3, ?4, 1)
             ON CONFLICT(project_id) DO UPDATE SET
                max_event_age_seconds = excluded.max_event_age_seconds,
                policy_version = excluded.policy_version,
                updated_at = excluded.updated_at",
            params![
                project_id,
                max_event_age_seconds,
                policy_version,
                now_unix_seconds
            ],
        )?;
        tx.commit()?;
        Ok(policy)
    }

    /// Clears the per-project telemetry retention policy in one immediate
    /// transaction and returns whether a row existed. An invalid identity
    /// fails `telemetry_identity`; an invalid stored row fails
    /// `telemetry_policy` without deleting it.
    pub fn clear_telemetry_retention_policy(
        &mut self,
        project_id: &str,
    ) -> Result<bool, StorageError> {
        validate_token(
            "telemetry_identity",
            project_id,
            MAX_TELEMETRY_CORRELATION_CHARS,
        )?;
        require_telemetry_schema(&self.conn)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = read_telemetry_retention_policy(&tx, project_id)?;
        if existing.is_none() {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM telemetry_retention_policies WHERE project_id = ?1",
            params![project_id],
        )?;
        tx.commit()?;
        Ok(true)
    }
    /// Bounded, explicit non-event retention/deletion over the named task's
    /// non-event telemetry tables older than `before_unix_seconds`. Dry-run
    /// unless `confirmed`; removes at most `max_rows` (bounded by
    /// `MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS`) rows across the ten tables in
    /// dependency order inside one transaction: a confirmed call uses one
    /// immediate transaction so the plan, deletion and commit hold the write
    /// reservation throughout; a dry-run reads in one deferred transaction and
    /// writes nothing. Never touches events, FTS rows, the retention floor or
    /// rows of another project or task.
    pub fn prune_task_non_event_telemetry(
        &mut self,
        project_id: &str,
        task_id: &str,
        before_unix_seconds: i64,
        max_rows: u32,
        confirmed: bool,
    ) -> Result<TelemetryNonEventPruneReport, StorageError> {
        validate_identity(project_id, task_id)?;
        if before_unix_seconds <= 0 || max_rows == 0 {
            return Err(StorageError::Quota("telemetry_prune_refused"));
        }
        if max_rows > MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS {
            return Err(StorageError::Quota("telemetry_limit"));
        }
        require_telemetry_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        let tx = if confirmed {
            self.conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?
        } else {
            self.conn.unchecked_transaction()?
        };
        let rows = plan_non_event_prune(&tx, project_id, task_id, before_unix_seconds, max_rows)?;
        if confirmed {
            delete_non_event_prune(&tx, project_id, task_id, before_unix_seconds, &rows)?;
        }
        let report = non_event_prune_report(
            project_id,
            task_id,
            before_unix_seconds,
            max_rows,
            rows,
            confirmed,
        )?;
        tx.commit()?;
        Ok(report)
    }

    /// Per-task opt-in retention schedule (schema 51). Read-only: writes
    /// nothing and validates the stored row fail-closed with
    /// `telemetry_schedule`. `None` means the schedule is disabled.
    pub fn telemetry_retention_schedule(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Option<TelemetryRetentionSchedule>, StorageError> {
        validate_token(
            "telemetry_identity",
            project_id,
            MAX_TELEMETRY_CORRELATION_CHARS,
        )?;
        validate_token(
            "telemetry_identity",
            task_id,
            MAX_TELEMETRY_CORRELATION_CHARS,
        )?;
        require_telemetry_schema(&self.conn)?;
        read_telemetry_retention_schedule(&self.conn, project_id, task_id)
    }

    /// Enables or replaces the per-task retention schedule in one immediate
    /// transaction: `schedule_version` `1` for a new row or `+1` for an
    /// existing row, `next_due_at = now_unix_seconds + interval_seconds` and
    /// `updated_at = now_unix_seconds`, keeping `last_tick_at` and
    /// `tick_count`. The named task must exist in the named project
    /// (`task_not_found`/`project_mismatch`), so a schedule can never be stored
    /// for an absent or foreign task. Never deletes rows and never runs on a
    /// timer.
    pub fn set_telemetry_retention_schedule(
        &mut self,
        project_id: &str,
        task_id: &str,
        max_age_seconds: u64,
        interval_seconds: u64,
        now_unix_seconds: i64,
    ) -> Result<TelemetryRetentionSchedule, StorageError> {
        validate_token(
            "telemetry_identity",
            project_id,
            MAX_TELEMETRY_CORRELATION_CHARS,
        )?;
        validate_token(
            "telemetry_identity",
            task_id,
            MAX_TELEMETRY_CORRELATION_CHARS,
        )?;
        if max_age_seconds == 0
            || max_age_seconds > MAX_TELEMETRY_RETENTION_AGE_SECONDS
            || interval_seconds == 0
            || interval_seconds > MAX_TELEMETRY_RETENTION_AGE_SECONDS
        {
            return Err(StorageError::Quota("telemetry_limit"));
        }
        let now = u64::try_from(now_unix_seconds)
            .map_err(|_| StorageError::Quota("telemetry_schedule"))?;
        let next_due_at = now
            .checked_add(interval_seconds)
            .ok_or(StorageError::Quota("telemetry_schedule"))?;
        if next_due_at > i64::MAX as u64 {
            return Err(StorageError::Quota("telemetry_schedule"));
        }
        require_telemetry_schema(&self.conn)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = read_telemetry_retention_schedule(&tx, project_id, task_id)?;
        let _task = load_task(&tx, project_id, task_id)?;
        let (schedule_version, last_tick_at, tick_count) = match existing {
            Some(existing) => (
                existing
                    .schedule_version
                    .checked_add(1)
                    .ok_or(StorageError::Quota("telemetry_schedule"))?,
                existing.last_tick_at,
                existing.tick_count,
            ),
            None => (1, None, 0),
        };
        let schedule = TelemetryRetentionSchedule {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: project_id.to_string(),
            task_id: task_id.to_string(),
            max_age_seconds,
            interval_seconds,
            next_due_at,
            last_tick_at,
            tick_count,
            schedule_version,
            updated_at: now,
        };
        validate_telemetry_retention_schedule(&schedule)
            .map_err(|_| StorageError::Quota("telemetry_schedule"))?;
        let to_i64 = |value: u64| -> Result<i64, StorageError> {
            i64::try_from(value).map_err(|_| StorageError::Quota("telemetry_schedule"))
        };
        tx.execute(
            "INSERT INTO telemetry_retention_schedules
             (project_id, task_id, max_age_seconds, interval_seconds, next_due_at,
              last_tick_at, tick_count, schedule_version, updated_at, schema_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1)
             ON CONFLICT(project_id, task_id) DO UPDATE SET
                max_age_seconds = excluded.max_age_seconds,
                interval_seconds = excluded.interval_seconds,
                next_due_at = excluded.next_due_at,
                last_tick_at = excluded.last_tick_at,
                tick_count = excluded.tick_count,
                schedule_version = excluded.schedule_version,
                updated_at = excluded.updated_at",
            params![
                project_id,
                task_id,
                to_i64(max_age_seconds)?,
                to_i64(interval_seconds)?,
                to_i64(next_due_at)?,
                match last_tick_at {
                    Some(value) => Some(to_i64(value)?),
                    None => None,
                },
                to_i64(tick_count)?,
                to_i64(schedule_version)?,
                to_i64(now)?,
            ],
        )?;
        tx.commit()?;
        Ok(schedule)
    }

    /// Clears the per-task retention schedule in one immediate transaction and
    /// returns whether a row existed. An invalid stored row fails
    /// `telemetry_schedule` without deleting it.
    pub fn clear_telemetry_retention_schedule(
        &mut self,
        project_id: &str,
        task_id: &str,
    ) -> Result<bool, StorageError> {
        validate_token(
            "telemetry_identity",
            project_id,
            MAX_TELEMETRY_CORRELATION_CHARS,
        )?;
        validate_token(
            "telemetry_identity",
            task_id,
            MAX_TELEMETRY_CORRELATION_CHARS,
        )?;
        require_telemetry_schema(&self.conn)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if read_telemetry_retention_schedule(&tx, project_id, task_id)?.is_none() {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM telemetry_retention_schedules WHERE project_id = ?1 AND task_id = ?2",
            params![project_id, task_id],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// One explicit bounded schedule tick for one project task. `Disabled`
    /// without a schedule row, `NotDue` before `next_due_at` (both without
    /// any write), or `Ticked`: one bounded non-event cleanup and the schedule
    /// advance (`last_tick_at = now`, `next_due_at = now + interval`,
    /// `tick_count + 1`) in one immediate transaction. No catch-up loop and no
    /// timer; a backwards clock refuses `telemetry_schedule_refused`.
    pub fn tick_telemetry_retention_schedule(
        &mut self,
        project_id: &str,
        task_id: &str,
        now_unix_seconds: i64,
        max_rows: u32,
    ) -> Result<TelemetryScheduleTickReport, StorageError> {
        validate_identity(project_id, task_id)?;
        if max_rows == 0 {
            return Err(StorageError::Quota("telemetry_prune_refused"));
        }
        if max_rows > MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS {
            return Err(StorageError::Quota("telemetry_limit"));
        }
        let now = u64::try_from(now_unix_seconds)
            .map_err(|_| StorageError::Quota("telemetry_schedule_refused"))?;
        require_telemetry_schema(&self.conn)?;
        let schedule = match read_telemetry_retention_schedule(&self.conn, project_id, task_id)? {
            Some(schedule) => schedule,
            None => {
                let report = TelemetryScheduleTickReport {
                    contract_version: TELEMETRY_CONTRACT_VERSION,
                    project_id: project_id.to_string(),
                    task_id: task_id.to_string(),
                    now_unix_seconds: now,
                    status: ScheduleTickStatus::Disabled,
                    eligible_rows: 0,
                    pruned_rows: 0,
                    next_due_at: None,
                    tick_count: None,
                };
                validate_telemetry_schedule_tick_report(&report)
                    .map_err(|_| StorageError::Quota("telemetry_payload"))?;
                return Ok(report);
            }
        };
        if let Some(last_tick_at) = schedule.last_tick_at
            && now < last_tick_at
        {
            return Err(StorageError::Quota("telemetry_schedule_refused"));
        }
        if now < schedule.next_due_at {
            let report = TelemetryScheduleTickReport {
                contract_version: TELEMETRY_CONTRACT_VERSION,
                project_id: project_id.to_string(),
                task_id: task_id.to_string(),
                now_unix_seconds: now,
                status: ScheduleTickStatus::NotDue,
                eligible_rows: 0,
                pruned_rows: 0,
                next_due_at: Some(schedule.next_due_at),
                tick_count: Some(schedule.tick_count),
            };
            validate_telemetry_schedule_tick_report(&report)
                .map_err(|_| StorageError::Quota("telemetry_payload"))?;
            return Ok(report);
        }
        let cutoff = telemetry_retention_cutoff(now_unix_seconds, schedule.max_age_seconds)
            .ok_or(StorageError::Quota("telemetry_prune_refused"))?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = read_telemetry_retention_schedule(&tx, project_id, task_id)?
            .ok_or(StorageError::Quota("telemetry_schedule_refused"))?;
        if current.schedule_version != schedule.schedule_version
            || now < current.next_due_at
            || current.last_tick_at.is_some_and(|last| now < last)
        {
            return Err(StorageError::Quota("telemetry_schedule_refused"));
        }
        let _task = load_task(&tx, project_id, task_id)?;
        let rows = plan_non_event_prune(&tx, project_id, task_id, cutoff, max_rows)?;
        delete_non_event_prune(&tx, project_id, task_id, cutoff, &rows)?;
        let report = non_event_prune_report(project_id, task_id, cutoff, max_rows, rows, true)?;
        let next_tick_count = current
            .tick_count
            .checked_add(1)
            .ok_or(StorageError::Quota("telemetry_schedule"))?;
        let next_due_at = now
            .checked_add(current.interval_seconds)
            .ok_or(StorageError::Quota("telemetry_schedule"))?;
        let advanced = TelemetryRetentionSchedule {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: project_id.to_string(),
            task_id: task_id.to_string(),
            max_age_seconds: current.max_age_seconds,
            interval_seconds: current.interval_seconds,
            next_due_at,
            last_tick_at: Some(now),
            tick_count: next_tick_count,
            schedule_version: current.schedule_version,
            updated_at: now,
        };
        validate_telemetry_retention_schedule(&advanced)
            .map_err(|_| StorageError::Quota("telemetry_schedule"))?;
        let updated = tx.execute(
            "UPDATE telemetry_retention_schedules
             SET next_due_at = ?3, last_tick_at = ?4, tick_count = ?5, updated_at = ?6
             WHERE project_id = ?1 AND task_id = ?2 AND schedule_version = ?7",
            params![
                project_id,
                task_id,
                i64::try_from(next_due_at)
                    .map_err(|_| StorageError::Quota("telemetry_schedule"))?,
                now_unix_seconds,
                i64::try_from(next_tick_count)
                    .map_err(|_| StorageError::Quota("telemetry_schedule"))?,
                now_unix_seconds,
                i64::try_from(current.schedule_version)
                    .map_err(|_| StorageError::Quota("telemetry_schedule"))?,
            ],
        )?;
        if updated != 1 {
            return Err(StorageError::Quota("telemetry_schedule_refused"));
        }
        let tick_report = TelemetryScheduleTickReport {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: project_id.to_string(),
            task_id: task_id.to_string(),
            now_unix_seconds: now,
            status: ScheduleTickStatus::Ticked,
            eligible_rows: report.eligible_rows,
            pruned_rows: report.pruned_rows,
            next_due_at: Some(next_due_at),
            tick_count: Some(next_tick_count),
        };
        validate_telemetry_schedule_tick_report(&tick_report)
            .map_err(|_| StorageError::Quota("telemetry_payload"))?;
        tx.commit()?;
        Ok(tick_report)
    }
}
