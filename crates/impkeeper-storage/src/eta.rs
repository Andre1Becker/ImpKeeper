//! Source-labelled ETA bounds, derived values, read models and events.
//!
//! Round 18 (Q245–Q256): an ETA is derived only from recorded facts. A
//! configured deadline or active-work time budget (`deadline`) has priority;
//! without one the task value may come from completed history (`historical`,
//! ADR 0184). An optional agent checkpoint hint is stored as a labelled
//! inspector-only hint and never becomes the primary value; without a basis the
//! value is `unknown` and never zero or a placeholder. No value is
//! invented, no free text is parsed into an ETA and ETA writes change no task
//! status, lease, approval, grant, budget or other authority.

use std::str::FromStr;

use impkeeper_core::clock::Clock;
use impkeeper_core::event::EventType;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_core::task::TaskStatus;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::db::{Database, insert_event_row_tx, load_task};
use crate::error::StorageError;
use crate::eta_history::{MIN_ETA_HISTORY_SAMPLES, active_work, history_stats};
use crate::orchestrator::table_exists;

pub const ETA_SCHEMA_REASON: &str = "eta_schema";
/// Maximum configured bound: 366 days in seconds.
pub const MAX_ETA_BOUND_SECONDS: i64 = 366 * 24 * 60 * 60;
/// Maximum accepted agent checkpoint estimate: 30 days in seconds.
pub const MAX_AGENT_ESTIMATE_SECONDS: u64 = 30 * 24 * 60 * 60;
/// Grid used for the rounded display value and change detection (5 minutes).
pub const ETA_ROUNDING_SECONDS: i64 = 300;
pub const MAX_ETA_HISTORY: usize = 64;
pub const MAX_ETA_MODEL_CHARS: usize = 64;
pub const MAX_ETA_SLOT_CHARS: usize = 64;

const ETA_TABLES: [&str; 3] = ["eta_bounds", "eta_values", "eta_agent_hints"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EtaScope {
    Task,
    Attempt,
    Slot,
}

impl EtaScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Attempt => "attempt",
            Self::Slot => "slot",
        }
    }
}

impl FromStr for EtaScope {
    type Err = StorageError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "task" => Ok(Self::Task),
            "attempt" => Ok(Self::Attempt),
            "slot" => Ok(Self::Slot),
            _ => Err(StorageError::InvalidStoredValue("eta scope".into())),
        }
    }
}

/// Exact source labels decided by Round 18 Q245.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EtaSource {
    #[serde(rename = "deadline")]
    Deadline,
    #[serde(rename = "historical")]
    Historical,
    #[serde(rename = "agent estimate")]
    AgentEstimate,
    #[serde(rename = "unknown")]
    Unknown,
}

impl EtaSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Deadline => "deadline",
            Self::Historical => "historical",
            Self::AgentEstimate => "agent estimate",
            Self::Unknown => "unknown",
        }
    }
}

impl FromStr for EtaSource {
    type Err = StorageError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "deadline" => Ok(Self::Deadline),
            "historical" => Ok(Self::Historical),
            "agent estimate" => Ok(Self::AgentEstimate),
            "unknown" => Ok(Self::Unknown),
            _ => Err(StorageError::InvalidStoredValue("eta source".into())),
        }
    }
}

/// Coarse display stage for compact lists (detail window stays in the
/// inspector).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EtaStage {
    Unknown,
    Under15Min,
    Under1Hour,
    Under4Hours,
    Under1Day,
    Later,
}

