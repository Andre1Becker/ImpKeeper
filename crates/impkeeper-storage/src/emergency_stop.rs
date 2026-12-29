//! Global persistent emergency stop: durable containment state, append-only
//! activation/release history, halted-task and trigger snapshots, selective
//! owner release and read-only interruption/uncertain-effect reporting.

use std::str::FromStr;

use impkeeper_core::clock::Clock;
use impkeeper_core::task::TaskStatus;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::StorageError;
use crate::orchestrator::table_exists;

pub const EMERGENCY_SCHEMA_REASON: &str = "emergency_stop_schema";
pub const EMERGENCY_ACTIVE_LABEL: &str = "emergency_stop_active";
pub const EMERGENCY_NOT_RELEASED_LABEL: &str = "emergency_stop_not_released";
pub const MAX_EMERGENCY_ACTOR_CHARS: usize = 128;
pub const MAX_EMERGENCY_SELECTION: usize = 64;
pub const MAX_EMERGENCY_REPORT_ROWS: usize = 256;
pub const MAX_EMERGENCY_HISTORY: usize = 64;

const EMERGENCY_TABLES: [&str; 5] = [
    "emergency_stop_state",
    "emergency_stop_history",
    "emergency_stop_halted_tasks",
    "emergency_stop_halted_triggers",
    "emergency_stop_release_selections",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmergencyStopState {
    pub active: bool,
    pub version: u32,
    pub stop_epoch: u32,
    pub last_actor: String,
    pub activated_at: Option<i64>,
    pub released_at: Option<i64>,
    pub updated_at: i64,
}

impl EmergencyStopState {
    fn inert() -> Self {
        Self {
            active: false,
            version: 0,
            stop_epoch: 0,
            last_actor: String::new(),
            activated_at: None,
            released_at: None,
            updated_at: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmergencyTaskRef {
    pub project_id: String,
    pub task_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmergencyInterruptedTask {
    pub project_id: String,
    pub task_id: String,
    pub status: TaskStatus,
    pub wait_reason: Option<String>,
    pub released: bool,
    pub uncertain_effect: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmergencyUncertainEffect {
    pub project_id: String,
    pub task_id: String,
    pub idem_key: String,
    pub effect_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmergencyTriggerRef {
    pub project_id: String,
    pub trigger_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmergencyStopReport {
    pub state: EmergencyStopState,
    pub interrupted: Vec<EmergencyInterruptedTask>,
    pub uncertain_effects: Vec<EmergencyUncertainEffect>,
    pub halted_triggers: Vec<EmergencyTriggerRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmergencyStopHistoryEntry {
    pub version: u32,
    pub action: String,
    pub actor: String,
    pub stop_epoch: u32,
    pub recorded_at: i64,
    pub selected_tasks: Vec<EmergencyTaskRef>,
}

/// New APIs fail closed before migration 0012.
pub(crate) fn require_emergency_schema(conn: &Connection) -> Result<(), StorageError> {
    for table in EMERGENCY_TABLES {
        if !table_exists(conn, table)? {
            return Err(StorageError::InvalidInput(EMERGENCY_SCHEMA_REASON.into()));
        }
    }
    Ok(())
}

fn schema_present(conn: &Connection) -> Result<bool, StorageError> {
    for table in EMERGENCY_TABLES {
        if !table_exists(conn, table)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Latest activation timestamp over any connection to the migrated database,
/// shared by the public watermark API and the approval consumers that read it
/// on their own connection (ADR 0160). Fails closed without the schema.
pub(crate) fn authority_watermark_conn(conn: &Connection) -> Result<Option<i64>, StorageError> {
    require_emergency_schema(conn)?;
    let Some(state) = load_state_conn(conn)? else {
        return Ok(None);
    };
    if state.stop_epoch == 0 {
        return Ok(None);
    }
    Ok(state.activated_at)
}

type EmergencyStateRow = (i64, i64, i64, String, Option<i64>, Option<i64>, i64);

fn load_state_conn(conn: &Connection) -> Result<Option<EmergencyStopState>, StorageError> {
    let row: Option<EmergencyStateRow> = conn
        .query_row(
            "SELECT active, version, stop_epoch, last_actor, activated_at, released_at, updated_at
             FROM emergency_stop_state WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )
        .optional()?;
    let Some((active, version, stop_epoch, last_actor, activated_at, released_at, updated_at)) =
        row
    else {
        return Ok(None);
    };
    if active != 0 && active != 1 {
        return Err(StorageError::InvalidStoredValue(
            "emergency_stop_active".into(),
        ));
    }
    Ok(Some(EmergencyStopState {
        active: active == 1,
        version: u32::try_from(version)
            .map_err(|_| StorageError::InvalidStoredValue("emergency_stop_version".into()))?,
        stop_epoch: u32::try_from(stop_epoch)
            .map_err(|_| StorageError::InvalidStoredValue("emergency_stop_epoch".into()))?,
        last_actor,
        activated_at,
        released_at,
        updated_at,
    }))
}

/// The global stop state over a read-only connection; `None` when any
/// emergency-stop table is missing.
pub fn read_emergency_stop_state(
    conn: &Connection,
) -> Result<Option<EmergencyStopState>, StorageError> {
    if !schema_present(conn)? {
        return Ok(None);
    }
    Ok(Some(
        load_state_conn(conn)?.unwrap_or_else(EmergencyStopState::inert),
    ))
}

fn is_token(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

fn validate_actor(actor: &str) -> Result<(), StorageError> {
    if !is_token(actor, MAX_EMERGENCY_ACTOR_CHARS) {
        return Err(StorageError::Emergency("emergency_stop_actor"));
    }
    Ok(())
}

fn is_terminal_status(status: &str) -> bool {
    matches!(status, "completed" | "failed" | "cancelled")
}

/// True while the durable emergency stop is active. Tables missing before
/// migration 0012 are treated as released so previous-schema flows keep
/// working during upgrade tests.
pub(crate) fn emergency_active(conn: &Connection) -> Result<bool, StorageError> {
    if !schema_present(conn)? {
        return Ok(false);
    }
    Ok(load_state_conn(conn)?.is_some_and(|state| state.active))
}

/// Refuses an operation while the emergency stop is active.
pub(crate) fn require_emergency_not_active(conn: &Connection) -> Result<(), StorageError> {
    if emergency_active(conn)? {
        return Err(StorageError::Emergency(EMERGENCY_ACTIVE_LABEL));
    }
    Ok(())
}

/// Refuses a task-scoped operation while the stop is active or while the task
/// is halted by the latest activation without a release/control selection.
pub(crate) fn require_task_emergency_clear(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<(), StorageError> {
    if let Some(label) = task_emergency_label(conn, project_id, task_id)? {
        return Err(StorageError::Emergency(label));
    }
    Ok(())
}

/// Guest status of one task under the durable stop: `Some("emergency_stop_active")`
/// while active, `Some("emergency_stop_not_released")` for a task halted by the
/// latest activation that was not selected by the release, `None` otherwise.
pub(crate) fn task_emergency_label(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Option<&'static str>, StorageError> {
    if !schema_present(conn)? {
        return Ok(None);
    }
    let Some(state) = load_state_conn(conn)? else {
        return Ok(None);
    };
    if state.active {
        return Ok(Some(EMERGENCY_ACTIVE_LABEL));
    }
    if state.stop_epoch == 0 {
        return Ok(None);
    }
    let halted: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM emergency_stop_halted_tasks
             WHERE stop_epoch = ?1 AND project_id = ?2 AND task_id = ?3",
            params![i64::from(state.stop_epoch), project_id, task_id],
            |row| row.get(0),
        )
        .optional()?;
    if halted.is_none() {
        return Ok(None);
    }
    let released: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM emergency_stop_release_selections
             WHERE stop_epoch = ?1 AND project_id = ?2 AND task_id = ?3",
            params![i64::from(state.stop_epoch), project_id, task_id],
            |row| row.get(0),
        )
        .optional()?;
    if released.is_some() {
        Ok(None)
    } else {
        Ok(Some(EMERGENCY_NOT_RELEASED_LABEL))
    }
}

/// A task created while the stop is active joins the current halt snapshot so
/// it cannot become claimable after release without an explicit selection or
/// individual control.
pub(crate) fn register_task_if_active(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    status: &str,
) -> Result<(), StorageError> {
    if !schema_present(conn)? {
        return Ok(());
    }
    let Some(state) = load_state_conn(conn)? else {
        return Ok(());
    };
    if state.active && state.stop_epoch > 0 {
        conn.execute(
            "INSERT OR IGNORE INTO emergency_stop_halted_tasks
                (stop_epoch, project_id, task_id, status_at_stop)
             VALUES (?1, ?2, ?3, ?4)",
            params![i64::from(state.stop_epoch), project_id, task_id, status],
        )?;
    }
    Ok(())
}

/// Explicit individual controls (resume, retry, restart, retry_later) on a
/// halted task clear that task's halt for the current stop epoch; a repeated
/// write is a no-op and nothing happens before any activation or while active.
pub(crate) fn release_task_halt_explicit(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<(), StorageError> {
    if !schema_present(conn)? {
        return Ok(());
    }
    let Some(state) = load_state_conn(conn)? else {
        return Ok(());
    };
    if state.active || state.stop_epoch == 0 {
        return Ok(());
    }
    let halted: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM emergency_stop_halted_tasks
             WHERE stop_epoch = ?1 AND project_id = ?2 AND task_id = ?3",
            params![i64::from(state.stop_epoch), project_id, task_id],
            |row| row.get(0),
        )
        .optional()?;
    if halted.is_some() {
        conn.execute(
            "INSERT OR IGNORE INTO emergency_stop_release_selections
                (stop_epoch, project_id, task_id, source)
             VALUES (?1, ?2, ?3, 'control')",
            params![i64::from(state.stop_epoch), project_id, task_id],
        )?;
    }
    Ok(())
}

impl Database {
    /// Read the durable global stop state. Fails closed before migration 0012.
    pub fn emergency_stop_state(&self) -> Result<EmergencyStopState, StorageError> {
        require_emergency_schema(&self.conn)?;
        Ok(load_state_conn(&self.conn)?.unwrap_or_else(EmergencyStopState::inert))
    }

    /// Read-only status gate for one task.
    pub fn emergency_stop_task_gate(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Option<&'static str>, StorageError> {
        require_emergency_schema(&self.conn)?;
        task_emergency_label(&self.conn, project_id, task_id)
    }

    /// Latest activation timestamp used to fail authority created at or before
    /// the stop closed (durable watermark, independent of WP02 stores).
    pub fn emergency_authority_watermark(&self) -> Result<Option<i64>, StorageError> {
        authority_watermark_conn(&self.conn)
    }

    /// Skip-safe start gate for existing paths: `Some(label)` while the stop is
    /// active or when the task is halted and not released, `None` when clear or
    /// before migration 0012.
    pub fn emergency_start_block(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Option<&'static str>, StorageError> {
        task_emergency_label(&self.conn, project_id, task_id)
    }

    /// Skip-safe watermark used by authority revalidation on previous-schema
    /// databases; the public watermark API stays fail-closed.
    pub fn emergency_authority_watermark_gate(&self) -> Result<Option<i64>, StorageError> {
        if !schema_present(&self.conn)? {
            return Ok(None);
        }
        let Some(state) = load_state_conn(&self.conn)? else {
            return Ok(None);
        };
        if state.stop_epoch == 0 {
            return Ok(None);
        }
        Ok(state.activated_at)
    }

    /// Activate the persistent global emergency stop as a trusted host action:
    /// snapshots every non-terminal task and every enabled trigger, disables
    /// enabled triggers so they cannot fire after release, records append-only
    /// history and writes one immediate transaction. No task row, lease,
    /// journal entry or event is mutated.
    pub fn activate_emergency_stop(
        &mut self,
        actor: &str,
        clock: &dyn Clock,
    ) -> Result<EmergencyStopReport, StorageError> {
        require_emergency_schema(&self.conn)?;
        validate_actor(actor)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = load_state_conn(&tx)?;
        if current.as_ref().is_some_and(|state| state.active) {
            return Err(StorageError::Emergency("emergency_stop_already_active"));
        }
        let (version, epoch) = match &current {
            Some(state) => (state.version + 1, state.stop_epoch + 1),
            None => (1, 1),
        };
        // ADR 0160: the activation watermark is monotonic. A backward
        // wall-clock step (NTP correction) must never resurrect authority
        // created before an earlier stop, so the stored `activated_at` never
        // goes below the previous epoch's watermark (also bounded by the
        // maximum activation recorded in the append-only history).
        let max_history_activation: Option<Option<i64>> = tx
            .query_row(
                "SELECT MAX(recorded_at) FROM emergency_stop_history WHERE action = 'activated'",
                [],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()?;
        let activated_at = current
            .as_ref()
            .and_then(|state| state.activated_at)
            .into_iter()
            .chain(max_history_activation.flatten())
            .chain([now])
            .max()
            .unwrap_or(now);
        tx.execute(
            "INSERT INTO emergency_stop_state
                (id, active, version, stop_epoch, last_actor, activated_at, released_at, updated_at)
             VALUES (1, 1, ?1, ?2, ?3, ?4, NULL, ?5)
             ON CONFLICT (id) DO UPDATE SET
                active = 1, version = ?1, stop_epoch = ?2, last_actor = ?3,
                activated_at = ?4, released_at = NULL, updated_at = ?5",
            params![
                i64::from(version),
                i64::from(epoch),
                actor,
                activated_at,
                now
            ],
        )?;
        tx.execute(
            "INSERT INTO emergency_stop_history (version, action, actor, stop_epoch, recorded_at)
             VALUES (?1, 'activated', ?2, ?3, ?4)",
            params![i64::from(version), actor, i64::from(epoch), now],
        )?;
        let tasks: Vec<(String, String, String)> = {
            let mut stmt = tx.prepare(
                "SELECT project_id, task_id, status FROM tasks
                 WHERE status NOT IN ('completed', 'failed', 'cancelled')
                 ORDER BY rowid ASC",
            )?;
            let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for (project_id, task_id, status) in tasks {
            tx.execute(
                "INSERT INTO emergency_stop_halted_tasks
                    (stop_epoch, project_id, task_id, status_at_stop)
                 VALUES (?1, ?2, ?3, ?4)",
                params![i64::from(epoch), project_id, task_id, status],
            )?;
        }
        if table_exists(&tx, "trigger_definitions")? {
            let triggers: Vec<(String, String)> = {
                let mut stmt = tx.prepare(
                    "SELECT project_id, trigger_id FROM trigger_definitions
                     WHERE state = 'enabled'
                     ORDER BY project_id ASC, trigger_id ASC",
                )?;
                let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            for (project_id, trigger_id) in triggers {
                tx.execute(
                    "INSERT INTO emergency_stop_halted_triggers (stop_epoch, project_id, trigger_id)
                     VALUES (?1, ?2, ?3)",
                    params![i64::from(epoch), project_id, trigger_id],
                )?;
                tx.execute(
                    "UPDATE trigger_definitions
                     SET state = 'disabled', version = version + 1, actor = ?1, updated_at = ?2
                     WHERE project_id = ?3 AND trigger_id = ?4 AND state = 'enabled'",
                    params![actor, now, project_id, trigger_id],
                )?;
            }
        }
        tx.commit()?;
        self.emergency_stop_report()
    }

    /// Explicit owner release with a bounded selection of halted tasks that
    /// become eligible for ordinary claim/recovery. Release never resumes
    /// work, triggers, approvals or grants. Validation order: schema, state
    /// active, version, actor, selection format/duplicates, eligibility.
    pub fn release_emergency_stop(
        &mut self,
        actor: &str,
        expected_version: u32,
        selected: &[EmergencyTaskRef],
        clock: &dyn Clock,
    ) -> Result<EmergencyStopReport, StorageError> {
        require_emergency_schema(&self.conn)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = load_state_conn(&tx)?;
        let Some(current) = current.filter(|state| state.active) else {
            return Err(StorageError::Emergency("emergency_stop_not_active"));
        };
        if current.version != expected_version {
            return Err(StorageError::Emergency("emergency_stop_version_conflict"));
        }
        validate_actor(actor)?;
        if selected.len() > MAX_EMERGENCY_SELECTION {
            return Err(StorageError::Emergency("emergency_stop_selection"));
        }
        for item in selected {
            if !is_token(&item.project_id, MAX_EMERGENCY_ACTOR_CHARS)
                || !is_token(&item.task_id, MAX_EMERGENCY_ACTOR_CHARS)
            {
                return Err(StorageError::Emergency("emergency_stop_selection"));
            }
        }
        for (index, item) in selected.iter().enumerate() {
            if selected[..index]
                .iter()
                .any(|other| other.project_id == item.project_id && other.task_id == item.task_id)
            {
                return Err(StorageError::Emergency(
                    "emergency_stop_selection_duplicate",
                ));
            }
        }
        for item in selected {
            let halted: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM emergency_stop_halted_tasks
                     WHERE stop_epoch = ?1 AND project_id = ?2 AND task_id = ?3",
                    params![i64::from(current.stop_epoch), item.project_id, item.task_id],
                    |row| row.get(0),
                )
                .optional()?;
            if halted.is_none() {
                return Err(StorageError::Emergency("emergency_stop_task_ineligible"));
            }
            let current_status: Option<String> = tx
                .query_row(
                    "SELECT status FROM tasks WHERE project_id = ?1 AND task_id = ?2",
                    params![item.project_id, item.task_id],
                    |row| row.get(0),
                )
                .optional()?;
            if current_status.as_deref().is_none_or(is_terminal_status) {
                return Err(StorageError::Emergency("emergency_stop_task_ineligible"));
            }
            tx.execute(
                "INSERT INTO emergency_stop_release_selections
                    (stop_epoch, project_id, task_id, source)
                 VALUES (?1, ?2, ?3, 'release')",
                params![i64::from(current.stop_epoch), item.project_id, item.task_id],
            )?;
        }
        let new_version = current.version + 1;
        tx.execute(
            "UPDATE emergency_stop_state
             SET active = 0, version = ?1, last_actor = ?2, released_at = ?3, updated_at = ?3
             WHERE id = 1",
            params![i64::from(new_version), actor, now],
        )?;
        tx.execute(
            "INSERT INTO emergency_stop_history (version, action, actor, stop_epoch, recorded_at)
             VALUES (?1, 'released', ?2, ?3, ?4)",
            params![
                i64::from(new_version),
                actor,
                i64::from(current.stop_epoch),
                now
            ],
        )?;
        tx.commit()?;
        self.emergency_stop_report()
    }

    /// Read-only report over one consistent snapshot: current state, halted
    /// tasks of the latest stop epoch with release/uncertain flags, all
    /// uncertain journal effects and the triggers disabled by the stop.
    pub fn emergency_stop_report(&self) -> Result<EmergencyStopReport, StorageError> {
        require_emergency_schema(&self.conn)?;
        let tx = self.conn.unchecked_transaction()?;
        let state = load_state_conn(&tx)?.unwrap_or_else(EmergencyStopState::inert);
        let mut interrupted = Vec::new();
        let mut halted_triggers = Vec::new();
        if state.stop_epoch > 0 {
            let rows: Vec<(String, String, String, Option<String>, i64, i64)> = {
                let mut stmt = tx.prepare(
                    "SELECT h.project_id, h.task_id,
                            COALESCE(t.status, h.status_at_stop),
                            t.wait_reason,
                            CASE WHEN s.task_id IS NULL THEN 0 ELSE 1 END,
                            CASE WHEN EXISTS (
                                SELECT 1 FROM journal j
                                WHERE j.project_id = h.project_id AND j.task_id = h.task_id
                                  AND j.state = 'uncertain'
                            ) THEN 1 ELSE 0 END
                     FROM emergency_stop_halted_tasks h
                     LEFT JOIN tasks t
                       ON t.project_id = h.project_id AND t.task_id = h.task_id
                     LEFT JOIN emergency_stop_release_selections s
                       ON s.stop_epoch = h.stop_epoch
                      AND s.project_id = h.project_id AND s.task_id = h.task_id
                     WHERE h.stop_epoch = ?1
                     ORDER BY h.project_id ASC, h.task_id ASC
                     LIMIT ?2",
                )?;
                let rows = stmt.query_map(
                    params![
                        i64::from(state.stop_epoch),
                        MAX_EMERGENCY_REPORT_ROWS as i64
                    ],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                        ))
                    },
                )?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            for (project_id, task_id, status, wait_reason, released, uncertain) in rows {
                interrupted.push(EmergencyInterruptedTask {
                    project_id,
                    task_id,
                    status: TaskStatus::from_str(&status)
                        .map_err(|_| StorageError::InvalidStoredValue("task_status".into()))?,
                    wait_reason,
                    released: released != 0,
                    uncertain_effect: uncertain != 0,
                });
            }
            let trigger_rows: Vec<(String, String)> = {
                let mut stmt = tx.prepare(
                    "SELECT project_id, trigger_id FROM emergency_stop_halted_triggers
                     WHERE stop_epoch = ?1
                     ORDER BY project_id ASC, trigger_id ASC
                     LIMIT ?2",
                )?;
                let rows = stmt.query_map(
                    params![
                        i64::from(state.stop_epoch),
                        MAX_EMERGENCY_REPORT_ROWS as i64
                    ],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            for (project_id, trigger_id) in trigger_rows {
                halted_triggers.push(EmergencyTriggerRef {
                    project_id,
                    trigger_id,
                });
            }
        }
        let uncertain_rows: Vec<(String, String, String, String)> = {
            let mut stmt = tx.prepare(
                "SELECT project_id, task_id, idem_key, effect_id FROM journal
                 WHERE state = 'uncertain'
                 ORDER BY project_id ASC, task_id ASC, idem_key ASC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![MAX_EMERGENCY_REPORT_ROWS as i64], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let uncertain_effects = uncertain_rows
            .into_iter()
            .map(
                |(project_id, task_id, idem_key, effect_id)| EmergencyUncertainEffect {
                    project_id,
                    task_id,
                    idem_key,
                    effect_id,
                },
            )
            .collect();
        Ok(EmergencyStopReport {
            state,
            interrupted,
            uncertain_effects,
            halted_triggers,
        })
    }

    /// Read-only report over one consistent snapshot, filtered to the given
    /// allowed projects and bounded per list to `MAX_EMERGENCY_REPORT_ROWS`.
    /// `truncated` is true when any allowed-project list hit the row cap.
    pub fn emergency_stop_report_scoped(
        &self,
        allowed_projects: &[String],
    ) -> Result<(EmergencyStopReport, bool), StorageError> {
        require_emergency_schema(&self.conn)?;
        let tx = self.conn.unchecked_transaction()?;
        let state = load_state_conn(&tx)?.unwrap_or_else(EmergencyStopState::inert);
        let mut interrupted = Vec::new();
        let mut halted_triggers = Vec::new();
        let mut uncertain_effects = Vec::new();
        let mut truncated = false;
        if !allowed_projects.is_empty() {
            let placeholders = vec!["?"; allowed_projects.len()].join(", ");
            let limit = MAX_EMERGENCY_REPORT_ROWS as i64 + 1;
            let epoch = i64::from(state.stop_epoch);
            if state.stop_epoch > 0 {
                let sql = format!(
                    "SELECT h.project_id, h.task_id,
                            COALESCE(t.status, h.status_at_stop),
                            t.wait_reason,
                            CASE WHEN s.task_id IS NULL THEN 0 ELSE 1 END,
                            CASE WHEN EXISTS (
                                SELECT 1 FROM journal j
                                WHERE j.project_id = h.project_id AND j.task_id = h.task_id
                                  AND j.state = 'uncertain'
                            ) THEN 1 ELSE 0 END
                     FROM emergency_stop_halted_tasks h
                     LEFT JOIN tasks t
                       ON t.project_id = h.project_id AND t.task_id = h.task_id
                     LEFT JOIN emergency_stop_release_selections s
                       ON s.stop_epoch = h.stop_epoch
                      AND s.project_id = h.project_id AND s.task_id = h.task_id
                     WHERE h.stop_epoch = ?1 AND h.project_id IN ({placeholders})
                     ORDER BY h.project_id ASC, h.task_id ASC
                     LIMIT ?{}",
                    allowed_projects.len() + 2
                );
                let mut parameters: Vec<rusqlite::types::Value> =
                    Vec::with_capacity(allowed_projects.len() + 2);
                parameters.push(rusqlite::types::Value::Integer(epoch));
                for project in allowed_projects {
                    parameters.push(rusqlite::types::Value::Text(project.clone()));
                }
                parameters.push(rusqlite::types::Value::Integer(limit));
                let mut stmt = tx.prepare(&sql)?;
                let rows =
                    stmt.query_map(rusqlite::params_from_iter(parameters.iter()), |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, i64>(4)?,
                            row.get::<_, i64>(5)?,
                        ))
                    })?;
                let mut collected: Vec<(String, String, String, Option<String>, i64, i64)> =
                    rows.collect::<Result<Vec<_>, _>>()?;
                if collected.len() > MAX_EMERGENCY_REPORT_ROWS {
                    collected.truncate(MAX_EMERGENCY_REPORT_ROWS);
                    truncated = true;
                }
                for (project_id, task_id, status, wait_reason, released, uncertain) in collected {
                    interrupted.push(EmergencyInterruptedTask {
                        project_id,
                        task_id,
                        status: TaskStatus::from_str(&status)
                            .map_err(|_| StorageError::InvalidStoredValue("task_status".into()))?,
                        wait_reason,
                        released: released != 0,
                        uncertain_effect: uncertain != 0,
                    });
                }
                let sql = format!(
                    "SELECT project_id, trigger_id FROM emergency_stop_halted_triggers
                     WHERE stop_epoch = ?1 AND project_id IN ({placeholders})
                     ORDER BY project_id ASC, trigger_id ASC
                     LIMIT ?{}",
                    allowed_projects.len() + 2
                );
                let mut parameters: Vec<rusqlite::types::Value> =
                    Vec::with_capacity(allowed_projects.len() + 2);
                parameters.push(rusqlite::types::Value::Integer(epoch));
                for project in allowed_projects {
                    parameters.push(rusqlite::types::Value::Text(project.clone()));
                }
                parameters.push(rusqlite::types::Value::Integer(limit));
                let mut stmt = tx.prepare(&sql)?;
                let rows = stmt
                    .query_map(rusqlite::params_from_iter(parameters.iter()), |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })?;
                let mut collected = rows.collect::<Result<Vec<_>, _>>()?;
                if collected.len() > MAX_EMERGENCY_REPORT_ROWS {
                    collected.truncate(MAX_EMERGENCY_REPORT_ROWS);
                    truncated = true;
                }
                for (project_id, trigger_id) in collected {
                    halted_triggers.push(EmergencyTriggerRef {
                        project_id,
                        trigger_id,
                    });
                }
            }
            let sql = format!(
                "SELECT project_id, task_id, idem_key, effect_id FROM journal
                 WHERE state = 'uncertain' AND project_id IN ({placeholders})
                 ORDER BY project_id ASC, task_id ASC, idem_key ASC
                 LIMIT ?{}",
                allowed_projects.len() + 1
            );
            let mut parameters: Vec<rusqlite::types::Value> =
                Vec::with_capacity(allowed_projects.len() + 1);
            for project in allowed_projects {
                parameters.push(rusqlite::types::Value::Text(project.clone()));
            }
            parameters.push(rusqlite::types::Value::Integer(limit));
            let mut stmt = tx.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(parameters.iter()), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?;
            let mut collected = rows.collect::<Result<Vec<_>, _>>()?;
            if collected.len() > MAX_EMERGENCY_REPORT_ROWS {
                collected.truncate(MAX_EMERGENCY_REPORT_ROWS);
                truncated = true;
            }
            uncertain_effects = collected
                .into_iter()
                .map(
                    |(project_id, task_id, idem_key, effect_id)| EmergencyUncertainEffect {
                        project_id,
                        task_id,
                        idem_key,
                        effect_id,
                    },
                )
                .collect();
        }
        Ok((
            EmergencyStopReport {
                state,
                interrupted,
                uncertain_effects,
                halted_triggers,
            },
            truncated,
        ))
    }

    /// Bounded read-only activation/release history (the 64 most recent rows,
    /// oldest first) with the tasks selected by each release.
    pub fn emergency_stop_history(&self) -> Result<Vec<EmergencyStopHistoryEntry>, StorageError> {
        require_emergency_schema(&self.conn)?;
        let rows: Vec<(i64, String, String, i64, i64)> = {
            let mut stmt = self.conn.prepare(
                "SELECT version, action, actor, stop_epoch, recorded_at
                 FROM emergency_stop_history
                 ORDER BY version DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![MAX_EMERGENCY_HISTORY as i64], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut entries = Vec::with_capacity(rows.len());
        for (version, action, actor, stop_epoch, recorded_at) in rows.into_iter().rev() {
            let mut selected_tasks = Vec::new();
            if action == "released" {
                let mut stmt = self.conn.prepare(
                    "SELECT project_id, task_id FROM emergency_stop_release_selections
                     WHERE stop_epoch = ?1 AND source = 'release'
                     ORDER BY project_id ASC, task_id ASC",
                )?;
                let tasks = stmt.query_map(params![stop_epoch], |row| {
                    Ok(EmergencyTaskRef {
                        project_id: row.get(0)?,
                        task_id: row.get(1)?,
                    })
                })?;
                selected_tasks = tasks.collect::<Result<Vec<_>, _>>()?;
            }
            entries.push(EmergencyStopHistoryEntry {
                version: u32::try_from(version).map_err(|_| {
                    StorageError::InvalidStoredValue("emergency_stop_version".into())
                })?,
                action,
                actor,
                stop_epoch: u32::try_from(stop_epoch)
                    .map_err(|_| StorageError::InvalidStoredValue("emergency_stop_epoch".into()))?,
                recorded_at,
                selected_tasks,
            });
        }
        Ok(entries)
    }
}
