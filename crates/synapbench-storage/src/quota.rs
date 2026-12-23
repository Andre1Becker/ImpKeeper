//! WP06 quota/budget ledger, `waiting_for_quota` transition, failover decision
//! explanations and durable circuit-breaker state. All APIs are schema-15
//! gated, fail closed with fixed `quota_*`/`failover_*` labels, never call a
//! provider or model and never sleep.

use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use synapbench_core::clock::Clock;
use synapbench_core::event::EventType;
use synapbench_core::quota::{
    FailureClass, LimitScope, MAX_FAILOVER_EXCLUSIONS, MAX_QUOTA_NOTE_CHARS,
    MAX_QUOTA_RESERVATION_LINES, MAX_QUOTA_TOKEN_CHARS, MAX_QUOTA_WAIT_SECONDS, ProjectPolicy,
    QuotaLabel, QuotaWindow, ReservationState, RouteMode, ThresholdStage, valid_quota_window_label,
};
use synapbench_core::redaction::PayloadRedactor;
use synapbench_core::task::{ResumePolicy, TaskStatus, WaitReason};

use crate::db::{Database, Task, insert_event_row_tx, load_task};
use crate::error::StorageError;
use crate::orchestrator::table_exists;

pub const QUOTA_FAILOVER_SCHEMA_REASON: &str = "quota_failover_schema";
pub const MAX_QUOTA_SCOPE_REF_CHARS: usize = 128;
pub const MAX_QUOTA_RESERVATION_ID_CHARS: usize = 64;
pub const MAX_QUOTA_AMOUNT: u64 = 1_000_000_000_000;
pub const MAX_QUOTA_LIST: usize = 256;
pub const MAX_BREAKER_CONSECUTIVE_FAILURES: u32 = 1_000_000;

const QUOTA_TABLES: [&str; 4] = [
    "quota_snapshots",
    "quota_reservations",
    "failover_decisions",
    "circuit_breaker_state",
];

const WAIT_SOURCES: [&str; 4] = [
    "reported_reset",
    "backoff_jitter",
    "backoff_wait_limit",
    "manual",
];

pub(crate) fn require_quota_schema(conn: &Connection) -> Result<(), StorageError> {
    for table in QUOTA_TABLES {
        if !table_exists(conn, table)? {
            return Err(StorageError::InvalidInput(
                QUOTA_FAILOVER_SCHEMA_REASON.into(),
            ));
        }
    }
    Ok(())
}

pub(crate) fn validate_wait_fields(
    draft: &QuotaWaitDraft<'_>,
    now: i64,
) -> Result<(), StorageError> {
    if !matches!(draft.reason, WaitReason::Quota | WaitReason::Budget) {
        return Err(StorageError::Quota("quota_wait_reason"));
    }
    if !WAIT_SOURCES.contains(&draft.wait_source) {
        return Err(StorageError::Quota("quota_wait_source"));
    }
    match draft.wait_source {
        "manual" => {
            if draft.next_eligible_at.is_some() {
                return Err(StorageError::Quota("quota_wait_time"));
            }
        }
        "reported_reset" => match draft.next_eligible_at {
            Some(at) if at >= now => {}
            _ => return Err(StorageError::Quota("quota_wait_time")),
        },
        _ => match draft.next_eligible_at {
            Some(at) if at > now && at.saturating_sub(now) <= MAX_QUOTA_WAIT_SECONDS => {}
            _ => return Err(StorageError::Quota("quota_wait_time")),
        },
    }
    Ok(())
}

pub(crate) fn validate_wait_task(
    tx: &Connection,
    task: &Task,
    expected_version: u32,
) -> Result<(), StorageError> {
    if task.version != expected_version {
        return Err(StorageError::VersionConflict {
            task_id: task.task_id.clone(),
            expected: expected_version,
            found: task.version,
        });
    }
    crate::drift::require_stagnation_clear(tx, task)?;
    if task.status.is_terminal()
        || matches!(
            task.status,
            TaskStatus::Draft | TaskStatus::Paused | TaskStatus::Stopped | TaskStatus::Reconciling
        )
    {
        return Err(StorageError::InvalidTaskTransition {
            task_id: task.task_id.clone(),
            from: task.status.as_str().to_string(),
            to: "waiting_for_quota".to_string(),
        });
    }
    Ok(())
}

pub(crate) fn write_wait_tx(
    tx: &Connection,
    draft: &QuotaWaitDraft<'_>,
    task: &Task,
    now: i64,
    redactor: &dyn PayloadRedactor,
) -> Result<Task, StorageError> {
    let new_version = task.version + 1;
    tx.execute(
        "DELETE FROM task_leases WHERE task_id = ?1",
        params![draft.task_id],
    )?;
    tx.execute(
        "UPDATE tasks
         SET status = 'waiting_for_quota', wait_reason = ?1, resume_policy = ?2,
             next_eligible_at = ?3, version = ?4, updated_at = ?5
         WHERE task_id = ?6",
        params![
            draft.reason.as_str(),
            draft.resume_policy.as_str(),
            draft.next_eligible_at,
            i64::from(new_version),
            now,
            draft.task_id
        ],
    )?;
    let payload = json!({
        "from": task.status.as_str(),
        "to": "waiting_for_quota",
        "reason": draft.reason.as_str(),
        "resume_policy": draft.resume_policy.as_str(),
        "next_eligible_at": draft.next_eligible_at,
        "wait_source": draft.wait_source,
    });
    let payload =
        redact_unchanged(redactor, &payload).map_err(|_| StorageError::Quota("quota_redaction"))?;
    let payload_json = serde_json::to_string(&payload)?;
    insert_event_row_tx(
        tx,
        draft.project_id,
        draft.task_id,
        EventType::TaskStatusChanged,
        payload,
        &payload_json,
        new_version,
        now,
    )?;
    crate::eta::recompute_eta_tx(tx, draft.project_id, draft.task_id, redactor, now)?;
    Ok(Task {
        status: TaskStatus::WaitingForQuota,
        version: new_version,
        wait_reason: Some(draft.reason.as_str().to_string()),
        resume_policy: draft.resume_policy,
        next_eligible_at: draft.next_eligible_at,
        updated_at: now,
        ..task.clone()
    })
}

