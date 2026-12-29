//! Durable first-run setup record (WP01, setup contracts). Steps are recorded
//! one by one; a completed step never changes and activation is final.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use serde_json::Value;
use thiserror::Error;

use crate::db::Database;
use crate::error::StorageError;

pub const SETUP_RECORD_VERSION: u32 = 1;
/// The mandatory steps (Q299) in the order they run; activation follows them.
pub const SETUP_STEPS: [&str; 5] = [
    "deployment_mode",
    "owner_authentication",
    "vault",
    "agent_profiles",
    "projects",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetupStep {
    pub step: String,
    pub detail: Value,
    pub completed_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetupRecord {
    pub record_version: u32,
    pub created_at: i64,
    pub activated_at: Option<i64>,
    pub steps: Vec<SetupStep>,
}

impl SetupRecord {
    pub fn step(&self, name: &str) -> Option<&SetupStep> {
        self.steps.iter().find(|step| step.step == name)
    }

    pub fn missing_steps(&self) -> Vec<&'static str> {
        SETUP_STEPS
            .into_iter()
            .filter(|name| self.step(name).is_none())
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupPhase {
    NotStarted,
    Partial,
    AwaitingActivation,
    Activated,
}

/// First-run progress without setup details, file paths or timestamps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupProgress {
    phase: SetupPhase,
    missing_steps: Vec<&'static str>,
}

impl SetupProgress {
    pub fn phase(&self) -> SetupPhase {
        self.phase
    }

    /// Mandatory steps in setup order; the first is the next incomplete step.
    pub fn missing_steps(&self) -> &[&'static str] {
        &self.missing_steps
    }
}

impl SetupPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotStarted => "not_started",
            Self::Partial => "partial",
            Self::AwaitingActivation => "awaiting_activation",
            Self::Activated => "activated",
        }
    }
}

/// Read progress from a consistent SQLite snapshot, including on read-only
/// connections. Legacy databases with no setup table count as not started.
/// A query failure is not an invitation to start setup.
pub fn read_setup_progress(conn: &Connection) -> rusqlite::Result<SetupProgress> {
    let tx = conn.unchecked_transaction()?;
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master
             WHERE type = 'table' AND name = 'setup_record')",
        [],
        |row| row.get(0),
    )?;
    let activated = if exists {
        tx.query_row(
            "SELECT activated_at IS NOT NULL FROM setup_record",
            [],
            |row| row.get::<_, bool>(0),
        )
        .optional()?
    } else {
        None
    };
    let (phase, missing_steps) = match activated {
        None => (SetupPhase::NotStarted, SETUP_STEPS.to_vec()),
        Some(activated) => {
            // Validate that recorded step names can be read even after activation.
            let done = tx
                .prepare("SELECT step FROM setup_steps")?
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            if activated {
                (SetupPhase::Activated, Vec::new())
            } else {
                let missing: Vec<_> = SETUP_STEPS
                    .into_iter()
                    .filter(|name| !done.iter().any(|step| step == name))
                    .collect();
                let phase = if missing.is_empty() {
                    SetupPhase::AwaitingActivation
                } else {
                    SetupPhase::Partial
                };
                (phase, missing)
            }
        }
    };
    tx.commit()?;
    Ok(SetupProgress {
        phase,
        missing_steps,
    })
}

/// The recorded detail of one setup step over a read-only connection. `None`
/// without a setup record or before the step; an unparsable detail is `Null`.
pub fn read_setup_step_detail(conn: &Connection, step: &str) -> rusqlite::Result<Option<Value>> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master
             WHERE type = 'table' AND name = 'setup_record')",
        [],
        |row| row.get(0),
    )?;
    if !exists {
        return Ok(None);
    }
    let detail: Option<String> = conn
        .query_row(
            "SELECT detail FROM setup_steps WHERE step = ?1",
            [step],
            |row| row.get(0),
        )
        .optional()?;
    Ok(detail.map(|text| serde_json::from_str(&text).unwrap_or(Value::Null)))
}

#[derive(Debug, Error)]
pub enum SetupError {
    #[error("already_activated")]
    Activated,
    /// A completed step was recorded with different values.
    #[error("setup_conflict: {0}")]
    Conflict(String),
    #[error("setup_incomplete")]
    Incomplete,
    #[error("setup_record_unavailable")]
    Sqlite(#[from] rusqlite::Error),
}

/// Refuses with `setup.incomplete` while a setup record exists without
/// activation. No record means no restriction; a record that cannot be read is
/// an error, so callers fail closed.
pub(crate) fn require_activated(conn: &Connection) -> Result<(), StorageError> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master
             WHERE type = 'table' AND name = 'setup_record')",
        [],
        |row| row.get(0),
    )?;
    if exists
        && conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM setup_record WHERE activated_at IS NULL)",
            [],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Err(StorageError::SetupIncomplete);
    }
    Ok(())
}

impl Database {
    /// The activation gate for task execution and record creation.
    pub fn require_setup_activated(&self) -> Result<(), StorageError> {
        require_activated(&self.conn)
    }

    /// Phase and missing step names only; see [`read_setup_progress`].
    pub fn setup_progress(&self) -> Result<SetupProgress, StorageError> {
        Ok(read_setup_progress(&self.conn)?)
    }