impl EtaStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Under15Min => "under_15_min",
            Self::Under1Hour => "under_1_hour",
            Self::Under4Hours => "under_4_hours",
            Self::Under1Day => "under_1_day",
            Self::Later => "later",
        }
    }

    pub fn from_remaining(remaining_seconds: Option<i64>) -> Self {
        match remaining_seconds {
            None => Self::Unknown,
            Some(seconds) if seconds <= 15 * 60 => Self::Under15Min,
            Some(seconds) if seconds <= 60 * 60 => Self::Under1Hour,
            Some(seconds) if seconds <= 4 * 60 * 60 => Self::Under4Hours,
            Some(seconds) if seconds <= 24 * 60 * 60 => Self::Under1Day,
            Some(_) => Self::Later,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EtaAgentHint {
    pub remaining_seconds: u64,
    pub model: String,
    pub attempt: u32,
}

/// Typed read model consumed by the shared WP12 task components and through
/// scope reads by other packages. `estimated_at` is the primary bounded clock
/// time for the `deadline` and `historical` sources; `agent_hint` is inspector-only and never
/// the primary value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EtaValue {
    pub project_id: String,
    pub task_id: String,
    pub scope: EtaScope,
    pub scope_ref: String,
    pub source: EtaSource,
    pub computed_at: i64,
    pub estimated_at: Option<i64>,
    pub rounded_estimated_at: Option<i64>,
    pub remaining_seconds: Option<i64>,
    pub earliest_at: Option<i64>,
    pub latest_at: Option<i64>,
    pub coarse_stage: EtaStage,
    pub agent_hint: Option<EtaAgentHint>,
    pub sample_size: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtaBoundDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub scope: &'a str,
    pub slot: &'a str,
    pub deadline_at: Option<i64>,
    pub time_budget_seconds: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BoundRow {
    deadline_at: Option<i64>,
    time_budget_seconds: Option<i64>,
    active_seconds: i64,
    last_accounted_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StoredValue {
    seq: i64,
    source: EtaSource,
    estimated_at: Option<i64>,
    earliest_at: Option<i64>,
    latest_at: Option<i64>,
    sample_size: Option<u32>,
    agent_hint: Option<EtaAgentHint>,
}

struct Candidate {
    scope: EtaScope,
    scope_ref: String,
    source: EtaSource,
    estimated_at: Option<i64>,
    earliest_at: Option<i64>,
    latest_at: Option<i64>,
    agent_hint: Option<EtaAgentHint>,
    sample_size: Option<u32>,
}

impl Candidate {
    /// A configured upper bound, or `unknown` without one.
    fn bound(scope: EtaScope, scope_ref: String, estimated_at: Option<i64>) -> Self {
        Self {
            scope,
            scope_ref,
            source: if estimated_at.is_some() {
                EtaSource::Deadline
            } else {
                EtaSource::Unknown
            },
            estimated_at,
            earliest_at: None,
            latest_at: estimated_at,
            agent_hint: None,
            sample_size: None,
        }
    }
}

pub(crate) fn eta_schema_present(conn: &Connection) -> Result<bool, StorageError> {
    for table in ETA_TABLES {
        if !table_exists(conn, table)? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn require_eta_schema(conn: &Connection) -> Result<(), StorageError> {
    for table in ETA_TABLES {
        if !table_exists(conn, table)? {
            return Err(StorageError::InvalidInput(ETA_SCHEMA_REASON.into()));
        }
    }
    Ok(())
}

/// Validates the optional bounded structured `agent_estimate` field of a
/// checkpoint state before persistence: `{ "remaining_seconds": 1..=30d,
/// "model": token }`. A redactor that changes or drops the field fails closed
/// with `eta_estimate_redaction`; free text is never parsed into an estimate.
pub(crate) fn validate_checkpoint_agent_estimate(
    original: &Value,
    redacted: &Value,
) -> Result<(), StorageError> {
    let Some(estimate) = original.get("agent_estimate") else {
        return Ok(());
    };
    let Some(object) = estimate.as_object() else {
        return Err(StorageError::Eta("eta_estimate_bounds"));
    };
    if object.len() != 2
        || !object.contains_key("remaining_seconds")
        || !object.contains_key("model")
    {
        return Err(StorageError::Eta("eta_estimate_bounds"));
    }
    let Some(seconds) = object.get("remaining_seconds").and_then(Value::as_u64) else {
        return Err(StorageError::Eta("eta_estimate_bounds"));
    };
    if seconds == 0 || seconds > MAX_AGENT_ESTIMATE_SECONDS {
        return Err(StorageError::Eta("eta_estimate_bounds"));
    }
    let Some(model) = object.get("model").and_then(Value::as_str) else {
        return Err(StorageError::Eta("eta_model"));
    };
    if !validate_eta_model(model) {
        return Err(StorageError::Eta("eta_model"));
    }
    if redacted.get("agent_estimate") != Some(estimate) {
        return Err(StorageError::Eta("eta_estimate_redaction"));
    }
    Ok(())
}

/// Rounds a clock time to the nearest 5-minute grid. All current time-zone
/// offsets are multiples of 15 minutes, so the server UTC grid and the local
/// display grid coincide.
pub fn round_eta_to_5_min(value: i64) -> i64 {
    (value + ETA_ROUNDING_SECONDS / 2).div_euclid(ETA_ROUNDING_SECONDS) * ETA_ROUNDING_SECONDS
}

pub fn validate_eta_model(model: &str) -> bool {
    is_eta_token(model, MAX_ETA_MODEL_CHARS)
}

/// Fail-closed shape, bound and derived-value validation of one `EtaValue`
/// read-model row, shared by the read routes that serve the stored value
/// verbatim. The scope/reference shape, the bounded displayable times, the
/// source-specific null and derived-value rules and the bounded advisory
/// agent hint are checked here; the caller still checks the `project_id` and
/// `task_id` echoes against the request, because the storage readers already
/// scope every query to them.
pub fn eta_value_valid(value: &EtaValue, max_unix_seconds: i64) -> bool {
    let scope_ok = match value.scope {
        EtaScope::Task => value.scope_ref.is_empty(),
        EtaScope::Attempt => {
            !value.scope_ref.is_empty()
                && value.scope_ref.bytes().all(|b| b.is_ascii_digit())
                && (!value.scope_ref.starts_with('0') || value.scope_ref == "0")
                && value.scope_ref.parse::<u32>().is_ok()
        }
        EtaScope::Slot => is_eta_token(&value.scope_ref, MAX_ETA_SLOT_CHARS),
    };
    if !scope_ok {
        return false;
    }
    let in_bound = |v: i64| (0..=max_unix_seconds).contains(&v);
    if !in_bound(value.computed_at)
        || value.estimated_at.is_some_and(|v| !in_bound(v))
        || value.rounded_estimated_at.is_some_and(|v| !in_bound(v))
        || value.remaining_seconds.is_some_and(|v| !in_bound(v))
        || value.earliest_at.is_some_and(|v| !in_bound(v))
        || value.latest_at.is_some_and(|v| !in_bound(v))
    {
        return false;
    }
    if value.sample_size == Some(0) {
        return false;
    }
    if let Some(hint) = value.agent_hint.as_ref()
        && (!(1..=MAX_AGENT_ESTIMATE_SECONDS).contains(&hint.remaining_seconds)
            || !validate_eta_model(&hint.model))
    {
        return false;
    }
    match value.source {
        EtaSource::Unknown | EtaSource::AgentEstimate => {
            if value.estimated_at.is_some()
                || value.rounded_estimated_at.is_some()
                || value.remaining_seconds.is_some()
                || value.earliest_at.is_some()
                || value.latest_at.is_some()
                || value.coarse_stage != EtaStage::Unknown
                || value.sample_size.is_some()
            {
                return false;
            }
            if value.source == EtaSource::AgentEstimate && value.agent_hint.is_none() {
                return false;
            }
        }
        EtaSource::Deadline | EtaSource::Historical => {
            let (Some(estimated_at), Some(rounded), Some(remaining)) = (
                value.estimated_at,
                value.rounded_estimated_at,
                value.remaining_seconds,
            ) else {
                return false;
            };
            if rounded != round_eta_to_5_min(estimated_at)
                || remaining != (estimated_at - value.computed_at).max(0)
                || value.coarse_stage != EtaStage::from_remaining(Some(remaining))
            {
                return false;
            }
            if value.source == EtaSource::Deadline {
                if value.earliest_at.is_some()
                    || value.latest_at != Some(estimated_at)
                    || value.sample_size.is_some()
                {
                    return false;
                }
            } else {
                let (Some(earliest), Some(latest), Some(samples)) =
                    (value.earliest_at, value.latest_at, value.sample_size)
                else {
                    return false;
                };
                if earliest > estimated_at
                    || latest < estimated_at
                    || samples < MIN_ETA_HISTORY_SAMPLES as u32
                {
                    return false;
                }
            }
        }
    }
    true
}

fn is_eta_token(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

fn task_bound_active(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Planning | TaskStatus::Running | TaskStatus::Verifying
    )
}

/// Statuses during which no ETA is shown (Q249): waiting for approval,
/// clarification, credential or quota, paused, stopped, blocked, reconciling,
/// terminal and draft. The interface shows the wait or pause reason instead.
fn suppressed(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Draft
            | TaskStatus::Waiting
            | TaskStatus::WaitingForApproval
            | TaskStatus::WaitingForQuota
            | TaskStatus::Paused
            | TaskStatus::Reconciling
            | TaskStatus::Stopped
            | TaskStatus::Blocked
            | TaskStatus::Completed
            | TaskStatus::Failed
            | TaskStatus::Cancelled
    )
}

fn load_bound(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    scope: &str,
    slot: &str,
) -> Result<Option<BoundRow>, StorageError> {
    Ok(conn
        .query_row(
            "SELECT deadline_at, time_budget_seconds, active_seconds, last_accounted_at
             FROM eta_bounds
             WHERE project_id = ?1 AND task_id = ?2 AND scope = ?3 AND slot = ?4",
            params![project_id, task_id, scope, slot],
            |row| {
                Ok(BoundRow {
                    deadline_at: row.get(0)?,
                    time_budget_seconds: row.get(1)?,
                    active_seconds: row.get(2)?,
                    last_accounted_at: row.get(3)?,
                })
            },
        )
        .optional()?)
}

fn account_bound(bound: &mut BoundRow, active: bool, now: i64) -> bool {
    let before = bound.clone();
    if let Some(last) = bound.last_accounted_at
        && now > last
    {
        bound.active_seconds = bound.active_seconds.saturating_add(now - last);
    }
    bound.last_accounted_at = if active { Some(now) } else { None };
    *bound != before
}

fn store_bound_accounting(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    scope: &str,
    slot: &str,
    bound: &BoundRow,
    now: i64,
) -> Result<(), StorageError> {
    let _ = now;
    conn.execute(
        "UPDATE eta_bounds
         SET active_seconds = ?1, last_accounted_at = ?2
         WHERE project_id = ?3 AND task_id = ?4 AND scope = ?5 AND slot = ?6",
        params![
            bound.active_seconds,
            bound.last_accounted_at,
            project_id,
            task_id,
            scope,
            slot
        ],
    )?;
    Ok(())
}

fn upper_at(bound: &BoundRow, now: i64) -> Option<i64> {
    if let Some(deadline) = bound.deadline_at {
        if deadline > now { Some(deadline) } else { None }
    } else if let Some(budget) = bound.time_budget_seconds {
        let remaining = budget.saturating_sub(bound.active_seconds);
        if remaining > 0 {
            Some(now.saturating_add(remaining))
        } else {
            None
        }
    } else {
        None
    }
}

fn checkpoint_agent_hint(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    attempt: u32,
) -> Result<Option<EtaAgentHint>, StorageError> {
    // The hint is stored per attempt when its checkpoint is saved, so a later
    // attempt never inherits a prior attempt's estimate reference.
    let row: Option<(i64, String)> = conn
        .query_row(
            "SELECT remaining_seconds, model FROM eta_agent_hints
             WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3",
            params![project_id, task_id, i64::from(attempt)],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((seconds, model)) = row else {
        return Ok(None);
    };
    if seconds <= 0 || seconds > MAX_AGENT_ESTIMATE_SECONDS as i64 || !validate_eta_model(&model) {
        return Ok(None);
    }
    Ok(Some(EtaAgentHint {
        remaining_seconds: seconds as u64,
        model,
        attempt,
    }))
}

/// Records or clears the structured agent hint of the attempt whose checkpoint
/// just saved. Skipped silently before migration 0014 so pre-migration
/// checkpoint paths keep working.
pub(crate) fn record_checkpoint_agent_hint(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    attempt: u32,
    state: &Value,
    now: i64,
) -> Result<(), StorageError> {
    if !table_exists(conn, "eta_agent_hints")? {
        return Ok(());
    }
    let estimate = state.get("agent_estimate").and_then(Value::as_object);
    match estimate {
        Some(object) => {
            let seconds = object
                .get("remaining_seconds")
                .and_then(Value::as_u64)
                .ok_or(StorageError::Eta("eta_estimate_bounds"))?;
            let model = object
                .get("model")
                .and_then(Value::as_str)
                .ok_or(StorageError::Eta("eta_model"))?;
            conn.execute(
                "INSERT INTO eta_agent_hints
                    (project_id, task_id, attempt, remaining_seconds, model, recorded_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(project_id, task_id, attempt) DO UPDATE SET
                    remaining_seconds = excluded.remaining_seconds,
                    model = excluded.model,
                    recorded_at = excluded.recorded_at",
                params![
                    project_id,
                    task_id,
                    i64::from(attempt),
                    seconds as i64,
                    model,
                    now
                ],
            )?;
        }
        None => {
            conn.execute(
                "DELETE FROM eta_agent_hints
                 WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3",
                params![project_id, task_id, i64::from(attempt)],
            )?;
        }
    }
    Ok(())
}

fn latest_stored(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    scope: EtaScope,
    scope_ref: &str,
) -> Result<Option<StoredValue>, StorageError> {
    Ok(conn
        .query_row(
            "SELECT seq, source, estimated_at, agent_estimate_seconds, agent_model, agent_attempt,
                    earliest_at, latest_at, sample_size
             FROM eta_values
             WHERE project_id = ?1 AND task_id = ?2 AND scope = ?3 AND scope_ref = ?4
             ORDER BY seq DESC LIMIT 1",
            params![project_id, task_id, scope.as_str(), scope_ref],
            |row| {
                let seq: i64 = row.get(0)?;
                let source_text: String = row.get(1)?;
                let source = EtaSource::from_str(&source_text).map_err(|_| {
                    rusqlite::Error::FromSqlConversionFailure(
                        1,
                        rusqlite::types::Type::Text,
                        Box::new(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "unknown eta source",
                        )),
                    )
                })?;
                let estimated_at: Option<i64> = row.get(2)?;
                let agent_seconds: Option<i64> = row.get(3)?;
                let agent_model: Option<String> = row.get(4)?;
                let agent_attempt: Option<i64> = row.get(5)?;
                let agent_hint = match (agent_seconds, agent_model, agent_attempt) {
                    (Some(seconds), Some(model), Some(attempt)) if seconds > 0 && attempt >= 0 => {
                        Some(EtaAgentHint {
                            remaining_seconds: seconds as u64,
                            model,
                            attempt: attempt as u32,
                        })
                    }
                    _ => None,
                };
                Ok(StoredValue {
                    seq,
                    source,
                    estimated_at,
                    earliest_at: row.get(6)?,
                    latest_at: row.get(7)?,
                    sample_size: row.get(8)?,
                    agent_hint,
                })
            },
        )
        .optional()?)
}

#[allow(clippy::too_many_arguments)]
fn insert_value_row(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    candidate: &Candidate,
    seq: i64,
    now: i64,
) -> Result<(), StorageError> {
    let remaining = candidate.estimated_at.map(|value| (value - now).max(0));
    let hint = candidate.agent_hint.as_ref();
    conn.execute(
        "INSERT INTO eta_values
            (project_id, task_id, scope, scope_ref, seq, source, computed_at,
             estimated_at, remaining_seconds, earliest_at, latest_at,
             agent_estimate_seconds, agent_model, agent_attempt, sample_size)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            project_id,
            task_id,
            candidate.scope.as_str(),
            candidate.scope_ref,
            seq,
            candidate.source.as_str(),
            now,
            candidate.estimated_at,
            remaining,
            candidate.earliest_at,
            candidate.latest_at,
            hint.map(|hint| hint.remaining_seconds as i64),
            hint.map(|hint| hint.model.as_str()),
            hint.map(|hint| i64::from(hint.attempt)),
            candidate.sample_size.map(i64::from),
        ],
    )?;
    Ok(())
}

fn apply_candidate(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    task_version: u32,
    candidate: &Candidate,
    now: i64,
    redactor: &dyn PayloadRedactor,
) -> Result<(), StorageError> {
    let previous = latest_stored(
        conn,
        project_id,
        task_id,
        candidate.scope,
        &candidate.scope_ref,
    )?;
    let previous_source = previous
        .as_ref()
        .map(|value| value.source)
        .unwrap_or(EtaSource::Unknown);
    let previous_estimated = previous.as_ref().and_then(|value| value.estimated_at);
    let previous_rounded = previous_estimated.map(round_eta_to_5_min);
    let rounded = candidate.estimated_at.map(round_eta_to_5_min);
    let value_changed = previous_source != candidate.source || previous_rounded != rounded;
    let hint_changed = previous
        .as_ref()
        .and_then(|value| value.agent_hint.as_ref())
        != candidate.agent_hint.as_ref();
    let stored_changed = value_changed
        || hint_changed
        || previous.as_ref().is_some_and(|value| {
            value.estimated_at != candidate.estimated_at
                || value.earliest_at != candidate.earliest_at
                || value.latest_at != candidate.latest_at
                || value.sample_size != candidate.sample_size
        });
    let remaining = candidate.estimated_at.map(|value| (value - now).max(0));
    let stage = EtaStage::from_remaining(remaining);
    let hint = candidate.agent_hint.as_ref();
    let payload = json!({
        "scope": candidate.scope.as_str(),
        "scope_ref": candidate.scope_ref,
        "source": candidate.source.as_str(),
        "computed_at": now,
        "estimated_at": candidate.estimated_at,
        "rounded_estimated_at": rounded,
        "remaining_seconds": remaining,
        "earliest_at": candidate.earliest_at,
        "latest_at": candidate.latest_at,
        "coarse_stage": stage.as_str(),
        "agent_estimate_seconds": hint.map(|hint| hint.remaining_seconds),
        "agent_model": hint.map(|hint| hint.model.as_str()),
        "agent_attempt": hint.map(|hint| hint.attempt),
        "sample_size": candidate.sample_size,
    });
    // Every recomputation path is redaction-checked, including unchanged
    // values and hint-only snapshot updates, before any row or event is
    // written.
    let redacted = redactor
        .redact(&payload)
        .map_err(|_| StorageError::Eta("eta_redaction"))?;
    if redacted != payload {
        return Err(StorageError::Eta("eta_redaction"));
    }
    if previous.is_some() && !stored_changed {
        return Ok(());
    }
    let next_seq = previous.as_ref().map(|value| value.seq + 1).unwrap_or(1);
    insert_value_row(conn, project_id, task_id, candidate, next_seq, now)?;
    // An initial `unknown` from an absent row is no event: only a change of
    // source or rounded value emits one `eta_updated` event.
    let emit = value_changed && (previous.is_some() || candidate.source != EtaSource::Unknown);
    if !emit {
        return Ok(());
    }
    let payload_json = serde_json::to_string(&redacted)?;
    insert_event_row_tx(
        conn,
        project_id,
        task_id,
        EventType::EtaUpdated,
        payload,
        &payload_json,
        task_version,
        now,
    )?;
    Ok(())
}

/// Turns an unbounded task candidate into the historical estimate: median of
/// comparable completed work minus the elapsed active time, with the
/// interquartile window. An exhausted estimate or an unreliable timeline keeps
/// `unknown`.
fn apply_history(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    candidate: &mut Candidate,
    now: i64,
) -> Result<(), StorageError> {
    // A task delayed past `now` (scheduled retry) is waiting: no estimate.
    let delayed: bool = conn.query_row(
        "SELECT COALESCE(next_eligible_at > ?3, 0) FROM tasks
         WHERE project_id = ?1 AND task_id = ?2",
        params![project_id, task_id, now],
        |row| row.get(0),
    )?;
    if delayed {
        return Ok(());
    }
    let Some(work) = active_work(conn, project_id, task_id, now)? else {
        return Ok(());
    };
    let Some(stats) = history_stats(conn, project_id, task_id, now)? else {
        return Ok(());
    };
    let at = |duration: i64| now.saturating_add(duration.saturating_sub(work.seconds).max(0));
    if stats.median <= work.seconds {
        return Ok(());
    }
    candidate.source = EtaSource::Historical;
    candidate.estimated_at = Some(at(stats.median));
    candidate.earliest_at = Some(at(stats.lower_quartile));
    candidate.latest_at = Some(at(stats.upper_quartile));
    candidate.sample_size = Some(stats.sample_size);
    Ok(())
}

/// Recomputes every durable ETA scope of one task inside the caller's
/// transaction. Called only from approved recomputation triggers (task,
/// attempt and status transitions, checkpoints, steering, handover, bound
/// changes and delegation slot start/settlement); skips silently before
/// migration 0014 so previous-schema paths keep working.
pub(crate) fn recompute_eta_tx(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    redactor: &dyn PayloadRedactor,
    now: i64,
) -> Result<(), StorageError> {
    for table in ETA_TABLES {
        if !table_exists(conn, table)? {
            return Ok(());
        }
    }
    let task = load_task(conn, project_id, task_id)?;
    let suppressed = suppressed(task.status);
    let active_now = task_bound_active(task.status);

    let mut task_bound = load_bound(conn, project_id, task_id, "task", "")?;
    if let Some(bound) = task_bound.as_mut()
        && account_bound(bound, active_now, now)
    {
        store_bound_accounting(conn, project_id, task_id, "task", "", bound, now)?;
    }

    // Open and settled delegation slots of this task (if the table exists).
    // Slots whose id exceeds the ETA token bound are never persisted into ETA
    // rows or events and count as unbounded for task child aggregation.
    let mut slots: Vec<(String, String, Option<BoundRow>, bool)> = Vec::new();
    if table_exists(conn, "task_delegations")? {
        let mut stmt = conn.prepare(
            "SELECT slot, state FROM task_delegations
             WHERE project_id = ?1 AND task_id = ?2 ORDER BY slot ASC",
        )?;
        let rows = stmt
            .query_map(params![project_id, task_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (slot, state) in rows {
            let eligible = is_eta_token(&slot, MAX_ETA_SLOT_CHARS);
            let mut bound = if eligible {
                load_bound(conn, project_id, task_id, "slot", &slot)?
            } else {
                None
            };
            let slot_active = !suppressed && active_now && state == "started";
            if let Some(bound) = bound.as_mut()
                && account_bound(bound, slot_active, now)
            {
                store_bound_accounting(conn, project_id, task_id, "slot", &slot, bound, now)?;
            }
            slots.push((slot, state, bound, eligible));
        }
    }

    let hint = if suppressed {
        None
    } else {
        checkpoint_agent_hint(conn, project_id, task_id, task.attempt)?
    };

    // Task primary value: the configured task bound wins; otherwise open
    // started children combine as the latest child upper bound only when every
    // started child has a bound, so no value is invented.
    let own_estimated = if suppressed {
        None
    } else {
        task_bound.as_ref().and_then(|bound| upper_at(bound, now))
    };
    let task_estimated = if suppressed {
        None
    } else if task_bound.is_some() {
        own_estimated
    } else {
        let started: Vec<_> = slots
            .iter()
            .filter(|(_, state, _, _)| state == "started")
            .collect();
        if started.is_empty() {
            None
        } else {
            let mut latest: Option<i64> = None;
            let mut complete = true;
            for (_, _, bound, _) in &started {
                match bound.as_ref().and_then(|bound| upper_at(bound, now)) {
                    Some(value) => {
                        latest = Some(latest.map_or(value, |current| current.max(value)));
                    }
                    None => {
                        complete = false;
                        break;
                    }
                }
            }
            if complete { latest } else { None }
        }
    };
    let mut task_candidate = Candidate::bound(EtaScope::Task, String::new(), task_estimated);
    // History is the fallback only when no bound is configured at all: an
    // exhausted or incomplete bound stays `unknown`.
    let bounded = task_bound.is_some()
        || slots
            .iter()
            .any(|(_, state, bound, _)| state == "started" && bound.is_some());
    if !suppressed && !bounded {
        apply_history(conn, project_id, task_id, &mut task_candidate, now)?;
    }
    task_candidate.agent_hint = hint.clone();
    apply_candidate(
        conn,
        project_id,
        task_id,
        task.version,
        &task_candidate,
        now,
        redactor,
    )?;

    // Current attempt: only while the attempt is actively executing and a
    // task-level bound exists.
    let attempt_estimated = if active_now { own_estimated } else { None };
    let mut attempt_candidate = Candidate::bound(
        EtaScope::Attempt,
        task.attempt.to_string(),
        attempt_estimated,
    );
    attempt_candidate.agent_hint = if active_now { hint } else { None };
    apply_candidate(
        conn,
        project_id,
        task_id,
        task.version,
        &attempt_candidate,
        now,
        redactor,
    )?;

    // Previous attempts never keep a stale ETA once the current attempt moves on.
    let prior_attempts: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT scope_ref FROM eta_values
             WHERE project_id = ?1 AND task_id = ?2 AND scope = 'attempt'
             ORDER BY scope_ref ASC",
        )?;
        stmt.query_map(params![project_id, task_id], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?
    };
    let current_ref = task.attempt.to_string();
    for prior in prior_attempts {
        if prior == current_ref {
            continue;
        }
        let candidate = Candidate::bound(EtaScope::Attempt, prior, None);
        apply_candidate(
            conn,
            project_id,
            task_id,
            task.version,
            &candidate,
            now,
            redactor,
        )?;
    }

    for (slot, state, bound, eligible) in &slots {
        if !eligible {
            continue;
        }
        let estimated = if !suppressed && state == "started" {
            bound.as_ref().and_then(|bound| upper_at(bound, now))
        } else {
            None
        };
        let candidate = Candidate::bound(EtaScope::Slot, slot.clone(), estimated);
        apply_candidate(
            conn,
            project_id,
            task_id,
            task.version,
            &candidate,
            now,
            redactor,
        )?;
    }
    Ok(())
}

const VALUE_COLUMNS: &str = "project_id, task_id, scope, scope_ref, source, computed_at, \
     estimated_at, remaining_seconds, earliest_at, latest_at, \
     agent_estimate_seconds, agent_model, agent_attempt, sample_size";

fn map_value_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<EtaValue> {
    let scope_text: String = row.get(2)?;
    let scope = EtaScope::from_str(&scope_text).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "unknown eta scope",
            )),
        )
    })?;
    let source_text: String = row.get(4)?;
    let source = EtaSource::from_str(&source_text).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            4,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "unknown eta source",
            )),
        )
    })?;
    let computed_at: i64 = row.get(5)?;
    let estimated_at: Option<i64> = row.get(6)?;
    let remaining_seconds: Option<i64> = row.get(7)?;
    let earliest_at: Option<i64> = row.get(8)?;
    let latest_at: Option<i64> = row.get(9)?;
    let agent_seconds: Option<i64> = row.get(10)?;
    let agent_model: Option<String> = row.get(11)?;
    let agent_attempt: Option<i64> = row.get(12)?;
    let sample_size: Option<i64> = row.get(13)?;
    let agent_hint = match (agent_seconds, agent_model, agent_attempt) {
        (Some(seconds), Some(model), Some(attempt)) if seconds > 0 && attempt >= 0 => {
            Some(EtaAgentHint {
                remaining_seconds: seconds as u64,
                model,
                attempt: attempt as u32,
            })
        }
        _ => None,
    };
    Ok(EtaValue {
        project_id: row.get(0)?,
        task_id: row.get(1)?,
        scope,
        scope_ref: row.get(3)?,
        source,
        computed_at,
        estimated_at,
        rounded_estimated_at: estimated_at.map(round_eta_to_5_min),
        remaining_seconds,
        earliest_at,
        latest_at,
        coarse_stage: EtaStage::from_remaining(remaining_seconds),
        agent_hint,
        sample_size: sample_size.map(|value| value.max(0) as u32),
    })
}