fn is_token(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

pub(crate) fn validate_token(
    label: &'static str,
    value: &str,
    max_chars: usize,
) -> Result<(), StorageError> {
    if is_token(value, max_chars) {
        Ok(())
    } else {
        Err(StorageError::Quota(label))
    }
}

fn validate_note(value: &str) -> Result<(), StorageError> {
    if value.is_empty()
        || value.chars().count() > MAX_QUOTA_NOTE_CHARS
        || value.chars().any(char::is_control)
    {
        return Err(StorageError::Quota("failover_note"));
    }
    Ok(())
}

fn redact_text(redactor: &dyn PayloadRedactor, value: &str) -> Result<String, StorageError> {
    let redacted = redactor
        .redact(&Value::String(value.to_string()))
        .map_err(|_| StorageError::Quota("failover_redaction"))?;
    redacted
        .as_str()
        .map(str::to_string)
        .ok_or(StorageError::Quota("failover_redaction"))
}

fn redact_unchanged(redactor: &dyn PayloadRedactor, value: &Value) -> Result<Value, StorageError> {
    let redacted = redactor
        .redact(value)
        .map_err(|_| StorageError::Quota("failover_redaction"))?;
    if &redacted != value {
        return Err(StorageError::Quota("failover_redaction"));
    }
    Ok(redacted)
}

// ---------------------------------------------------------------------------
// Quota snapshots
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuotaSnapshot {
    pub project_id: String,
    pub scope: LimitScope,
    pub scope_ref: String,
    pub window: QuotaWindow,
    pub seq: u32,
    pub label: QuotaLabel,
    pub limit_value: Option<u64>,
    pub used_value: Option<u64>,
    pub reset_at: Option<i64>,
    pub recorded_at: i64,
    pub window_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaSnapshotDraft<'a> {
    pub project_id: &'a str,
    pub scope: LimitScope,
    pub scope_ref: &'a str,
    pub window: QuotaWindow,
    pub label: QuotaLabel,
    pub limit_value: Option<u64>,
    pub used_value: Option<u64>,
    pub reset_at: Option<i64>,
    pub window_label: Option<&'a str>,
}

const SNAPSHOT_COLUMNS_WITH_WINDOW_LABEL: &str = "project_id, scope, window, seq, label, \
     limit_value, used_value, reset_at, scope_ref, recorded_at, window_label";
const SNAPSHOT_COLUMNS_WITHOUT_WINDOW_LABEL: &str = "project_id, scope, window, seq, label, \
     limit_value, used_value, reset_at, scope_ref, recorded_at, NULL AS window_label";

fn has_quota_window_label_column(conn: &Connection) -> Result<bool, StorageError> {
    let mut stmt = conn.prepare("PRAGMA table_info(quota_snapshots)")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == "window_label" {
            return Ok(true);
        }
    }
    Ok(false)
}

fn snapshot_columns(has_window_label: bool) -> &'static str {
    if has_window_label {
        SNAPSHOT_COLUMNS_WITH_WINDOW_LABEL
    } else {
        SNAPSHOT_COLUMNS_WITHOUT_WINDOW_LABEL
    }
}

fn snapshot_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<QuotaSnapshot> {
    let scope_text: String = row.get(1)?;
    let window_text: String = row.get(2)?;
    let label_text: String = row.get(4)?;
    let scope = LimitScope::from_str(&scope_text).map_err(|_| {
        rusqlite::Error::InvalidColumnType(1, "scope".into(), rusqlite::types::Type::Text)
    })?;
    let window = QuotaWindow::from_str(&window_text).map_err(|_| {
        rusqlite::Error::InvalidColumnType(2, "window".into(), rusqlite::types::Type::Text)
    })?;
    let label = QuotaLabel::from_str(&label_text).map_err(|_| {
        rusqlite::Error::InvalidColumnType(4, "label".into(), rusqlite::types::Type::Text)
    })?;
    let limit: Option<i64> = row.get(5)?;
    let used: Option<i64> = row.get(6)?;
    Ok(QuotaSnapshot {
        project_id: row.get(0)?,
        scope,
        scope_ref: row.get(8)?,
        window,
        seq: row.get(3)?,
        label,
        limit_value: limit.map(|value| value as u64),
        used_value: used.map(|value| value as u64),
        reset_at: row.get(7)?,
        recorded_at: row.get(9)?,
        window_label: row.get(10)?,
    })
}

impl Database {
    /// Explicit schema gate for the quota/failover tables. Fails closed with
    /// `InvalidInput("quota_failover_schema")` before migration 0015.
    pub fn ensure_quota_failover_schema(&self) -> Result<(), StorageError> {
        require_quota_schema(&self.conn)
    }

    /// Read-only probe for the schema-34 provider-declared plan quota window
    /// label column on `quota_snapshots`.
    pub fn has_quota_window_label_schema(&self) -> Result<bool, StorageError> {
        require_quota_schema(&self.conn)?;
        has_quota_window_label_column(&self.conn)
    }

