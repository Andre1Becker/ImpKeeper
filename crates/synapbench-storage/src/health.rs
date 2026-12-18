//! WP06 slice 4: durable persistent route faults, explicitly configured
//! active health checks with a bounded per-window probe budget and a durable
//! forward-only clock watermark. Every API is schema-17 gated, fails closed
//! with fixed labels, never calls a provider or model and never sleeps.

use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use synapbench_core::clock::Clock;
use synapbench_core::quota::{
    FailureClass, MAX_HEALTH_INTERVAL_SECONDS, MAX_HEALTH_NOTE_CHARS, MAX_HEALTH_PROBES_PER_WINDOW,
    MAX_HEALTH_WINDOW_SECONDS, MAX_QUOTA_TOKEN_CHARS, MAX_QUOTA_WAIT_SECONDS,
    MIN_HEALTH_WINDOW_SECONDS,
};
use synapbench_core::redaction::PayloadRedactor;

use crate::db::Database;
use crate::error::StorageError;
use crate::orchestrator::table_exists;
use crate::quota::{MAX_QUOTA_LIST, validate_token};

pub const HEALTH_CLOCK_SCHEMA_REASON: &str = "health_clock_schema";
const HEALTH_TABLES: [&str; 4] = [
    "persistent_faults",
    "active_health_configs",
    "active_health_probes",
    "clock_watermark",
];
const WALL_CLOCK_NAME: &str = "wall_clock";

pub(crate) fn has_health_clock_schema(conn: &Connection) -> Result<bool, StorageError> {
    let mut present = 0usize;
    for table in HEALTH_TABLES {
        if table_exists(conn, table)? {
            present += 1;
        }
    }
    match present {
        0 => Ok(false),
        4 => Ok(true),
        // A partially present schema is a corrupted/partial migration: fail
        // closed instead of silently falling back to the previous behavior.
        _ => Err(StorageError::InvalidInput(
            HEALTH_CLOCK_SCHEMA_REASON.into(),
        )),
    }
}

pub(crate) fn require_health_clock_schema(conn: &Connection) -> Result<(), StorageError> {
    if !has_health_clock_schema(conn)? {
        return Err(StorageError::InvalidInput(
            HEALTH_CLOCK_SCHEMA_REASON.into(),
        ));
    }
    Ok(())
}

/// Records the raw wall-clock observation and returns `max(now, high_water)`.
/// The watermark only ever advances forward; a backward clock jump returns
/// the stored high-water mark without lowering it.
pub(crate) fn observe_effective_now_tx(
    conn: &Connection,
    raw_now: i64,
) -> Result<i64, StorageError> {
    let stored: Option<i64> = conn
        .query_row(
            "SELECT high_water FROM clock_watermark WHERE name = ?1",
            params![WALL_CLOCK_NAME],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(previous) = stored {
        if raw_now > previous {
            conn.execute(
                "UPDATE clock_watermark SET high_water = ?1, updated_at = ?1 WHERE name = ?2",
                params![raw_now, WALL_CLOCK_NAME],
            )?;
            Ok(raw_now)
        } else {
            Ok(previous)
        }
    } else {
        conn.execute(
            "INSERT INTO clock_watermark (name, high_water, updated_at) VALUES (?1, ?2, ?2)",
            params![WALL_CLOCK_NAME, raw_now],
        )?;
        Ok(raw_now)
    }
}

/// Observes the forward-only watermark when the schema-17 tables exist and
/// keeps the previous raw-clock behavior on schema-16 databases.
pub(crate) fn observe_effective_now_if_schema(
    conn: &Connection,
    raw_now: i64,
) -> Result<i64, StorageError> {
    if has_health_clock_schema(conn)? {
        observe_effective_now_tx(conn, raw_now)
    } else {
        Ok(raw_now)
    }
}

fn validate_health_identity(project_id: &str, breaker_key: &str) -> Result<(), StorageError> {
    validate_token("health_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
    validate_token("health_identity", breaker_key, MAX_QUOTA_TOKEN_CHARS)
}

fn validate_health_note(note: &str) -> Result<(), StorageError> {
    if note.is_empty()
        || note.chars().count() > MAX_HEALTH_NOTE_CHARS
        || note.chars().any(char::is_control)
    {
        return Err(StorageError::Quota("health_note"));
    }
    Ok(())
}

fn redact_note_unchanged(
    redactor: &dyn PayloadRedactor,
    note: &str,
) -> Result<String, StorageError> {
    let redacted = redactor
        .redact(&Value::String(note.to_string()))
        .map_err(|_| StorageError::Quota("health_redaction"))?;
    let Some(text) = redacted.as_str() else {
        return Err(StorageError::Quota("health_redaction"));
    };
    if text != note {
        return Err(StorageError::Quota("health_redaction"));
    }
    Ok(text.to_string())
}

// ---------------------------------------------------------------------------
// Persistent faults
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersistentFaultState {
    Open,
    Corrected,
}

impl PersistentFaultState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Corrected => "corrected",
        }
    }
}