fn synthesized_unknown(
    project_id: &str,
    task_id: &str,
    scope: EtaScope,
    scope_ref: &str,
) -> EtaValue {
    EtaValue {
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        scope,
        scope_ref: scope_ref.to_string(),
        source: EtaSource::Unknown,
        computed_at: 0,
        estimated_at: None,
        rounded_estimated_at: None,
        remaining_seconds: None,
        earliest_at: None,
        latest_at: None,
        coarse_stage: EtaStage::Unknown,
        agent_hint: None,
        sample_size: None,
    }
}

fn latest_value(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    scope: EtaScope,
    scope_ref: &str,
) -> Result<Option<EtaValue>, StorageError> {
    let sql = format!(
        "SELECT {VALUE_COLUMNS} FROM eta_values
         WHERE project_id = ?1 AND task_id = ?2 AND scope = ?3 AND scope_ref = ?4
         ORDER BY seq DESC LIMIT 1"
    );
    Ok(conn
        .query_row(
            &sql,
            params![project_id, task_id, scope.as_str(), scope_ref],
            map_value_row,
        )
        .optional()?)
}

impl Database {
    /// Explicit trusted-host configuration of either an absolute deadline or an
    /// active-work time budget for a task or an open delegation slot. Replaces
    /// any prior bound for that scope; changes no task status, lease, approval,
    /// grant, budget or other authority and bumps no task version.
    pub fn set_eta_bound(
        &mut self,
        draft: EtaBoundDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<EtaValue, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_eta_schema(&tx)?;
        let task = load_task(&tx, draft.project_id, draft.task_id)?;
        let now = clock.now_unix_seconds();
        let scope = match (draft.scope, draft.slot) {
            ("task", "") => EtaScope::Task,
            ("slot", slot) if is_eta_token(slot, MAX_ETA_SLOT_CHARS) => EtaScope::Slot,
            _ => return Err(StorageError::Eta("eta_scope")),
        };
        if scope == EtaScope::Slot {
            let state: Option<String> = tx
                .query_row(
                    "SELECT state FROM task_delegations
                     WHERE project_id = ?1 AND task_id = ?2 AND slot = ?3",
                    params![draft.project_id, draft.task_id, draft.slot],
                    |row| row.get(0),
                )
                .optional()?;
            match state.as_deref() {
                None => return Err(StorageError::Eta("eta_slot_missing")),
                Some("started") => {}
                Some(_) => return Err(StorageError::Eta("eta_slot_settled")),
            }
        }
        match (draft.deadline_at, draft.time_budget_seconds) {
            (Some(deadline), None) => {
                if deadline <= now {
                    return Err(StorageError::Eta("eta_bound"));
                }
            }
            (None, Some(budget)) => {
                if !(1..=MAX_ETA_BOUND_SECONDS).contains(&budget) {
                    return Err(StorageError::Eta("eta_bound"));
                }
            }
            _ => return Err(StorageError::Eta("eta_bound")),
        }
        let last_accounted_at = if task_bound_active(task.status) {
            Some(now)
        } else {
            None
        };
        tx.execute(
            "INSERT INTO eta_bounds
                (project_id, task_id, scope, slot, deadline_at, time_budget_seconds,
                 active_seconds, last_accounted_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8)
             ON CONFLICT(project_id, task_id, scope, slot) DO UPDATE SET
                deadline_at = excluded.deadline_at,
                time_budget_seconds = excluded.time_budget_seconds,
                active_seconds = 0,
                last_accounted_at = excluded.last_accounted_at,
                updated_at = excluded.updated_at",
            params![
                draft.project_id,
                draft.task_id,
                scope.as_str(),
                draft.slot,
                draft.deadline_at,
                draft.time_budget_seconds,
                last_accounted_at,
                now
            ],
        )?;
        recompute_eta_tx(&tx, draft.project_id, draft.task_id, redactor, now)?;
        tx.commit()?;
        let value = latest_value(
            &self.conn,
            draft.project_id,
            draft.task_id,
            scope,
            draft.slot,
        )?
        .unwrap_or_else(|| synthesized_unknown(draft.project_id, draft.task_id, scope, draft.slot));
        Ok(value)
    }