    pub fn record_quota_snapshot(
        &mut self,
        draft: QuotaSnapshotDraft<'_>,
        clock: &dyn Clock,
    ) -> Result<QuotaSnapshot, StorageError> {
        require_quota_schema(&self.conn)?;
        validate_token(
            "quota_scope_ref",
            draft.scope_ref,
            MAX_QUOTA_SCOPE_REF_CHARS,
        )?;
        let has_window_label = has_quota_window_label_column(&self.conn)?;
        if let Some(label) = draft.window_label {
            if !has_window_label {
                return Err(StorageError::Quota("quota_window_schema"));
            }
            if !valid_quota_window_label(label) {
                return Err(StorageError::Quota("quota_window_label"));
            }
        }
        let now = clock.now_unix_seconds();
        match draft.label {
            QuotaLabel::Unknown => {
                if draft.limit_value.is_some() || draft.used_value.is_some() {
                    return Err(StorageError::Quota("quota_snapshot"));
                }
                if draft.reset_at.is_some() {
                    return Err(StorageError::Quota("quota_reset"));
                }
            }
            _ => {
                let (Some(limit), Some(used)) = (draft.limit_value, draft.used_value) else {
                    return Err(StorageError::Quota("quota_snapshot"));
                };
                if limit == 0 || limit > MAX_QUOTA_AMOUNT || used > MAX_QUOTA_AMOUNT {
                    return Err(StorageError::Quota("quota_snapshot"));
                }
                if let Some(reset) = draft.reset_at
                    && reset <= now
                {
                    return Err(StorageError::Quota("quota_reset"));
                }
            }
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let next_seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM quota_snapshots
             WHERE project_id = ?1 AND scope = ?2 AND scope_ref = ?3 AND window = ?4",
            params![
                draft.project_id,
                draft.scope.as_str(),
                draft.scope_ref,
                draft.window.as_str()
            ],
            |row| row.get(0),
        )?;
        if has_window_label {
            tx.execute(
                "INSERT INTO quota_snapshots
                    (project_id, scope, scope_ref, window, seq, label, limit_value,
                     used_value, reset_at, recorded_at, window_label)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    draft.project_id,
                    draft.scope.as_str(),
                    draft.scope_ref,
                    draft.window.as_str(),
                    next_seq,
                    draft.label.as_str(),
                    draft.limit_value.map(|value| value as i64),
                    draft.used_value.map(|value| value as i64),
                    draft.reset_at,
                    now,
                    draft.window_label
                ],
            )?;
        } else {
            tx.execute(
                "INSERT INTO quota_snapshots
                    (project_id, scope, scope_ref, window, seq, label, limit_value,
                     used_value, reset_at, recorded_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    draft.project_id,
                    draft.scope.as_str(),
                    draft.scope_ref,
                    draft.window.as_str(),
                    next_seq,
                    draft.label.as_str(),
                    draft.limit_value.map(|value| value as i64),
                    draft.used_value.map(|value| value as i64),
                    draft.reset_at,
                    now
                ],
            )?;
        }
        tx.commit()?;
        Ok(QuotaSnapshot {
            project_id: draft.project_id.to_string(),
            scope: draft.scope,
            scope_ref: draft.scope_ref.to_string(),
            window: draft.window,
            seq: next_seq as u32,
            label: draft.label,
            limit_value: draft.limit_value,
            used_value: draft.used_value,
            reset_at: draft.reset_at,
            recorded_at: now,
            window_label: draft.window_label.map(str::to_string),
        })
    }

    pub fn latest_quota_snapshot(
        &self,
        project_id: &str,
        scope: LimitScope,
        scope_ref: &str,
        window: QuotaWindow,
    ) -> Result<Option<QuotaSnapshot>, StorageError> {
        require_quota_schema(&self.conn)?;
        validate_token("quota_scope_ref", scope_ref, MAX_QUOTA_SCOPE_REF_CHARS)?;
        let has_window_label = has_quota_window_label_column(&self.conn)?;
        let sql = format!(
            "SELECT {}
             FROM quota_snapshots
             WHERE project_id = ?1 AND scope = ?2 AND scope_ref = ?3 AND window = ?4
             ORDER BY seq DESC LIMIT 1",
            snapshot_columns(has_window_label)
        );
        self.conn
            .query_row(
                &sql,
                params![project_id, scope.as_str(), scope_ref, window.as_str()],
                snapshot_from_row,
            )
            .optional()
            .map_err(StorageError::from)
    }

    pub fn list_quota_snapshots(
        &self,
        project_id: &str,
    ) -> Result<Vec<QuotaSnapshot>, StorageError> {
        require_quota_schema(&self.conn)?;
        let has_window_label = has_quota_window_label_column(&self.conn)?;
        let sql = format!(
            "SELECT {}
             FROM quota_snapshots
             WHERE project_id = ?1
             ORDER BY scope, scope_ref, window, seq
             LIMIT ?2",
            snapshot_columns(has_window_label)
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![project_id, MAX_QUOTA_LIST as i64],
            snapshot_from_row,
        )?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }

    /// Contract-version-7 read-only listing of the latest quota snapshot per
    /// `(scope, scope_ref, window)` for one project, in ascending
    /// `scope`/`scope_ref`/`window` order, capped at `MAX_QUOTA_LIST` rows with
    /// a truncation flag (fetching one extra row). Fails closed with
    /// `quota_window_schema` before migration 0034.
    pub fn list_latest_quota_snapshots_bounded(
        &self,
        project_id: &str,
    ) -> Result<(Vec<QuotaSnapshot>, bool), StorageError> {
        require_quota_schema(&self.conn)?;
        if !has_quota_window_label_column(&self.conn)? {
            return Err(StorageError::Quota("quota_window_schema"));
        }
        let mut stmt = self.conn.prepare(
            "SELECT s.project_id, s.scope, s.window, s.seq, s.label, s.limit_value,
                    s.used_value, s.reset_at, s.scope_ref, s.recorded_at, s.window_label
             FROM quota_snapshots s
             JOIN (
                 SELECT project_id, scope, scope_ref, window, MAX(seq) AS max_seq
                 FROM quota_snapshots
                 WHERE project_id = ?1
                 GROUP BY project_id, scope, scope_ref, window
             ) m
               ON s.project_id = m.project_id
              AND s.scope = m.scope
              AND s.scope_ref = m.scope_ref
              AND s.window = m.window
              AND s.seq = m.max_seq
             WHERE s.project_id = ?1
             ORDER BY s.scope, s.scope_ref, s.window
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(
            params![project_id, (MAX_QUOTA_LIST + 1) as i64],
            snapshot_from_row,
        )?;
        let mut snapshots = Vec::new();
        for row in rows {
            snapshots.push(row?);
        }
        let truncated = snapshots.len() > MAX_QUOTA_LIST;
        snapshots.truncate(MAX_QUOTA_LIST);
        Ok((snapshots, truncated))
    }
}

// ---------------------------------------------------------------------------
// Reservation/settlement ledger
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaLineDraft<'a> {
    pub scope: LimitScope,
    pub scope_ref: &'a str,
    pub window: QuotaWindow,
    pub amount: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaReserveDraft<'a> {
    pub project_id: &'a str,
    pub reservation_id: &'a str,
    pub lines: &'a [QuotaLineDraft<'a>],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuotaReservationLine {
    pub project_id: String,
    pub reservation_id: String,
    pub line: u32,
    pub scope: LimitScope,
    pub scope_ref: String,
    pub window: QuotaWindow,
    pub amount: u64,
    pub state: ReservationState,
    pub actual_amount: Option<u64>,
    pub created_at: i64,
    pub resolved_at: Option<i64>,
}