impl FromStr for PersistentFaultState {
    type Err = StorageError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "open" => Ok(Self::Open),
            "corrected" => Ok(Self::Corrected),
            _ => Err(StorageError::Quota("health_fault_state")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PersistentFaultRecord {
    pub project_id: String,
    pub breaker_key: String,
    pub failure_class: FailureClass,
    pub state: PersistentFaultState,
    pub correction_note: Option<String>,
    pub recorded_at: i64,
    pub corrected_at: Option<i64>,
    pub updated_at: i64,
}

const FAULT_SELECT: &str = "SELECT project_id, breaker_key, failure_class, state,
        correction_note, recorded_at, corrected_at, updated_at FROM persistent_faults";

fn fault_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PersistentFaultRecord> {
    let class_text: String = row.get(2)?;
    let failure_class = FailureClass::from_str(&class_text).map_err(|_| {
        rusqlite::Error::InvalidColumnType(2, "failure_class".into(), rusqlite::types::Type::Text)
    })?;
    let state_text: String = row.get(3)?;
    let state = PersistentFaultState::from_str(&state_text).map_err(|_| {
        rusqlite::Error::InvalidColumnType(3, "state".into(), rusqlite::types::Type::Text)
    })?;
    Ok(PersistentFaultRecord {
        project_id: row.get(0)?,
        breaker_key: row.get(1)?,
        failure_class,
        state,
        correction_note: row.get(4)?,
        recorded_at: row.get(5)?,
        corrected_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

pub(crate) fn record_persistent_fault_tx(
    conn: &Connection,
    project_id: &str,
    breaker_key: &str,
    failure_class: FailureClass,
    now: i64,
) -> Result<PersistentFaultRecord, StorageError> {
    conn.execute(
        "INSERT INTO persistent_faults
            (project_id, breaker_key, failure_class, state, correction_note,
             recorded_at, corrected_at, updated_at)
         VALUES (?1, ?2, ?3, 'open', NULL, ?4, NULL, ?4)
         ON CONFLICT(project_id, breaker_key) DO UPDATE SET
            failure_class = excluded.failure_class,
            state = 'open',
            correction_note = NULL,
            recorded_at = excluded.recorded_at,
            corrected_at = NULL,
            updated_at = excluded.updated_at",
        params![project_id, breaker_key, failure_class.as_str(), now],
    )?;
    Ok(PersistentFaultRecord {
        project_id: project_id.to_string(),
        breaker_key: breaker_key.to_string(),
        failure_class,
        state: PersistentFaultState::Open,
        correction_note: None,
        recorded_at: now,
        corrected_at: None,
        updated_at: now,
    })
}

impl Database {
    pub fn has_health_clock_schema(&self) -> Result<bool, StorageError> {
        has_health_clock_schema(&self.conn)
    }

    /// Read-only durable forward-only clock watermark lookup: returns
    /// `max(raw, high_water)` without writing. Write-observing paths advance
    /// the stored high-water mark; schema-16 databases keep their previous
    /// raw-clock behavior.
    pub fn effective_now(&self, clock: &dyn Clock) -> Result<i64, StorageError> {
        let raw = clock.now_unix_seconds();
        if !has_health_clock_schema(&self.conn)? {
            return Ok(raw);
        }
        let stored: Option<i64> = self
            .conn
            .query_row(
                "SELECT high_water FROM clock_watermark WHERE name = ?1",
                params![WALL_CLOCK_NAME],
                |row| row.get(0),
            )
            .optional()?;
        Ok(stored.map_or(raw, |high_water| raw.max(high_water)))
    }

    pub fn clock_watermark(&self) -> Result<i64, StorageError> {
        require_health_clock_schema(&self.conn)?;
        let stored: Option<i64> = self
            .conn
            .query_row(
                "SELECT high_water FROM clock_watermark WHERE name = ?1",
                params![WALL_CLOCK_NAME],
                |row| row.get(0),
            )
            .optional()?;
        Ok(stored.unwrap_or(0))
    }

    pub fn persistent_fault(
        &self,
        project_id: &str,
        breaker_key: &str,
    ) -> Result<Option<PersistentFaultRecord>, StorageError> {
        require_health_clock_schema(&self.conn)?;
        validate_health_identity(project_id, breaker_key)?;
        self.conn
            .query_row(
                &format!("{FAULT_SELECT} WHERE project_id = ?1 AND breaker_key = ?2"),
                params![project_id, breaker_key],
                fault_from_row,
            )
            .optional()
            .map_err(StorageError::from)
    }

    pub fn persistent_fault_open(
        &self,
        project_id: &str,
        breaker_key: &str,
    ) -> Result<bool, StorageError> {
        Ok(self
            .persistent_fault(project_id, breaker_key)?
            .is_some_and(|record| record.state == PersistentFaultState::Open))
    }

    pub fn record_persistent_fault(
        &mut self,
        project_id: &str,
        breaker_key: &str,
        failure_class: FailureClass,
        clock: &dyn Clock,
    ) -> Result<PersistentFaultRecord, StorageError> {
        require_health_clock_schema(&self.conn)?;
        validate_health_identity(project_id, breaker_key)?;
        if !failure_class.is_persistent() {
            return Err(StorageError::Quota("health_fault_class"));
        }
        let raw = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = observe_effective_now_tx(&tx, raw)?;
        let record = record_persistent_fault_tx(&tx, project_id, breaker_key, failure_class, now)?;
        tx.commit()?;
        Ok(record)
    }

    pub fn clear_persistent_fault(
        &mut self,
        project_id: &str,
        breaker_key: &str,
        note: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<PersistentFaultRecord, StorageError> {
        require_health_clock_schema(&self.conn)?;
        validate_health_identity(project_id, breaker_key)?;
        validate_health_note(note)?;
        let note = redact_note_unchanged(redactor, note)?;
        let raw = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = observe_effective_now_tx(&tx, raw)?;
        let existing: Option<PersistentFaultRecord> = tx
            .query_row(
                &format!("{FAULT_SELECT} WHERE project_id = ?1 AND breaker_key = ?2"),
                params![project_id, breaker_key],
                fault_from_row,
            )
            .optional()?;
        let Some(existing) = existing else {
            return Err(StorageError::Quota("health_fault_missing"));
        };
        if existing.state != PersistentFaultState::Open {
            return Err(StorageError::Quota("health_fault_state"));
        }
        tx.execute(
            "UPDATE persistent_faults
             SET state = 'corrected', correction_note = ?1, corrected_at = ?2, updated_at = ?2
             WHERE project_id = ?3 AND breaker_key = ?4",
            params![note, now, project_id, breaker_key],
        )?;
        tx.commit()?;
        Ok(PersistentFaultRecord {
            state: PersistentFaultState::Corrected,
            correction_note: Some(note),
            corrected_at: Some(now),
            updated_at: now,
            ..existing
        })
    }

    pub fn list_persistent_faults(
        &self,
        project_id: &str,
    ) -> Result<Vec<PersistentFaultRecord>, StorageError> {
        require_health_clock_schema(&self.conn)?;
        validate_token("health_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
        let mut stmt = self.conn.prepare(&format!(
            "{FAULT_SELECT} WHERE project_id = ?1 ORDER BY breaker_key ASC LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![project_id, MAX_QUOTA_LIST as i64], fault_from_row)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }
}

// ---------------------------------------------------------------------------
// Explicitly configured active health checks
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActiveHealthConfig {
    pub project_id: String,
    pub breaker_key: String,
    pub enabled: bool,
    pub interval_s: i64,
    pub window_s: i64,
    pub max_probes_per_window: u32,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveHealthConfigDraft<'a> {
    pub project_id: &'a str,
    pub breaker_key: &'a str,
    pub enabled: bool,
    pub interval_s: i64,
    pub window_s: i64,
    pub max_probes_per_window: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActiveHealthProbe {
    pub seq: i64,
    pub project_id: String,
    pub breaker_key: String,
    pub reserved_at: i64,
    pub completed_at: Option<i64>,
    pub outcome: Option<String>,
    pub failure_class: Option<FailureClass>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeOutcome {
    Success,
    Failure(FailureClass),
}

const CONFIG_SELECT: &str = "SELECT project_id, breaker_key, enabled, interval_s,
        window_s, max_probes_per_window, updated_at FROM active_health_configs";
const PROBE_SELECT: &str = "SELECT seq, project_id, breaker_key, reserved_at,
        completed_at, outcome, failure_class FROM active_health_probes";

fn config_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ActiveHealthConfig> {
    let enabled: i64 = row.get(2)?;
    let max_probes: i64 = row.get(5)?;
    Ok(ActiveHealthConfig {
        project_id: row.get(0)?,
        breaker_key: row.get(1)?,
        enabled: enabled != 0,
        interval_s: row.get(3)?,
        window_s: row.get(4)?,
        max_probes_per_window: max_probes as u32,
        updated_at: row.get(6)?,
    })
}

fn probe_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ActiveHealthProbe> {
    let class_text: Option<String> = row.get(6)?;
    let failure_class = match class_text {
        None => None,
        Some(text) => Some(FailureClass::from_str(&text).map_err(|_| {
            rusqlite::Error::InvalidColumnType(
                6,
                "failure_class".into(),
                rusqlite::types::Type::Text,
            )
        })?),
    };
    Ok(ActiveHealthProbe {
        seq: row.get(0)?,
        project_id: row.get(1)?,
        breaker_key: row.get(2)?,
        reserved_at: row.get(3)?,
        completed_at: row.get(4)?,
        outcome: row.get(5)?,
        failure_class,
    })
}

impl Database {
    pub fn set_active_health_config(
        &mut self,
        draft: ActiveHealthConfigDraft<'_>,
        clock: &dyn Clock,
    ) -> Result<ActiveHealthConfig, StorageError> {
        require_health_clock_schema(&self.conn)?;
        validate_health_identity(draft.project_id, draft.breaker_key)?;
        if !(1..=MAX_HEALTH_INTERVAL_SECONDS).contains(&draft.interval_s)
            || !(MIN_HEALTH_WINDOW_SECONDS..=MAX_HEALTH_WINDOW_SECONDS).contains(&draft.window_s)
            || draft.max_probes_per_window == 0
            || draft.max_probes_per_window > MAX_HEALTH_PROBES_PER_WINDOW
        {
            return Err(StorageError::Quota("health_config"));
        }
        let raw = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = observe_effective_now_tx(&tx, raw)?;
        tx.execute(
            "INSERT INTO active_health_configs
                (project_id, breaker_key, enabled, interval_s, window_s,
                 max_probes_per_window, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(project_id, breaker_key) DO UPDATE SET
                enabled = excluded.enabled,
                interval_s = excluded.interval_s,
                window_s = excluded.window_s,
                max_probes_per_window = excluded.max_probes_per_window,
                updated_at = excluded.updated_at",
            params![
                draft.project_id,
                draft.breaker_key,
                i64::from(draft.enabled),
                draft.interval_s,
                draft.window_s,
                i64::from(draft.max_probes_per_window),
                now
            ],
        )?;
        tx.commit()?;
        Ok(ActiveHealthConfig {
            project_id: draft.project_id.to_string(),
            breaker_key: draft.breaker_key.to_string(),
            enabled: draft.enabled,
            interval_s: draft.interval_s,
            window_s: draft.window_s,
            max_probes_per_window: draft.max_probes_per_window,
            updated_at: now,
        })
    }

    pub fn active_health_config(
        &self,
        project_id: &str,
        breaker_key: &str,
    ) -> Result<Option<ActiveHealthConfig>, StorageError> {
        require_health_clock_schema(&self.conn)?;
        validate_health_identity(project_id, breaker_key)?;
        self.conn
            .query_row(
                &format!("{CONFIG_SELECT} WHERE project_id = ?1 AND breaker_key = ?2"),
                params![project_id, breaker_key],
                config_from_row,
            )
            .optional()
            .map_err(StorageError::from)
    }

    pub fn list_active_health_configs(
        &self,
        project_id: &str,
    ) -> Result<Vec<ActiveHealthConfig>, StorageError> {
        require_health_clock_schema(&self.conn)?;
        validate_token("health_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
        let mut stmt = self.conn.prepare(&format!(
            "{CONFIG_SELECT} WHERE project_id = ?1 ORDER BY breaker_key ASC LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![project_id, MAX_QUOTA_LIST as i64], config_from_row)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }

    /// Atomically reserves one active health probe slot against the paused
    /// route configuration, interval and per-window budget. No probe runs and
    /// no provider/model is called here; the trusted host performs the probe.
    pub fn reserve_active_health_probe(
        &mut self,
        project_id: &str,
        breaker_key: &str,
        clock: &dyn Clock,
    ) -> Result<ActiveHealthProbe, StorageError> {
        require_health_clock_schema(&self.conn)?;
        validate_health_identity(project_id, breaker_key)?;
        let raw = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = observe_effective_now_tx(&tx, raw)?;
        let config: Option<ActiveHealthConfig> = tx
            .query_row(
                &format!("{CONFIG_SELECT} WHERE project_id = ?1 AND breaker_key = ?2"),
                params![project_id, breaker_key],
                config_from_row,
            )
            .optional()?;
        let Some(config) = config else {
            return Err(StorageError::Quota("health_probe_disabled"));
        };
        if !config.enabled {
            return Err(StorageError::Quota("health_probe_disabled"));
        }
        let pending: Option<i64> = tx
            .query_row(
                "SELECT seq FROM active_health_probes
                 WHERE project_id = ?1 AND breaker_key = ?2 AND completed_at IS NULL
                 LIMIT 1",
                params![project_id, breaker_key],
                |row| row.get(0),
            )
            .optional()?;
        if pending.is_some() {
            return Err(StorageError::Quota("health_probe_in_flight"));
        }
        let window_start = now.div_euclid(config.window_s) * config.window_s;
        let window_end = window_start.saturating_add(config.window_s);
        let used: i64 = tx.query_row(
            "SELECT COUNT(*) FROM active_health_probes
             WHERE project_id = ?1 AND breaker_key = ?2
               AND reserved_at >= ?3 AND reserved_at < ?4",
            params![project_id, breaker_key, window_start, window_end],
            |row| row.get(0),
        )?;
        if used >= i64::from(config.max_probes_per_window) {
            return Err(StorageError::Quota("health_probe_limit"));
        }
        let last: Option<i64> = tx.query_row(
            "SELECT MAX(reserved_at) FROM active_health_probes
             WHERE project_id = ?1 AND breaker_key = ?2",
            params![project_id, breaker_key],
            |row| row.get(0),
        )?;
        if let Some(last) = last
            && now < last.saturating_add(config.interval_s)
        {
            return Err(StorageError::Quota("health_probe_not_due"));
        }
        tx.execute(
            "INSERT INTO active_health_probes
                (project_id, breaker_key, reserved_at, completed_at, outcome, failure_class)
             VALUES (?1, ?2, ?3, NULL, NULL, NULL)",
            params![project_id, breaker_key, now],
        )?;
        let seq = tx.last_insert_rowid();
        tx.commit()?;
        Ok(ActiveHealthProbe {
            seq,
            project_id: project_id.to_string(),
            breaker_key: breaker_key.to_string(),
            reserved_at: now,
            completed_at: None,
            outcome: None,
            failure_class: None,
        })
    }

    /// Completes one reserved probe slot with a host-supplied outcome and
    /// updates the durable breaker (transient failure or success) or records
    /// a persistent fault (persistent failure class) in the same transaction.
    /// A probe success never clears an open persistent fault.
    #[allow(clippy::too_many_arguments)]
    pub fn complete_active_health_probe(
        &mut self,
        project_id: &str,
        seq: i64,
        outcome: ProbeOutcome,
        failure_threshold: u32,
        open_duration_s: i64,
        clock: &dyn Clock,
    ) -> Result<ActiveHealthProbe, StorageError> {
        require_health_clock_schema(&self.conn)?;
        validate_token("health_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
        if failure_threshold == 0
            || failure_threshold > 1000
            || open_duration_s <= 0
            || open_duration_s > MAX_QUOTA_WAIT_SECONDS
        {
            return Err(StorageError::Quota("breaker_config"));
        }
        let raw = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = observe_effective_now_tx(&tx, raw)?;
        let probe: Option<ActiveHealthProbe> = tx
            .query_row(
                &format!("{PROBE_SELECT} WHERE seq = ?1 AND project_id = ?2"),
                params![seq, project_id],
                probe_from_row,
            )
            .optional()?;
        let Some(probe) = probe else {
            return Err(StorageError::Quota("health_probe_missing"));
        };
        if probe.completed_at.is_some() {
            return Err(StorageError::Quota("health_probe_state"));
        }
        let breaker_key = probe.breaker_key.clone();
        match outcome {
            ProbeOutcome::Success => {
                crate::quota::breaker_success_tx(&tx, project_id, &breaker_key, now)?;
            }
            ProbeOutcome::Failure(class) => {
                if class.is_transient() {
                    crate::quota::breaker_failure_tx(
                        &tx,
                        project_id,
                        &breaker_key,
                        failure_threshold,
                        open_duration_s,
                        now,
                    )?;
                } else {
                    record_persistent_fault_tx(&tx, project_id, &breaker_key, class, now)?;
                }
            }
        }
        let (outcome_text, failure_text) = match outcome {
            ProbeOutcome::Success => ("success", None),
            ProbeOutcome::Failure(class) => ("failure", Some(class.as_str())),
        };
        tx.execute(
            "UPDATE active_health_probes
             SET completed_at = ?1, outcome = ?2, failure_class = ?3
             WHERE seq = ?4",
            params![now, outcome_text, failure_text, seq],
        )?;
        tx.commit()?;
        Ok(ActiveHealthProbe {
            completed_at: Some(now),
            outcome: Some(outcome_text.to_string()),
            failure_class: match outcome {
                ProbeOutcome::Success => None,
                ProbeOutcome::Failure(class) => Some(class),
            },
            ..probe
        })
    }

    pub fn list_active_health_probes(
        &self,
        project_id: &str,
        breaker_key: &str,
    ) -> Result<Vec<ActiveHealthProbe>, StorageError> {
        require_health_clock_schema(&self.conn)?;
        validate_health_identity(project_id, breaker_key)?;
        let mut stmt = self.conn.prepare(&format!(
            "{PROBE_SELECT} WHERE project_id = ?1 AND breaker_key = ?2
             ORDER BY seq ASC LIMIT ?3"
        ))?;
        let rows = stmt.query_map(
            params![project_id, breaker_key, MAX_QUOTA_LIST as i64],
            probe_from_row,
        )?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }
}