    pub fn task_eta(&self, project_id: &str, task_id: &str) -> Result<EtaValue, StorageError> {
        require_eta_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        Ok(
            latest_value(&self.conn, project_id, task_id, EtaScope::Task, "")?
                .unwrap_or_else(|| synthesized_unknown(project_id, task_id, EtaScope::Task, "")),
        )
    }

    pub fn attempt_eta(
        &self,
        project_id: &str,
        task_id: &str,
        attempt: u32,
    ) -> Result<EtaValue, StorageError> {
        require_eta_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        let exists: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM task_attempts
                 WHERE project_id = ?1 AND task_id = ?2 AND attempt_number = ?3",
                params![project_id, task_id, i64::from(attempt)],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Err(StorageError::Eta("eta_attempt_missing"));
        }
        let reference = attempt.to_string();
        Ok(latest_value(
            &self.conn,
            project_id,
            task_id,
            EtaScope::Attempt,
            &reference,
        )?
        .unwrap_or_else(|| synthesized_unknown(project_id, task_id, EtaScope::Attempt, &reference)))
    }

    pub fn slot_eta(
        &self,
        project_id: &str,
        task_id: &str,
        slot: &str,
    ) -> Result<EtaValue, StorageError> {
        require_eta_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        let exists: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM task_delegations
                 WHERE project_id = ?1 AND task_id = ?2 AND slot = ?3",
                params![project_id, task_id, slot],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Err(StorageError::Eta("eta_slot_missing"));
        }
        Ok(
            latest_value(&self.conn, project_id, task_id, EtaScope::Slot, slot)?
                .unwrap_or_else(|| synthesized_unknown(project_id, task_id, EtaScope::Slot, slot)),
        )
    }

    /// At most the 64 most recent persisted ETA rows of one task, oldest first.
    pub fn list_eta_history(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<EtaValue>, StorageError> {
        require_eta_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        let sql = format!(
            "SELECT {VALUE_COLUMNS} FROM eta_values
             WHERE project_id = ?1 AND task_id = ?2
             ORDER BY rowid DESC LIMIT ?3"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt
            .query_map(
                params![project_id, task_id, MAX_ETA_HISTORY as i64],
                map_value_row,
            )?
            .collect::<Result<Vec<EtaValue>, _>>()?;
        rows.reverse();
        Ok(rows)
    }
}