fn reservation_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<QuotaReservationLine> {
    let scope_text: String = row.get(3)?;
    let window_text: String = row.get(5)?;
    let state_text: String = row.get(7)?;
    let scope = LimitScope::from_str(&scope_text).map_err(|_| {
        rusqlite::Error::InvalidColumnType(3, "scope".into(), rusqlite::types::Type::Text)
    })?;
    let window = QuotaWindow::from_str(&window_text).map_err(|_| {
        rusqlite::Error::InvalidColumnType(5, "window".into(), rusqlite::types::Type::Text)
    })?;
    let state = ReservationState::from_str(&state_text).map_err(|_| {
        rusqlite::Error::InvalidColumnType(7, "state".into(), rusqlite::types::Type::Text)
    })?;
    let amount: i64 = row.get(6)?;
    let actual: Option<i64> = row.get(8)?;
    Ok(QuotaReservationLine {
        project_id: row.get(0)?,
        reservation_id: row.get(1)?,
        line: row.get(2)?,
        scope,
        scope_ref: row.get(4)?,
        window,
        amount: amount as u64,
        state,
        actual_amount: actual.map(|value| value as u64),
        created_at: row.get(9)?,
        resolved_at: row.get(10)?,
    })
}

const RESERVATION_SELECT: &str = "SELECT project_id, reservation_id, line, scope, scope_ref,
        window, amount, state, actual_amount, created_at, resolved_at
    FROM quota_reservations";

fn validate_reservation_id(reservation_id: &str) -> Result<(), StorageError> {
    validate_token(
        "quota_reservation_id",
        reservation_id,
        MAX_QUOTA_RESERVATION_ID_CHARS,
    )
}

fn load_reservation_lines(
    tx: &Connection,
    project_id: &str,
    reservation_id: &str,
) -> Result<Vec<QuotaReservationLine>, StorageError> {
    let mut stmt = tx.prepare(&format!(
        "{RESERVATION_SELECT}
         WHERE project_id = ?1 AND reservation_id = ?2 ORDER BY line ASC"
    ))?;
    let rows = stmt.query_map(params![project_id, reservation_id], reservation_from_row)?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(StorageError::from)
}

/// Ledger consumption for one key: reserved amounts plus settled actual
/// amounts. Released rows debit nothing.
fn ledger_committed(
    conn: &Connection,
    project_id: &str,
    scope: LimitScope,
    scope_ref: &str,
    window: QuotaWindow,
) -> Result<u128, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT amount, actual_amount, state FROM quota_reservations
         WHERE project_id = ?1 AND scope = ?2 AND scope_ref = ?3 AND window = ?4
           AND state IN ('reserved', 'settled')",
    )?;
    let rows = stmt.query_map(
        params![project_id, scope.as_str(), scope_ref, window.as_str()],
        |row| {
            let amount: i64 = row.get(0)?;
            let actual: Option<i64> = row.get(1)?;
            let state: String = row.get(2)?;
            Ok((amount as u64, actual.map(|value| value as u64), state))
        },
    )?;
    let mut total: u128 = 0;
    for row in rows {
        let (amount, actual, state) = row?;
        total += if state == "settled" {
            u128::from(actual.unwrap_or(amount))
        } else {
            u128::from(amount)
        };
    }
    Ok(total)
}

fn latest_limit(
    conn: &Connection,
    project_id: &str,
    scope: LimitScope,
    scope_ref: &str,
    window: QuotaWindow,
) -> Result<(u64, u64), StorageError> {
    let snapshot = conn
        .query_row(
            "SELECT label, limit_value, used_value FROM quota_snapshots
             WHERE project_id = ?1 AND scope = ?2 AND scope_ref = ?3 AND window = ?4
             ORDER BY seq DESC LIMIT 1",
            params![project_id, scope.as_str(), scope_ref, window.as_str()],
            |row| {
                let label: String = row.get(0)?;
                let limit: Option<i64> = row.get(1)?;
                let used: Option<i64> = row.get(2)?;
                Ok((label, limit, used))
            },
        )
        .optional()?;
    let Some((label, limit, used)) = snapshot else {
        return Err(StorageError::Quota("quota_limit_missing"));
    };
    if label == QuotaLabel::Unknown.as_str() {
        return Err(StorageError::Quota("quota_limit_unknown"));
    }
    let (Some(limit), Some(used)) = (limit, used) else {
        return Err(StorageError::Quota("quota_limit_unknown"));
    };
    Ok((limit as u64, used as u64))
}

impl Database {
    pub fn reserve_quota(
        &mut self,
        draft: QuotaReserveDraft<'_>,
        clock: &dyn Clock,
    ) -> Result<Vec<QuotaReservationLine>, StorageError> {
        require_quota_schema(&self.conn)?;
        validate_reservation_id(draft.reservation_id)?;
        if draft.lines.is_empty() || draft.lines.len() > MAX_QUOTA_RESERVATION_LINES {
            return Err(StorageError::Quota("quota_line"));
        }
        for line in draft.lines {
            validate_token("quota_scope_ref", line.scope_ref, MAX_QUOTA_SCOPE_REF_CHARS)?;
        }
        for line in draft.lines {
            if line.amount == 0 || line.amount > MAX_QUOTA_AMOUNT {
                return Err(StorageError::Quota("quota_amount"));
            }
        }
        for (index, line) in draft.lines.iter().enumerate() {
            if draft.lines[index + 1..].iter().any(|other| {
                other.scope == line.scope
                    && other.scope_ref == line.scope_ref
                    && other.window == line.window
            }) {
                return Err(StorageError::Quota("quota_line"));
            }
        }
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM quota_reservations
                 WHERE project_id = ?1 AND reservation_id = ?2 LIMIT 1",
                params![draft.project_id, draft.reservation_id],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_some() {
            return Err(StorageError::Quota("quota_duplicate_reservation"));
        }
        // Fixed validation order: every line's latest snapshot and known label
        // first, then the consumption bracket for every line.
        let mut limits = Vec::with_capacity(draft.lines.len());
        for line in draft.lines {
            limits.push(latest_limit(
                &tx,
                draft.project_id,
                line.scope,
                line.scope_ref,
                line.window,
            )?);
        }
        for (line, (limit, used)) in draft.lines.iter().zip(limits.iter()) {
            let ledger = ledger_committed(
                &tx,
                draft.project_id,
                line.scope,
                line.scope_ref,
                line.window,
            )?;
            let bracket = u128::from(*used).max(ledger);
            if bracket + u128::from(line.amount) > u128::from(*limit) {
                return Err(StorageError::Quota("quota_exceeded"));
            }
        }
        for (index, line) in draft.lines.iter().enumerate() {
            tx.execute(
                "INSERT INTO quota_reservations
                    (project_id, reservation_id, line, scope, scope_ref, window,
                     amount, state, actual_amount, created_at, resolved_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'reserved', NULL, ?8, NULL)",
                params![
                    draft.project_id,
                    draft.reservation_id,
                    index as i64,
                    line.scope.as_str(),
                    line.scope_ref,
                    line.window.as_str(),
                    line.amount as i64,
                    now
                ],
            )?;
        }
        let lines = load_reservation_lines(&tx, draft.project_id, draft.reservation_id)?;
        tx.commit()?;
        Ok(lines)
    }