    /// `None` before the first step, also on a database older than schema 46.
    pub fn setup_record(&self) -> Result<Option<SetupRecord>, SetupError> {
        // One snapshot for the record and its steps.
        let tx = self.conn.unchecked_transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master
                 WHERE type = 'table' AND name = 'setup_record')",
            [],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(None);
        }
        let head = tx
            .query_row(
                "SELECT record_version, created_at, activated_at FROM setup_record",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((record_version, created_at, activated_at)) = head else {
            return Ok(None);
        };
        let mut steps = tx
            .prepare("SELECT step, detail, completed_at FROM setup_steps")?
            .query_map([], |row| {
                let detail: String = row.get(1)?;
                Ok(SetupStep {
                    step: row.get(0)?,
                    detail: serde_json::from_str(&detail).unwrap_or(Value::Null),
                    completed_at: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        steps.sort_by_key(|step| SETUP_STEPS.iter().position(|name| *name == step.step));
        Ok(Some(SetupRecord {
            record_version,
            created_at,
            activated_at,
            steps,
        }))
    }

    /// Records one completed step. Repeating it with the same detail changes
    /// nothing.
    pub fn complete_setup_step(
        &mut self,
        step: &str,
        detail: &Value,
        now: i64,
    ) -> Result<(), SetupError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR IGNORE INTO setup_record (id, record_version, created_at)
             VALUES (1, ?1, ?2)",
            params![SETUP_RECORD_VERSION, now],
        )?;
        let activated: Option<i64> =
            tx.query_row("SELECT activated_at FROM setup_record", [], |row| {
                row.get(0)
            })?;
        if activated.is_some() {
            return Err(SetupError::Activated);
        }
        let stored: Option<String> = tx
            .query_row(
                "SELECT detail FROM setup_steps WHERE step = ?1",
                [step],
                |row| row.get(0),
            )
            .optional()?;
        match stored {
            Some(stored)
                if serde_json::from_str::<Value>(&stored).ok().as_ref() != Some(detail) =>
            {
                return Err(SetupError::Conflict(step.to_string()));
            }
            Some(_) => {}
            None => {
                tx.execute(
                    "INSERT INTO setup_steps (step, detail, completed_at) VALUES (?1, ?2, ?3)",
                    params![step, detail.to_string(), now],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Activates once every mandatory step is recorded.
    pub fn activate_setup(&mut self, now: i64) -> Result<(), SetupError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let steps: i64 = tx.query_row("SELECT COUNT(*) FROM setup_steps", [], |row| row.get(0))?;
        if steps != SETUP_STEPS.len() as i64 {
            return Err(SetupError::Incomplete);
        }
        let changed = tx.execute(
            "UPDATE setup_record SET activated_at = ?1 WHERE activated_at IS NULL",
            [now],
        )?;
        if changed != 1 {
            return Err(SetupError::Activated);
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod progress_tests {
    use super::*;

    #[test]
    fn first_run_progress_exposes_only_ordered_step_names_and_phase() {
        let conn = Connection::open_in_memory().unwrap();
        let initial = read_setup_progress(&conn).unwrap();
        assert_eq!(initial.phase(), SetupPhase::NotStarted);
        assert_eq!(initial.missing_steps(), &SETUP_STEPS);

        // Deliberately have no detail column: progress must not query it.
        conn.execute_batch(
            "CREATE TABLE setup_record (activated_at INTEGER);
             CREATE TABLE setup_steps (step TEXT);
             PRAGMA query_only = ON;",
        )
        .unwrap();
        assert_eq!(read_setup_progress(&conn).unwrap(), initial);
        conn.execute_batch(
            "PRAGMA query_only = OFF;
             INSERT INTO setup_record VALUES (NULL);
             INSERT INTO setup_steps VALUES ('projects'), ('owner_authentication');
             PRAGMA query_only = ON;",
        )
        .unwrap();
        let partial = read_setup_progress(&conn).unwrap();
        assert_eq!(partial.phase(), SetupPhase::Partial);
        assert_eq!(
            partial.missing_steps(),
            &["deployment_mode", "vault", "agent_profiles"]
        );

        conn.execute_batch(
            "PRAGMA query_only = OFF;
             INSERT INTO setup_steps VALUES ('vault'), ('deployment_mode'), ('agent_profiles');
             PRAGMA query_only = ON;",
        )
        .unwrap();
        let ready = read_setup_progress(&conn).unwrap();
        assert_eq!(ready.phase(), SetupPhase::AwaitingActivation);
        assert!(ready.missing_steps().is_empty());

        conn.execute_batch("PRAGMA query_only = OFF; UPDATE setup_record SET activated_at = 1; PRAGMA query_only = ON;")
            .unwrap();
        let active = read_setup_progress(&conn).unwrap();
        assert_eq!(active.phase(), SetupPhase::Activated);
        assert!(active.missing_steps().is_empty());
    }

    #[test]
    fn unreadable_progress_is_not_an_unstarted_record() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE setup_record (activated_at INTEGER);
             INSERT INTO setup_record VALUES (NULL);",
        )
        .unwrap();
        assert!(read_setup_progress(&conn).is_err());
    }
}