    pub fn settle_quota(
        &mut self,
        project_id: &str,
        reservation_id: &str,
        actuals: &[u64],
        clock: &dyn Clock,
    ) -> Result<Vec<QuotaReservationLine>, StorageError> {
        require_quota_schema(&self.conn)?;
        validate_reservation_id(reservation_id)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let lines = load_reservation_lines(&tx, project_id, reservation_id)?;
        if lines.is_empty() {
            return Err(StorageError::Quota("quota_reservation_missing"));
        }
        if lines
            .iter()
            .any(|line| line.state != ReservationState::Reserved)
        {
            return Err(StorageError::Quota("quota_reservation_state"));
        }
        if actuals.len() != lines.len() {
            return Err(StorageError::Quota("quota_actual_mismatch"));
        }
        for actual in actuals {
            if *actual > MAX_QUOTA_AMOUNT {
                return Err(StorageError::Quota("quota_amount"));
            }
        }
        for (line, actual) in lines.iter().zip(actuals.iter()) {
            if *actual > line.amount {
                let (limit, used) =
                    latest_limit(&tx, project_id, line.scope, &line.scope_ref, line.window)?;
                let ledger =
                    ledger_committed(&tx, project_id, line.scope, &line.scope_ref, line.window)?;
                let bracket = u128::from(used).max(ledger);
                let extra = u128::from(*actual - line.amount);
                if bracket + extra > u128::from(limit) {
                    return Err(StorageError::Quota("quota_exceeded"));
                }
            }
        }
        for (line, actual) in lines.iter().zip(actuals.iter()) {
            tx.execute(
                "UPDATE quota_reservations
                 SET state = 'settled', actual_amount = ?1, resolved_at = ?2
                 WHERE project_id = ?3 AND reservation_id = ?4 AND line = ?5",
                params![
                    *actual as i64,
                    now,
                    project_id,
                    reservation_id,
                    i64::from(line.line)
                ],
            )?;
        }
        let settled = load_reservation_lines(&tx, project_id, reservation_id)?;
        tx.commit()?;
        Ok(settled)
    }

    pub fn release_quota(
        &mut self,
        project_id: &str,
        reservation_id: &str,
        clock: &dyn Clock,
    ) -> Result<Vec<QuotaReservationLine>, StorageError> {
        require_quota_schema(&self.conn)?;
        validate_reservation_id(reservation_id)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let lines = load_reservation_lines(&tx, project_id, reservation_id)?;
        if lines.is_empty() {
            return Err(StorageError::Quota("quota_reservation_missing"));
        }
        if lines
            .iter()
            .all(|line| line.state == ReservationState::Released)
        {
            tx.commit()?;
            return Ok(lines);
        }
        if lines
            .iter()
            .any(|line| line.state != ReservationState::Reserved)
        {
            return Err(StorageError::Quota("quota_reservation_state"));
        }
        tx.execute(
            "UPDATE quota_reservations
             SET state = 'released', actual_amount = 0, resolved_at = ?1
             WHERE project_id = ?2 AND reservation_id = ?3",
            params![now, project_id, reservation_id],
        )?;
        let released = load_reservation_lines(&tx, project_id, reservation_id)?;
        tx.commit()?;
        Ok(released)
    }

    pub fn list_quota_reservation_lines(
        &self,
        project_id: &str,
        reservation_id: &str,
    ) -> Result<Vec<QuotaReservationLine>, StorageError> {
        require_quota_schema(&self.conn)?;
        validate_reservation_id(reservation_id)?;
        let lines = load_reservation_lines(&self.conn, project_id, reservation_id)?;
        if lines.is_empty() {
            return Err(StorageError::Quota("quota_reservation_missing"));
        }
        Ok(lines)
    }
}

// ---------------------------------------------------------------------------
// waiting_for_quota transition
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaWaitDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_version: u32,
    pub reason: WaitReason,
    pub resume_policy: ResumePolicy,
    pub next_eligible_at: Option<i64>,
    pub wait_source: &'a str,
}

impl Database {
    /// Persists `waiting_for_quota` with a quota/budget wait reason and the
    /// known reset or bounded backoff time. Releases the lease, records one
    /// `task_status_changed` event and recomputes the ETA to `unknown`. It
    /// never grants permission or resumes work and stays available while an
    /// emergency stop is active.
    pub fn wait_for_quota(
        &mut self,
        draft: QuotaWaitDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        require_quota_schema(&self.conn)?;
        let raw_now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = crate::health::observe_effective_now_if_schema(&tx, raw_now)?;
        validate_wait_fields(&draft, now)?;
        let task = load_task(&tx, draft.project_id, draft.task_id)?;
        validate_wait_task(&tx, &task, draft.expected_version)?;
        let updated = write_wait_tx(&tx, &draft, &task, now, redactor)?;
        tx.commit()?;
        Ok(updated)
    }
}

// ---------------------------------------------------------------------------
// Failover decision/explanation records
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionExclusion {
    pub provider: String,
    pub model: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionExclusionDraft<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub reason: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailoverDecisionDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub failure_class: FailureClass,
    pub route_mode: RouteMode,
    pub policy: ProjectPolicy,
    pub selected_provider: Option<&'a str>,
    pub selected_model: Option<&'a str>,
    pub selected_effort: Option<&'a str>,
    pub threshold_stage: ThresholdStage,
    pub paid_fallback_authorized: bool,
    pub paid_fallback_billed: bool,
    pub exclusions: &'a [DecisionExclusionDraft<'a>],
    pub note: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FailoverDecision {
    pub project_id: String,
    pub task_id: String,
    pub seq: u32,
    pub failure_class: FailureClass,
    pub route_mode: RouteMode,
    pub policy: ProjectPolicy,
    pub selected_provider: Option<String>,
    pub selected_model: Option<String>,
    pub selected_effort: Option<String>,
    pub threshold_stage: ThresholdStage,
    pub paid_fallback_authorized: bool,
    pub paid_fallback_billed: bool,
    pub exclusions: Vec<DecisionExclusion>,
    pub note: String,
    pub recorded_at: i64,
}

fn decision_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<FailoverDecision> {
    let failure_text: String = row.get(3)?;
    let mode_text: String = row.get(4)?;
    let policy_text: String = row.get(5)?;
    let stage_text: String = row.get(9)?;
    let exclusions_json: String = row.get(12)?;
    let invalid = |index: usize, column: &str| {
        rusqlite::Error::InvalidColumnType(index, column.into(), rusqlite::types::Type::Text)
    };
    let failure_class =
        FailureClass::from_str(&failure_text).map_err(|_| invalid(3, "failure_class"))?;
    let route_mode = RouteMode::from_str(&mode_text).map_err(|_| invalid(4, "route_mode"))?;
    let policy = ProjectPolicy::from_str(&policy_text).map_err(|_| invalid(5, "policy"))?;
    let threshold_stage =
        ThresholdStage::from_str(&stage_text).map_err(|_| invalid(9, "threshold_stage"))?;
    let exclusions: Vec<DecisionExclusion> =
        serde_json::from_str(&exclusions_json).map_err(|_| invalid(12, "exclusions_json"))?;
    let authorized: i64 = row.get(10)?;
    let billed: i64 = row.get(11)?;
    Ok(FailoverDecision {
        project_id: row.get(0)?,
        task_id: row.get(1)?,
        seq: row.get(2)?,
        failure_class,
        route_mode,
        policy,
        selected_provider: row.get(6)?,
        selected_model: row.get(7)?,
        selected_effort: row.get(8)?,
        threshold_stage,
        paid_fallback_authorized: authorized != 0,
        paid_fallback_billed: billed != 0,
        exclusions,
        note: row.get(13)?,
        recorded_at: row.get(14)?,
    })
}

const DECISION_SELECT: &str = "SELECT project_id, task_id, seq, failure_class, route_mode,
        policy, selected_provider, selected_model, selected_effort, threshold_stage,
        paid_fallback_authorized, paid_fallback_billed, exclusions_json, note, recorded_at
    FROM failover_decisions";

pub(crate) fn validate_decision_fields(
    draft: &FailoverDecisionDraft<'_>,
    redactor: &dyn PayloadRedactor,
) -> Result<(String, Vec<DecisionExclusion>), StorageError> {
    match (draft.selected_provider, draft.selected_model) {
        (None, None) => {
            if draft.selected_effort.is_some() {
                return Err(StorageError::Quota("failover_selection"));
            }
        }
        (Some(provider), Some(model)) => {
            validate_token("failover_selection", provider, MAX_QUOTA_TOKEN_CHARS)?;
            validate_token("failover_selection", model, MAX_QUOTA_TOKEN_CHARS)?;
            if let Some(effort) = draft.selected_effort {
                validate_token("failover_selection", effort, MAX_QUOTA_TOKEN_CHARS)?;
            }
        }
        _ => return Err(StorageError::Quota("failover_selection")),
    }
    if draft.exclusions.len() > MAX_FAILOVER_EXCLUSIONS {
        return Err(StorageError::Quota("failover_exclusion"));
    }
    for exclusion in draft.exclusions {
        validate_token(
            "failover_exclusion",
            exclusion.provider,
            MAX_QUOTA_TOKEN_CHARS,
        )?;
        validate_token("failover_exclusion", exclusion.model, MAX_QUOTA_TOKEN_CHARS)?;
        validate_token(
            "failover_exclusion",
            exclusion.reason,
            MAX_QUOTA_TOKEN_CHARS,
        )?;
    }
    if draft.paid_fallback_billed && !draft.paid_fallback_authorized {
        return Err(StorageError::Quota("failover_billing"));
    }
    validate_note(draft.note)?;
    let note = redact_text(redactor, draft.note)?;
    // Redaction may expand or otherwise alter the note; the persisted
    // redacted note must satisfy the same bound or fail closed.
    validate_note(&note).map_err(|_| StorageError::Quota("failover_redaction"))?;
    let exclusions: Vec<DecisionExclusion> = draft
        .exclusions
        .iter()
        .map(|entry| DecisionExclusion {
            provider: entry.provider.to_string(),
            model: entry.model.to_string(),
            reason: entry.reason.to_string(),
        })
        .collect();
    Ok((note, exclusions))
}

pub(crate) fn next_decision_seq(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<i64, StorageError> {
    Ok(conn.query_row(
        "SELECT COALESCE(MAX(seq), 0) + 1 FROM failover_decisions
         WHERE project_id = ?1 AND task_id = ?2",
        params![project_id, task_id],
        |row| row.get(0),
    )?)
}

pub(crate) fn build_decision_payload(
    seq: i64,
    draft: &FailoverDecisionDraft<'_>,
    exclusions: &[DecisionExclusion],
    note: &str,
    now: i64,
    redactor: &dyn PayloadRedactor,
) -> Result<Value, StorageError> {
    let payload = json!({
        "seq": seq,
        "failure_class": draft.failure_class.as_str(),
        "route_mode": draft.route_mode.as_str(),
        "policy": draft.policy.as_str(),
        "selected_provider": draft.selected_provider,
        "selected_model": draft.selected_model,
        "selected_effort": draft.selected_effort,
        "threshold_stage": draft.threshold_stage.as_str(),
        "paid_fallback_authorized": draft.paid_fallback_authorized,
        "paid_fallback_billed": draft.paid_fallback_billed,
        "exclusions": exclusions,
        "note": note,
        "recorded_at": now,
    });
    // Identity fields and the already-redacted note must survive a second
    // redaction unchanged; check before any row is written so a
    // canary-shaped token never reaches the database or WAL.
    redact_unchanged(redactor, &payload)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn write_decision_row_tx(
    tx: &Connection,
    draft: &FailoverDecisionDraft<'_>,
    seq: i64,
    redacted: &Value,
    task_version: u32,
    now: i64,
) -> Result<(), StorageError> {
    tx.execute(
        "INSERT INTO failover_decisions
            (project_id, task_id, seq, failure_class, route_mode, policy,
             selected_provider, selected_model, selected_effort, threshold_stage,
             paid_fallback_authorized, paid_fallback_billed, exclusions_json, note,
             recorded_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            draft.project_id,
            draft.task_id,
            seq,
            draft.failure_class.as_str(),
            draft.route_mode.as_str(),
            draft.policy.as_str(),
            draft.selected_provider,
            draft.selected_model,
            draft.selected_effort,
            draft.threshold_stage.as_str(),
            i64::from(draft.paid_fallback_authorized),
            i64::from(draft.paid_fallback_billed),
            serde_json::to_string(&redacted["exclusions"])?,
            redacted["note"]
                .as_str()
                .ok_or(StorageError::Quota("failover_redaction"))?,
            now
        ],
    )?;
    let payload_json = serde_json::to_string(redacted)?;
    insert_event_row_tx(
        tx,
        draft.project_id,
        draft.task_id,
        EventType::FailoverDecisionRecorded,
        redacted.clone(),
        &payload_json,
        task_version,
        now,
    )?;
    Ok(())
}

impl Database {
    /// Appends one durable failover decision/explanation record and one
    /// `failover_decision_recorded` event. Changes no task status, version,
    /// lease, approval, grant or budget; invokes no provider or model.
    #[allow(clippy::too_many_arguments)]
    pub fn record_failover_decision(
        &mut self,
        draft: FailoverDecisionDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<FailoverDecision, StorageError> {
        require_quota_schema(&self.conn)?;
        let (note, exclusions) = validate_decision_fields(&draft, redactor)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, draft.project_id, draft.task_id)?;
        let now = crate::health::observe_effective_now_if_schema(&tx, clock.now_unix_seconds())?;
        let next_seq = next_decision_seq(&tx, draft.project_id, draft.task_id)?;
        let redacted = build_decision_payload(next_seq, &draft, &exclusions, &note, now, redactor)?;
        write_decision_row_tx(&tx, &draft, next_seq, &redacted, task.version, now)?;
        tx.commit()?;
        Ok(FailoverDecision {
            project_id: draft.project_id.to_string(),
            task_id: draft.task_id.to_string(),
            seq: next_seq as u32,
            failure_class: draft.failure_class,
            route_mode: draft.route_mode,
            policy: draft.policy,
            selected_provider: draft.selected_provider.map(str::to_string),
            selected_model: draft.selected_model.map(str::to_string),
            selected_effort: draft.selected_effort.map(str::to_string),
            threshold_stage: draft.threshold_stage,
            paid_fallback_authorized: draft.paid_fallback_authorized,
            paid_fallback_billed: draft.paid_fallback_billed,
            exclusions,
            note,
            recorded_at: now,
        })
    }

    pub fn list_failover_decisions(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<FailoverDecision>, StorageError> {
        require_quota_schema(&self.conn)?;
        load_task(&self.conn, project_id, task_id)?;
        let mut stmt = self.conn.prepare(&format!(
            "{DECISION_SELECT}
             WHERE project_id = ?1 AND task_id = ?2 ORDER BY seq ASC LIMIT ?3"
        ))?;
        let rows = stmt.query_map(
            params![project_id, task_id, MAX_QUOTA_LIST as i64],
            decision_from_row,
        )?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }
}

// ---------------------------------------------------------------------------
// Durable circuit-breaker state
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreakerState {
    Closed,
    Open,
    HalfOpen,
}

impl BreakerState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Open => "open",
            Self::HalfOpen => "half_open",
        }
    }
}

impl FromStr for BreakerState {
    type Err = StorageError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "closed" => Ok(Self::Closed),
            "open" => Ok(Self::Open),
            "half_open" => Ok(Self::HalfOpen),
            _ => Err(StorageError::Quota("breaker_state")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CircuitBreakerRecord {
    pub project_id: String,
    pub breaker_key: String,
    pub state: BreakerState,
    pub consecutive_failures: u32,
    pub open_until: Option<i64>,
    pub updated_at: i64,
}

fn breaker_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CircuitBreakerRecord> {
    let state_text: String = row.get(2)?;
    let state = BreakerState::from_str(&state_text).map_err(|_| {
        rusqlite::Error::InvalidColumnType(2, "state".into(), rusqlite::types::Type::Text)
    })?;
    let failures: i64 = row.get(3)?;
    Ok(CircuitBreakerRecord {
        project_id: row.get(0)?,
        breaker_key: row.get(1)?,
        state,
        consecutive_failures: failures as u32,
        open_until: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

const BREAKER_SELECT: &str = "SELECT project_id, breaker_key, state, consecutive_failures,
        open_until, updated_at FROM circuit_breaker_state";

fn validate_breaker_key(breaker_key: &str) -> Result<(), StorageError> {
    validate_token("breaker_key", breaker_key, MAX_QUOTA_TOKEN_CHARS)
}

pub(crate) fn is_transient_failure(class: FailureClass) -> bool {
    matches!(
        class,
        FailureClass::Throttling | FailureClass::Network | FailureClass::Outage
    )
}

/// Writes a breaker success transition inside an existing transaction.
pub(crate) fn breaker_success_tx(
    conn: &Connection,
    project_id: &str,
    breaker_key: &str,
    now: i64,
) -> Result<CircuitBreakerRecord, StorageError> {
    conn.execute(
        "INSERT INTO circuit_breaker_state
            (project_id, breaker_key, state, consecutive_failures, open_until, updated_at)
         VALUES (?1, ?2, 'closed', 0, NULL, ?3)
         ON CONFLICT(project_id, breaker_key) DO UPDATE SET
            state = 'closed',
            consecutive_failures = 0,
            open_until = NULL,
            updated_at = excluded.updated_at",
        params![project_id, breaker_key, now],
    )?;
    Ok(CircuitBreakerRecord {
        project_id: project_id.to_string(),
        breaker_key: breaker_key.to_string(),
        state: BreakerState::Closed,
        consecutive_failures: 0,
        open_until: None,
        updated_at: now,
    })
}

/// Writes a transient breaker failure transition inside an existing
/// transaction. Persistent classes never reach this helper.
pub(crate) fn breaker_failure_tx(
    conn: &Connection,
    project_id: &str,
    breaker_key: &str,
    failure_threshold: u32,
    open_duration_s: i64,
    now: i64,
) -> Result<CircuitBreakerRecord, StorageError> {
    let row = conn
        .query_row(
            &format!("{BREAKER_SELECT} WHERE project_id = ?1 AND breaker_key = ?2"),
            params![project_id, breaker_key],
            breaker_from_row,
        )
        .optional()?;
    let record = row.unwrap_or_else(|| missing_breaker(project_id, breaker_key));
    if record.state == BreakerState::Open && record.open_until.is_some_and(|until| now < until) {
        return Ok(record);
    }
    let was_open = record.state == BreakerState::Open;
    let was_half_open = record.state == BreakerState::HalfOpen;
    let failures = record
        .consecutive_failures
        .saturating_add(1)
        .min(MAX_BREAKER_CONSECUTIVE_FAILURES);
    let open = was_open || was_half_open || failures >= failure_threshold;
    let (state, open_until) = if open {
        (
            BreakerState::Open,
            Some(now.saturating_add(open_duration_s)),
        )
    } else {
        (BreakerState::Closed, None)
    };
    conn.execute(
        "INSERT INTO circuit_breaker_state
            (project_id, breaker_key, state, consecutive_failures, open_until, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(project_id, breaker_key) DO UPDATE SET
            state = excluded.state,
            consecutive_failures = excluded.consecutive_failures,
            open_until = excluded.open_until,
            updated_at = excluded.updated_at",
        params![
            project_id,
            breaker_key,
            state.as_str(),
            i64::from(failures),
            open_until,
            now
        ],
    )?;
    Ok(CircuitBreakerRecord {
        project_id: project_id.to_string(),
        breaker_key: breaker_key.to_string(),
        state,
        consecutive_failures: failures,
        open_until,
        updated_at: now,
    })
}

fn missing_breaker(project_id: &str, breaker_key: &str) -> CircuitBreakerRecord {
    CircuitBreakerRecord {
        project_id: project_id.to_string(),
        breaker_key: breaker_key.to_string(),
        state: BreakerState::Closed,
        consecutive_failures: 0,
        open_until: None,
        updated_at: 0,
    }
}

fn read_breaker(
    conn: &Connection,
    project_id: &str,
    breaker_key: &str,
) -> Result<CircuitBreakerRecord, StorageError> {
    conn.query_row(
        &format!("{BREAKER_SELECT} WHERE project_id = ?1 AND breaker_key = ?2"),
        params![project_id, breaker_key],
        breaker_from_row,
    )
    .optional()
    .map_err(StorageError::from)
    .map(|row| row.unwrap_or_else(|| missing_breaker(project_id, breaker_key)))
}

impl Database {
    /// Reads the durable breaker state, moving an expired `open` breaker to
    /// `half_open` in a write transaction. A missing row reads as closed.
    pub fn breaker_state(
        &mut self,
        project_id: &str,
        breaker_key: &str,
        clock: &dyn Clock,
    ) -> Result<CircuitBreakerRecord, StorageError> {
        require_quota_schema(&self.conn)?;
        validate_breaker_key(breaker_key)?;
        let raw_now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = if crate::health::has_health_clock_schema(&tx)? {
            crate::health::observe_effective_now_tx(&tx, raw_now)?
        } else {
            raw_now
        };
        let row = tx
            .query_row(
                &format!("{BREAKER_SELECT} WHERE project_id = ?1 AND breaker_key = ?2"),
                params![project_id, breaker_key],
                breaker_from_row,
            )
            .optional()?;
        let record = match row {
            None => CircuitBreakerRecord {
                project_id: project_id.to_string(),
                breaker_key: breaker_key.to_string(),
                state: BreakerState::Closed,
                consecutive_failures: 0,
                open_until: None,
                updated_at: 0,
            },
            Some(record) => {
                if record.state == BreakerState::Open
                    && record.open_until.is_some_and(|until| now >= until)
                {
                    tx.execute(
                        "UPDATE circuit_breaker_state
                         SET state = 'half_open', open_until = NULL, updated_at = ?1
                         WHERE project_id = ?2 AND breaker_key = ?3",
                        params![now, project_id, breaker_key],
                    )?;
                    CircuitBreakerRecord {
                        state: BreakerState::HalfOpen,
                        open_until: None,
                        updated_at: now,
                        ..record
                    }
                } else {
                    record
                }
            }
        };
        tx.commit()?;
        Ok(record)
    }

    /// Records a normalized failure class for a durable breaker. Transient
    /// classes (`throttling`, `network`, `outage`) count toward the threshold;
    /// persistent classes require corrective action and change nothing.
    /// Read-only breaker lookup that never moves an expired `open` breaker
    /// and never writes. A missing row reads as closed. Schema-gated.
    pub fn read_breaker_state(
        &self,
        project_id: &str,
        breaker_key: &str,
    ) -> Result<CircuitBreakerRecord, StorageError> {
        require_quota_schema(&self.conn)?;
        validate_breaker_key(breaker_key)?;
        read_breaker(&self.conn, project_id, breaker_key)
    }

    pub fn record_breaker_failure(
        &mut self,
        project_id: &str,
        breaker_key: &str,
        failure_class: FailureClass,
        failure_threshold: u32,
        open_duration_s: i64,
        clock: &dyn Clock,
    ) -> Result<CircuitBreakerRecord, StorageError> {
        require_quota_schema(&self.conn)?;
        validate_breaker_key(breaker_key)?;
        if failure_threshold == 0
            || failure_threshold > 1000
            || open_duration_s <= 0
            || open_duration_s > MAX_QUOTA_WAIT_SECONDS
        {
            return Err(StorageError::Quota("breaker_config"));
        }
        if !is_transient_failure(failure_class) {
            // Persistent classes require corrective action and change nothing,
            // including no open -> half_open expiry write.
            return read_breaker(&self.conn, project_id, breaker_key);
        }
        let raw_now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = if crate::health::has_health_clock_schema(&tx)? {
            crate::health::observe_effective_now_tx(&tx, raw_now)?
        } else {
            raw_now
        };
        let record = breaker_failure_tx(
            &tx,
            project_id,
            breaker_key,
            failure_threshold,
            open_duration_s,
            now,
        )?;
        tx.commit()?;
        Ok(record)
    }

    pub fn record_breaker_success(
        &mut self,
        project_id: &str,
        breaker_key: &str,
        clock: &dyn Clock,
    ) -> Result<CircuitBreakerRecord, StorageError> {
        require_quota_schema(&self.conn)?;
        validate_breaker_key(breaker_key)?;
        let raw_now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = if crate::health::has_health_clock_schema(&tx)? {
            crate::health::observe_effective_now_tx(&tx, raw_now)?
        } else {
            raw_now
        };
        let record = breaker_success_tx(&tx, project_id, breaker_key, now)?;
        tx.commit()?;
        Ok(record)
    }

    pub fn list_breaker_records(
        &self,
        project_id: &str,
    ) -> Result<Vec<CircuitBreakerRecord>, StorageError> {
        require_quota_schema(&self.conn)?;
        let mut stmt = self.conn.prepare(&format!(
            "{BREAKER_SELECT} WHERE project_id = ?1 ORDER BY breaker_key ASC LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![project_id, MAX_QUOTA_LIST as i64], breaker_from_row)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }
}
