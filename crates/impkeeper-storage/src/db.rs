use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use impkeeper_core::EVENT_SCHEMA_VERSION;
use impkeeper_core::clock::Clock;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[cfg(test)]
mod recovery_tests;
use impkeeper_core::cursor::{decode_cursor, encode_cursor, verify_binding};
use impkeeper_core::event::{EventEnvelope, EventType, NewEvent};
use impkeeper_core::ids::RandomSource;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus};

use crate::error::StorageError;
use crate::migrations::{self, AppliedMigration};
use crate::receiver::{EffectReceiver, ReadBack};

/// Maximum goal length accepted by the task-creation goal binding. Mirrors the
/// runner's `MAX_GOAL_CHARS` so a goal accepted here is always accepted by the
/// runner later.
pub const MAX_TASK_GOAL_CHARS: usize = 512;

/// Initial step-0 checkpoint schema version written by the goal binding;
/// mirrors the orchestrator checkpoint schema version.
const INITIAL_GOAL_CHECKPOINT_SCHEMA_VERSION: u32 = 1;

type TaskRow = (
    String,
    String,
    String,
    i64,
    i64,
    Option<String>,
    i64,
    String,
    Option<i64>,
    i64,
    i64,
    i64,
);
type JournalRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    i64,
);

/// Input for persisting an effect intent before dispatch.
#[derive(Debug, Clone, Copy)]
pub struct NewEffect<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub idem_key: &'a str,
    pub effect_id: &'a str,
    pub payload: &'a Value,
}

/// Runtime database handle. `open` configures SQLite; `migrate` applies
/// versioned migrations explicitly; `open_migrated` does both and loads or
/// creates the cursor-signing key.
pub struct Database {
    pub(crate) conn: Connection,
    cursor_secret: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub task_id: String,
    pub project_id: String,
    pub status: TaskStatus,
    pub step: i64,
    pub version: u32,
    pub wait_reason: Option<String>,
    pub updated_at: i64,
    pub resume_policy: ResumePolicy,
    pub next_eligible_at: Option<i64>,
    pub attempt: u32,
    pub lease_epoch: u32,
    pub steering_version: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transition<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_version: u32,
    pub new_status: TaskStatus,
    pub wait_reason: Option<&'a str>,
    pub step: Option<i64>,
    pub events: Vec<NewEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub task_id: String,
    pub project_id: String,
    pub step: i64,
    pub state: Value,
    pub event_seq: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalState {
    Prepared,
    Dispatched,
    Confirmed,
    Rejected,
    Uncertain,
    Reconciled,
    Compensated,
}

impl JournalState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prepared => "prepared",
            Self::Dispatched => "dispatched",
            Self::Confirmed => "confirmed",
            Self::Rejected => "rejected",
            Self::Uncertain => "uncertain",
            Self::Reconciled => "reconciled",
            Self::Compensated => "compensated",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub idem_key: String,
    pub task_id: String,
    pub project_id: String,
    pub effect_id: String,
    pub state: JournalState,
    pub payload: Value,
    pub receipt: Option<Value>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReplayPage {
    pub events: Vec<EventEnvelope>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayOutcome {
    Events(ReplayPage),
    ResyncRequired { cursor_seq: i64, min_seq: i64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum RecoveryOutcome {
    ConfirmedFromReadBack { idem_key: String },
    RetriedConfirmed { idem_key: String },
    MarkedUncertain { idem_key: String, reason: String },
    SkippedPrepared { idem_key: String },
    SkippedUncertain { idem_key: String },
    SkippedFinal { idem_key: String },
}

/// Canonical minimal checkpoint state for a goal bound at task submission: the
/// same field set as an orchestrator minimal checkpoint draft plus the schema
/// version, with no progress, artifacts, authority or hidden reasoning.
fn initial_goal_checkpoint_state(goal: &str) -> Value {
    json!({
        "step": 0,
        "goal": goal,
        "progress": [],
        "remaining_work": [],
        "decisions": [],
        "dependencies": [],
        "artifacts": [],
        "verification": [],
        "usage": {"estimated_tokens": 0, "estimated_cost_micros_eur": 0},
        "pending_approvals": [],
        "external_effects": [],
        "next_step": "execute the bound goal",
        "schema_version": INITIAL_GOAL_CHECKPOINT_SCHEMA_VERSION,
    })
}

/// Creates one queued durable task row, its first attempt, the `task_created`
/// event and the ETA projection inside an existing transaction.
pub(crate) fn create_task_tx(
    tx: &Transaction<'_>,
    project_id: &str,
    task_id: &str,
    now: i64,
    redactor: &dyn PayloadRedactor,
) -> Result<EventEnvelope, StorageError> {
    let event = insert_task_tx(tx, project_id, task_id, now, redactor)?;
    crate::eta::recompute_eta_tx(tx, project_id, task_id, redactor, now)?;
    Ok(event)
}

/// [`create_task_tx`] without the ETA recomputation, for a creator that still
/// has to record the task's work type. It must recompute in the same
/// transaction.
pub(crate) fn insert_task_tx(
    tx: &Transaction<'_>,
    project_id: &str,
    task_id: &str,
    now: i64,
    redactor: &dyn PayloadRedactor,
) -> Result<EventEnvelope, StorageError> {
    let exists: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM tasks WHERE task_id = ?1",
            params![task_id],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_some() {
        return Err(StorageError::TaskAlreadyExists {
            task_id: task_id.to_string(),
        });
    }
    tx.execute(
        "INSERT INTO tasks
            (task_id, project_id, status, step, version, wait_reason, updated_at)
         VALUES (?1, ?2, ?3, 0, 1, NULL, ?4)",
        params![task_id, project_id, TaskStatus::Queued.as_str(), now],
    )?;
    crate::emergency_stop::register_task_if_active(
        tx,
        project_id,
        task_id,
        TaskStatus::Queued.as_str(),
    )?;
    tx.execute(
        "INSERT INTO task_attempts
            (attempt_id, project_id, task_id, attempt_number, mode,
             settings_json, created_at, ended_at)
         VALUES (?1, ?2, ?3, 1, 'initial', '{}', ?4, NULL)",
        params![attempt_key(task_id, 1), project_id, task_id, now],
    )?;
    let payload = json!({"project_id": project_id, "task_id": task_id});
    let event = insert_event_tx(
        tx,
        project_id,
        task_id,
        EventType::TaskCreated,
        payload,
        1,
        now,
        redactor,
    )?;
    Ok(event)
}

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.busy_timeout(Duration::from_secs(5))?;
        Ok(Self {
            conn,
            cursor_secret: None,
        })
    }

    /// Opens an existing SQLite database strictly read-only for derived
    /// telemetry reads and dry-run retention checks. Never creates or migrates
    /// a file and rejects every write at the connection level.
    pub fn open_read_only(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA query_only = ON;")?;
        Ok(Self {
            conn,
            cursor_secret: None,
        })
    }

    pub fn migrate(&mut self, clock: &dyn Clock) -> Result<Vec<AppliedMigration>, StorageError> {
        migrations::apply(&mut self.conn, clock)
    }

    pub fn open_migrated(
        path: impl AsRef<Path>,
        clock: &dyn Clock,
        random: &mut dyn RandomSource,
    ) -> Result<Self, StorageError> {
        let mut db = Self::open(path)?;
        db.migrate(clock)?;
        db.load_or_create_cursor_secret(random)?;
        Ok(db)
    }

    pub fn schema_version(&self) -> Result<i64, StorageError> {
        migrations::current_version(&self.conn)
    }

    pub fn cursor_secret(&self) -> Result<Vec<u8>, StorageError> {
        self.cursor_secret
            .clone()
            .ok_or(StorageError::MissingCursorSecret)
    }

    fn load_or_create_cursor_secret(
        &mut self,
        random: &mut dyn RandomSource,
    ) -> Result<(), StorageError> {
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM metadata WHERE key = 'cursor_secret_hex'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let secret = match existing {
            Some(hex) => hex_decode(&hex)?,
            None => {
                let mut bytes = [0u8; 32];
                random.fill(&mut bytes)?;
                let encoded = hex_encode(&bytes);
                self.conn.execute(
                    "INSERT INTO metadata (key, value) VALUES ('cursor_secret_hex', ?1)",
                    params![encoded],
                )?;
                bytes.to_vec()
            }
        };
        self.cursor_secret = Some(secret);
        Ok(())
    }

    // ------------------------------------------------------------------
    // Tasks and atomic state + event transitions
    // ------------------------------------------------------------------

    pub fn create_task(
        &mut self,
        project_id: &str,
        task_id: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<EventEnvelope, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = clock.now_unix_seconds();
        let event = create_task_tx(&tx, project_id, task_id, now, redactor)?;
        tx.commit()?;
        Ok(event)
    }

    /// Creates a queued task together with a retained initial step-0
    /// checkpoint carrying the goal in one immediate transaction. The bound
    /// goal is later resolved by the service discovery from the latest
    /// checkpoint, so the task can be executed by the runner without a seed.
    /// The goal is validated (1..=`MAX_TASK_GOAL_CHARS` non-control characters)
    /// and must be left unchanged by the configured redactor (the `{"goal": ...}`
    /// payload the runner checks); a goal the redactor would change fails
    /// closed (`goal_redaction`) before any write.
    pub fn create_task_with_goal(
        &mut self,
        project_id: &str,
        task_id: &str,
        goal: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        self.submit_goal_task(project_id, task_id, goal, clock, redactor, |_, _| Ok(()))
    }

    /// The one goal submission: [`Database::create_task_with_goal`], with
    /// `also` run in the same transaction after the task exists, so a refusal
    /// there leaves no task.
    pub(crate) fn submit_goal_task(
        &mut self,
        project_id: &str,
        task_id: &str,
        goal: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
        also: impl FnOnce(&Transaction<'_>, i64) -> Result<(), StorageError>,
    ) -> Result<Task, StorageError> {
        if goal.is_empty()
            || goal.chars().count() > MAX_TASK_GOAL_CHARS
            || goal.chars().any(char::is_control)
        {
            return Err(StorageError::InvalidInput("goal".to_string()));
        }
        let goal_payload = json!({"goal": goal});
        if redactor.redact(&goal_payload)? != goal_payload {
            return Err(StorageError::InvalidInput("goal_redaction".to_string()));
        }
        let state = initial_goal_checkpoint_state(goal);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = clock.now_unix_seconds();
        create_task_tx(&tx, project_id, task_id, now, redactor)?;
        let task = load_task(&tx, project_id, task_id)?;
        save_checkpoint_tx(&tx, project_id, task_id, &task, 0, &state, clock, redactor)?;
        also(&tx, now)?;
        tx.commit()?;
        load_task(&self.conn, project_id, task_id)
    }

    pub fn get_task(&self, project_id: &str, task_id: &str) -> Result<Task, StorageError> {
        load_task(&self.conn, project_id, task_id)
    }

    pub fn transition_task(
        &mut self,
        transition: &Transition<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Vec<EventEnvelope>, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, transition.project_id, transition.task_id)?;
        if task.version != transition.expected_version {
            return Err(StorageError::VersionConflict {
                task_id: task.task_id.clone(),
                expected: transition.expected_version,
                found: task.version,
            });
        }
        if matches!(
            transition.new_status,
            TaskStatus::Queued
                | TaskStatus::Retrying
                | TaskStatus::Waiting
                | TaskStatus::WaitingForApproval
                | TaskStatus::WaitingForQuota
        ) || transition.new_status.requires_lease()
        {
            crate::drift::require_stagnation_clear(&tx, &task)?;
        }
        let new_version = task.version + 1;
        let now = clock.now_unix_seconds();
        let step = transition.step.unwrap_or(task.step);
        tx.execute(
            "UPDATE tasks
             SET status = ?1, wait_reason = ?2, step = ?3, version = ?4, updated_at = ?5
             WHERE task_id = ?6",
            params![
                transition.new_status.as_str(),
                transition.wait_reason,
                step,
                i64::from(new_version),
                now,
                transition.task_id
            ],
        )?;
        let mut events = Vec::with_capacity(transition.events.len());
        for new_event in &transition.events {
            events.push(insert_event_tx(
                &tx,
                transition.project_id,
                transition.task_id,
                new_event.event_type,
                new_event.payload.clone(),
                new_version,
                now,
                redactor,
            )?);
        }
        crate::eta::recompute_eta_tx(
            &tx,
            transition.project_id,
            transition.task_id,
            redactor,
            now,
        )?;
        tx.commit()?;
        Ok(events)
    }

    pub fn save_checkpoint(
        &mut self,
        project_id: &str,
        task_id: &str,
        step: i64,
        state: &Value,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(Checkpoint, EventEnvelope), StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, project_id, task_id)?;
        let (checkpoint, event, _version) = save_checkpoint_tx(
            &tx, project_id, task_id, &task, step, state, clock, redactor,
        )?;
        tx.commit()?;
        Ok((checkpoint, event))
    }

    // ------------------------------------------------------------------
    // Replay, retention and FTS5 search
    // ------------------------------------------------------------------

    pub fn replay(
        &self,
        project_id: &str,
        task_id: &str,
        cursor: Option<&str>,
    ) -> Result<ReplayOutcome, StorageError> {
        let secret = self
            .cursor_secret
            .as_deref()
            .ok_or(StorageError::MissingCursorSecret)?;
        let cursor_seq = match cursor {
            None => 0,
            Some(raw) => {
                let claims = decode_cursor(secret, raw)?;
                verify_binding(&claims, project_id, task_id)?;
                claims.seq
            }
        };
        // Read the task, retention floor, maximum sequence and selected events
        // from one deferred SQLite transaction so a concurrent prune cannot
        // move the floor between statements and silently skip events.
        let tx = self.conn.unchecked_transaction()?;
        // Verify project/task ownership before serving any events.
        let _task = load_task(&tx, project_id, task_id)?;

        let max_seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0)
             FROM events WHERE project_id = ?1 AND task_id = ?2",
            params![project_id, task_id],
            |row| row.get(0),
        )?;
        let floor: Option<i64> = tx
            .query_row(
                "SELECT min_seq FROM retention_floor
                 WHERE project_id = ?1 AND task_id = ?2",
                params![project_id, task_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(min_seq) = floor
            && cursor_seq < min_seq.saturating_sub(1)
        {
            return Ok(ReplayOutcome::ResyncRequired {
                cursor_seq,
                min_seq,
            });
        }
        // Pruned events below the floor no longer contribute to MAX(seq); the
        // floor minus one is the last known position, so a cursor at floor - 1
        // resumes cleanly even when every remaining row was pruned.
        let max_known = floor.map_or(max_seq, |min_seq| max_seq.max(min_seq.saturating_sub(1)));
        if cursor_seq > max_known {
            return Err(StorageError::FutureCursor {
                cursor_seq,
                max_seq: max_known,
            });
        }

        let events = select_events_after(&tx, project_id, task_id, cursor_seq)?;
        let next_cursor = match events.last() {
            Some(last) => Some(encode_cursor(secret, project_id, task_id, last.seq)?),
            None => cursor.map(str::to_string),
        };
        Ok(ReplayOutcome::Events(ReplayPage {
            events,
            next_cursor,
        }))
    }

    /// Deletes task events before `min_seq` together with their FTS rows and
    /// records the retention floor so older cursors return explicit resync.
    pub fn prune_events_before(
        &mut self,
        project_id: &str,
        task_id: &str,
        min_seq: i64,
    ) -> Result<usize, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let _task = load_task(&tx, project_id, task_id)?;
        tx.execute(
            "DELETE FROM events_fts WHERE rowid IN (
                SELECT seq FROM events
                WHERE project_id = ?1 AND task_id = ?2 AND seq < ?3
             )",
            params![project_id, task_id, min_seq],
        )?;
        let deleted = tx.execute(
            "DELETE FROM events
             WHERE project_id = ?1 AND task_id = ?2 AND seq < ?3",
            params![project_id, task_id, min_seq],
        )?;
        tx.execute(
            "INSERT INTO retention_floor (project_id, task_id, min_seq)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(project_id, task_id) DO UPDATE SET
                min_seq = MAX(min_seq, excluded.min_seq)",
            params![project_id, task_id, min_seq],
        )?;
        tx.commit()?;
        Ok(deleted)
    }

    pub fn search_events(
        &self,
        project_id: &str,
        query: &str,
    ) -> Result<Vec<EventEnvelope>, StorageError> {
        // Escape the caller-supplied text as a single FTS5 phrase so hyphens and
        // operators in identifiers cannot produce query syntax errors.
        let escaped = query.replace('"', "\"\"");
        let fts_query = format!("\"{escaped}\"");
        let mut stmt = self.conn.prepare(
            "SELECT e.seq, e.project_id, e.task_id, e.type, e.payload_json,
                    e.state_version, e.created_at, e.schema_version
             FROM events_fts
             JOIN events e ON e.seq = events_fts.rowid
             WHERE events_fts MATCH ?1 AND e.project_id = ?2
             ORDER BY e.seq",
        )?;
        let rows = stmt.query_map(params![fts_query, project_id], map_event_row)?;
        let events = rows.collect::<Result<Vec<_>, _>>()?;
        Ok(events)
    }

    // ------------------------------------------------------------------
    // Effect journal and reconciliation
    // ------------------------------------------------------------------

    pub fn get_journal(&self, idem_key: &str) -> Result<JournalEntry, StorageError> {
        load_journal(&self.conn, idem_key)?.ok_or_else(|| StorageError::JournalNotFound {
            idem_key: idem_key.to_string(),
        })
    }

    /// The stored receipt of the effect behind one `effect_confirmed` event of
    /// this task, if the journal row still is `confirmed`. `None`: there is no
    /// such result. `Some(None)`: the receipt is absent or over `max_bytes`.
    pub fn confirmed_receipt_json(
        &self,
        project_id: &str,
        task_id: &str,
        seq: i64,
        max_bytes: usize,
    ) -> Result<Option<Option<String>>, StorageError> {
        Ok(self
            .conn
            .query_row(
                "SELECT CASE WHEN length(CAST(j.receipt_json AS BLOB)) <= ?4
                             THEN j.receipt_json END
                 FROM events e
                 JOIN journal j
                   ON j.idem_key = json_extract(e.payload_json, '$.idem_key')
                  AND j.effect_id = json_extract(e.payload_json, '$.effect_id')
                  AND j.project_id = e.project_id
                  AND j.task_id = e.task_id
                 WHERE e.seq = ?3 AND e.project_id = ?1 AND e.task_id = ?2
                   AND e.type = 'effect_confirmed' AND j.state = 'confirmed'",
                params![project_id, task_id, seq, max_bytes as i64],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Sequence of this task's newest `effect_confirmed` event.
    pub fn latest_confirmed_effect_seq(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Option<i64>, StorageError> {
        Ok(self.conn.query_row(
            "SELECT max(seq) FROM events
             WHERE project_id = ?1 AND task_id = ?2 AND type = 'effect_confirmed'",
            params![project_id, task_id],
            |row| row.get(0),
        )?)
    }

    pub fn prepare_effect(
        &mut self,
        effect: &NewEffect<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<JournalEntry, StorageError> {
        let NewEffect {
            project_id,
            task_id,
            idem_key,
            effect_id,
            payload,
        } = *effect;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_task_emergency_clear(&tx, project_id, task_id)?;
        let task = load_task(&tx, project_id, task_id)?;
        if let Some(existing) = load_journal(&tx, idem_key)? {
            if existing.project_id == project_id
                && existing.task_id == task_id
                && existing.effect_id == effect_id
            {
                tx.commit()?;
                return Ok(existing);
            }
            return Err(StorageError::JournalConflict {
                idem_key: idem_key.to_string(),
            });
        }
        let redacted_payload = redactor.redact(payload)?;
        crate::fork::require_effect_not_executed(&tx, project_id, task_id, &redacted_payload)?;
        let payload_json = serde_json::to_string(&redacted_payload)?;
        let now = clock.now_unix_seconds();
        tx.execute(
            "INSERT INTO journal
                (idem_key, task_id, project_id, effect_id, state, payload_json,
                 receipt_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'prepared', ?5, NULL, ?6)",
            params![idem_key, task_id, project_id, effect_id, payload_json, now],
        )?;
        insert_event_tx(
            &tx,
            project_id,
            task_id,
            EventType::EffectPrepared,
            json!({"idem_key": idem_key, "effect_id": effect_id}),
            task.version,
            now,
            redactor,
        )?;
        tx.commit()?;
        Ok(JournalEntry {
            idem_key: idem_key.to_string(),
            task_id: task_id.to_string(),
            project_id: project_id.to_string(),
            effect_id: effect_id.to_string(),
            state: JournalState::Prepared,
            payload: redacted_payload,
            receipt: None,
            updated_at: now,
        })
    }

    /// Atomically claims the prepared-to-dispatched transition. Returns
    /// `Some(entry)` only to the single caller that performed the transition;
    /// concurrent or repeated calls return `None` so callers can follow the
    /// read-back reconciliation path instead of dispatching twice.
    pub fn try_mark_dispatched(
        &mut self,
        idem_key: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Option<JournalEntry>, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let mut entry =
            load_journal(&tx, idem_key)?.ok_or_else(|| StorageError::JournalNotFound {
                idem_key: idem_key.to_string(),
            })?;
        crate::emergency_stop::require_task_emergency_clear(
            &tx,
            &entry.project_id,
            &entry.task_id,
        )?;
        if entry.state != JournalState::Prepared {
            tx.commit()?;
            return Ok(None);
        }
        crate::fork::require_effect_not_executed(
            &tx,
            &entry.project_id,
            &entry.task_id,
            &entry.payload,
        )?;
        let task = load_task(&tx, &entry.project_id, &entry.task_id)?;
        let now = clock.now_unix_seconds();
        let changed = tx.execute(
            "UPDATE journal SET state = 'dispatched', updated_at = ?1
             WHERE idem_key = ?2 AND state = 'prepared'",
            params![now, idem_key],
        )?;
        if changed != 1 {
            tx.commit()?;
            return Ok(None);
        }
        insert_event_tx(
            &tx,
            &entry.project_id,
            &entry.task_id,
            EventType::EffectDispatched,
            json!({"idem_key": idem_key, "effect_id": entry.effect_id}),
            task.version,
            now,
            redactor,
        )?;
        tx.commit()?;
        entry.state = JournalState::Dispatched;
        entry.updated_at = now;
        Ok(Some(entry))
    }

    pub fn mark_dispatched(
        &mut self,
        idem_key: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<JournalEntry, StorageError> {
        crate::emergency_stop::require_emergency_not_active(&self.conn)?;
        if let Some(entry) = self.try_mark_dispatched(idem_key, clock, redactor)? {
            return Ok(entry);
        }
        let entry = self.get_journal(idem_key)?;
        crate::emergency_stop::require_task_emergency_clear(
            &self.conn,
            &entry.project_id,
            &entry.task_id,
        )?;
        if entry.state == JournalState::Dispatched {
            Ok(entry)
        } else {
            Err(invalid_transition(&entry, "dispatched"))
        }
    }

    pub fn confirm_effect(
        &mut self,
        idem_key: &str,
        receipt: &Value,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<JournalEntry, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let entry = load_journal(&tx, idem_key)?.ok_or_else(|| StorageError::JournalNotFound {
            idem_key: idem_key.to_string(),
        })?;
        if entry.state == JournalState::Confirmed {
            tx.commit()?;
            return Ok(entry);
        }
        if entry.state != JournalState::Dispatched {
            return Err(invalid_transition(&entry, "confirmed"));
        }
        let confirmed = confirm_effect_tx(&tx, &entry, receipt, clock, redactor)?;
        tx.commit()?;
        Ok(confirmed)
    }

    /// Guard one external retry dispatch behind an immediate transaction so a
    /// concurrent emergency-stop activation cannot commit between the gate
    /// check and the external call.
    pub fn verify_dispatch_gate(
        &mut self,
        project_id: &str,
        task_id: &str,
    ) -> Result<(), StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        crate::emergency_stop::require_task_emergency_clear(&tx, project_id, task_id)?;
        tx.commit()?;
        Ok(())
    }

    pub fn reject_effect(
        &mut self,
        idem_key: &str,
        reason: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<JournalEntry, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let mut entry =
            load_journal(&tx, idem_key)?.ok_or_else(|| StorageError::JournalNotFound {
                idem_key: idem_key.to_string(),
            })?;
        if entry.state == JournalState::Rejected {
            tx.commit()?;
            return Ok(entry);
        }
        if !matches!(
            entry.state,
            JournalState::Prepared | JournalState::Dispatched
        ) {
            return Err(invalid_transition(&entry, "rejected"));
        }
        let task = load_task(&tx, &entry.project_id, &entry.task_id)?;
        crate::emergency_stop::require_task_emergency_clear(
            &tx,
            &entry.project_id,
            &entry.task_id,
        )?;
        let now = clock.now_unix_seconds();
        tx.execute(
            "UPDATE journal SET state = 'rejected', updated_at = ?1 WHERE idem_key = ?2",
            params![now, idem_key],
        )?;
        insert_event_tx(
            &tx,
            &entry.project_id,
            &entry.task_id,
            EventType::EffectRejected,
            json!({"idem_key": idem_key, "effect_id": entry.effect_id, "reason": reason}),
            task.version,
            now,
            redactor,
        )?;
        tx.commit()?;
        entry.state = JournalState::Rejected;
        entry.updated_at = now;
        Ok(entry)
    }

    /// Marks an uncertain dispatched effect and moves the task to
    /// `reconciling`. No automatic retry happens after this point.
    pub fn mark_effect_uncertain(
        &mut self,
        idem_key: &str,
        reason: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<JournalEntry, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let mut entry =
            load_journal(&tx, idem_key)?.ok_or_else(|| StorageError::JournalNotFound {
                idem_key: idem_key.to_string(),
            })?;
        if entry.state == JournalState::Uncertain {
            tx.commit()?;
            return Ok(entry);
        }
        if entry.state != JournalState::Dispatched {
            return Err(invalid_transition(&entry, "uncertain"));
        }
        let task = load_task(&tx, &entry.project_id, &entry.task_id)?;
        crate::emergency_stop::require_task_emergency_clear(
            &tx,
            &entry.project_id,
            &entry.task_id,
        )?;
        let now = mark_effect_uncertain_tx(&tx, &entry, &task, reason, clock, redactor)?;
        tx.commit()?;
        entry.state = JournalState::Uncertain;
        entry.updated_at = now;
        Ok(entry)
    }

    /// Recovery pass for one task. `prepared` rows are left for the normal
    /// path, `dispatched` rows reconcile against authoritative read-back, retry
    /// only under the same idempotency key when definitively not applied, and
    /// stop in `uncertain`/`reconciling` with zero retries when read-back is
    /// unavailable or ambiguous. `uncertain` rows are never retried.
    /// Each dispatched row is admitted and settled in its own immediate
    /// transaction; a later refusal does not roll back previously settled rows.
    /// See [`EffectReceiver`] for the callback constraints under this lock.
    pub fn recover_task(
        &mut self,
        project_id: &str,
        task_id: &str,
        receiver: &mut dyn EffectReceiver,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Vec<RecoveryOutcome>, StorageError> {
        crate::emergency_stop::require_emergency_not_active(&self.conn)?;
        let task = load_task(&self.conn, project_id, task_id)?;
        crate::emergency_stop::require_task_emergency_clear(&self.conn, project_id, task_id)?;
        match crate::drift::require_stagnation_clear(&self.conn, &task) {
            Ok(()) => {}
            Err(refusal @ StorageError::Drift(_)) => {
                return stopped_recovery_outcomes(&self.conn, project_id, task_id, refusal);
            }
            Err(error) => return Err(error),
        }
        let entries = {
            let mut stmt = self.conn.prepare(
                "SELECT idem_key, task_id, project_id, effect_id, state,
                        payload_json, receipt_json, updated_at
                 FROM journal
                 WHERE project_id = ?1 AND task_id = ?2
                 ORDER BY idem_key",
            )?;
            let rows = stmt.query_map(params![project_id, task_id], map_journal_row)?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut outcomes = Vec::new();
        for entry in entries {
            if let Some(outcome) = skip_recovery_outcome(&entry) {
                outcomes.push(outcome);
                continue;
            }

            // Serialize admission, receiver calls and journal settlement with
            // emergency/stagnation writers. Release the lock after each row.
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            crate::emergency_stop::require_task_emergency_clear(&tx, project_id, task_id)?;
            let task = load_task(&tx, project_id, task_id)?;
            match crate::drift::require_stagnation_clear(&tx, &task) {
                Ok(()) => {}
                Err(refusal @ StorageError::Drift(_)) => {
                    return stopped_recovery_outcomes(&tx, project_id, task_id, refusal);
                }
                Err(error) => return Err(error),
            }
            let current = load_journal(&tx, &entry.idem_key)?.ok_or_else(|| {
                StorageError::JournalNotFound {
                    idem_key: entry.idem_key,
                }
            })?;
            if let Some(outcome) = skip_recovery_outcome(&current) {
                tx.commit()?;
                outcomes.push(outcome);
                continue;
            }

            let idem_key = &current.idem_key;
            let uncertain_reason = match receiver.read_back(idem_key) {
                ReadBack::Applied { receipt } => {
                    reconcile_from_read_back_tx(&tx, &current, &task, &receipt, clock, redactor)?;
                    outcomes.push(RecoveryOutcome::ConfirmedFromReadBack {
                        idem_key: idem_key.clone(),
                    });
                    None
                }
                ReadBack::NotApplied => {
                    let payload_json = serde_json::to_string(&current.payload)?;
                    match receiver.dispatch(idem_key, &current.effect_id, &payload_json) {
                        Ok(receipt) => {
                            confirm_effect_tx(&tx, &current, &receipt, clock, redactor)?;
                            outcomes.push(RecoveryOutcome::RetriedConfirmed {
                                idem_key: idem_key.clone(),
                            });
                            None
                        }
                        Err(_) => Some("dispatch_retry_failed"),
                    }
                }
                ReadBack::Unavailable => Some("read_back_unavailable"),
                ReadBack::Ambiguous => Some("read_back_ambiguous"),
            };
            if let Some(reason) = uncertain_reason {
                mark_effect_uncertain_tx(&tx, &current, &task, reason, clock, redactor)?;
                outcomes.push(RecoveryOutcome::MarkedUncertain {
                    idem_key: idem_key.clone(),
                    reason: reason.to_string(),
                });
            }
            tx.commit()?;
        }
        Ok(outcomes)
    }
}

fn mark_effect_uncertain_tx(
    tx: &Transaction<'_>,
    entry: &JournalEntry,
    task: &Task,
    reason: &str,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> Result<i64, StorageError> {
    let new_version = task.version + 1;
    let now = clock.now_unix_seconds();
    tx.execute(
        "UPDATE tasks
         SET status = ?1, wait_reason = 'reconciliation_required',
             version = ?2, updated_at = ?3
         WHERE task_id = ?4",
        params![
            TaskStatus::Reconciling.as_str(),
            i64::from(new_version),
            now,
            entry.task_id
        ],
    )?;
    tx.execute(
        "UPDATE journal SET state = 'uncertain', updated_at = ?1 WHERE idem_key = ?2",
        params![now, entry.idem_key],
    )?;
    insert_event_tx(
        tx,
        &entry.project_id,
        &entry.task_id,
        EventType::TaskStatusChanged,
        json!({
            "from": task.status.as_str(),
            "to": TaskStatus::Reconciling.as_str(),
            "reason": reason
        }),
        new_version,
        now,
        redactor,
    )?;
    insert_event_tx(
        tx,
        &entry.project_id,
        &entry.task_id,
        EventType::EffectUncertain,
        json!({
            "idem_key": entry.idem_key,
            "effect_id": entry.effect_id,
            "reason": reason
        }),
        new_version,
        now,
        redactor,
    )?;
    crate::eta::recompute_eta_tx(tx, &entry.project_id, &entry.task_id, redactor, now)?;
    Ok(now)
}

fn reconcile_from_read_back_tx(
    tx: &Transaction<'_>,
    entry: &JournalEntry,
    task: &Task,
    receipt: &Value,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> Result<(), StorageError> {
    let redacted_receipt = redactor.redact(receipt)?;
    let receipt_json = serde_json::to_string(&redacted_receipt)?;
    let now = clock.now_unix_seconds();
    tx.execute(
        "UPDATE journal
         SET state = 'reconciled', receipt_json = ?1, updated_at = ?2
         WHERE idem_key = ?3",
        params![receipt_json, now, entry.idem_key],
    )?;
    crate::conflicts::resolve_promotion_tx(
        tx,
        &entry.project_id,
        &entry.task_id,
        &entry.idem_key,
        &entry.effect_id,
        &entry.payload,
        now,
    )?;
    insert_event_tx(
        tx,
        &entry.project_id,
        &entry.task_id,
        EventType::EffectReconciled,
        json!({
            "idem_key": entry.idem_key,
            "effect_id": entry.effect_id,
            "resolution": "applied"
        }),
        task.version,
        now,
        redactor,
    )?;
    Ok(())
}

fn stopped_recovery_outcomes(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    refusal: StorageError,
) -> Result<Vec<RecoveryOutcome>, StorageError> {
    // Existing uncertainty takes precedence. Do not process any other row.
    let mut stmt = conn.prepare(
        "SELECT idem_key FROM journal
         WHERE project_id = ?1 AND task_id = ?2 AND state = 'uncertain'
         ORDER BY idem_key",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok(RecoveryOutcome::SkippedUncertain {
            idem_key: row.get(0)?,
        })
    })?;
    let outcomes = rows.collect::<Result<Vec<_>, _>>()?;
    if outcomes.is_empty() {
        Err(refusal)
    } else {
        Ok(outcomes)
    }
}

fn skip_recovery_outcome(entry: &JournalEntry) -> Option<RecoveryOutcome> {
    let idem_key = entry.idem_key.clone();
    match entry.state {
        JournalState::Prepared => Some(RecoveryOutcome::SkippedPrepared { idem_key }),
        JournalState::Uncertain => Some(RecoveryOutcome::SkippedUncertain { idem_key }),
        JournalState::Confirmed
        | JournalState::Reconciled
        | JournalState::Rejected
        | JournalState::Compensated => Some(RecoveryOutcome::SkippedFinal { idem_key }),
        JournalState::Dispatched => None,
    }
}

fn confirm_effect_tx(
    tx: &rusqlite::Transaction<'_>,
    entry: &JournalEntry,
    receipt: &Value,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> Result<JournalEntry, StorageError> {
    let task = load_task(tx, &entry.project_id, &entry.task_id)?;
    crate::emergency_stop::require_task_emergency_clear(tx, &entry.project_id, &entry.task_id)?;
    let redacted_receipt = redactor.redact(receipt)?;
    let receipt_json = serde_json::to_string(&redacted_receipt)?;
    let now = clock.now_unix_seconds();
    tx.execute(
        "UPDATE journal
         SET state = 'confirmed', receipt_json = ?1, updated_at = ?2
         WHERE idem_key = ?3",
        params![receipt_json, now, entry.idem_key],
    )?;
    crate::conflicts::resolve_promotion_tx(
        tx,
        &entry.project_id,
        &entry.task_id,
        &entry.idem_key,
        &entry.effect_id,
        &entry.payload,
        now,
    )?;
    insert_event_tx(
        tx,
        &entry.project_id,
        &entry.task_id,
        EventType::EffectConfirmed,
        json!({"idem_key": entry.idem_key, "effect_id": entry.effect_id}),
        task.version,
        now,
        redactor,
    )?;
    let mut confirmed = entry.clone();
    confirmed.state = JournalState::Confirmed;
    confirmed.receipt = Some(redacted_receipt);
    confirmed.updated_at = now;
    Ok(confirmed)
}

fn invalid_transition(entry: &JournalEntry, to: &str) -> StorageError {
    StorageError::InvalidJournalTransition {
        idem_key: entry.idem_key.clone(),
        from: entry.state.as_str().to_string(),
        to: to.to_string(),
    }
}

pub(crate) fn load_task(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Task, StorageError> {
    let row: Option<TaskRow> = conn
        .query_row(
            "SELECT task_id, project_id, status, step, version, wait_reason, updated_at,
                    resume_policy, next_eligible_at, attempt, lease_epoch, steering_version
             FROM tasks WHERE task_id = ?1",
            params![task_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(9)?,
                    row.get(10)?,
                    row.get(11)?,
                ))
            },
        )
        .optional()?;
    let Some((
        task_id,
        found_project,
        status,
        step,
        version,
        wait_reason,
        updated_at,
        resume_policy,
        next_eligible_at,
        attempt,
        lease_epoch,
        steering_version,
    )) = row
    else {
        return Err(StorageError::TaskNotFound {
            task_id: task_id.to_string(),
        });
    };
    if found_project != project_id {
        return Err(StorageError::ProjectMismatch {
            task_id,
            expected: project_id.to_string(),
            actual: found_project,
        });
    }
    let status =
        TaskStatus::from_str(&status).map_err(|err| StorageError::UnknownTaskStatus(err.0))?;
    let resume_policy = ResumePolicy::from_str(&resume_policy)
        .map_err(|err| StorageError::InvalidStoredValue(err.to_string()))?;
    Ok(Task {
        task_id,
        project_id: found_project,
        status,
        step,
        version: u32::try_from(version)
            .map_err(|_| StorageError::UnknownTaskStatus(format!("invalid version {version}")))?,
        wait_reason,
        updated_at,
        resume_policy,
        next_eligible_at,
        attempt: u32::try_from(attempt)
            .map_err(|_| StorageError::UnknownTaskStatus(format!("invalid attempt {attempt}")))?,
        lease_epoch: u32::try_from(lease_epoch).map_err(|_| {
            StorageError::UnknownTaskStatus(format!("invalid lease epoch {lease_epoch}"))
        })?,
        steering_version: u32::try_from(steering_version).map_err(|_| {
            StorageError::InvalidStoredValue(format!("invalid steering version {steering_version}"))
        })?,
    })
}

pub(crate) fn attempt_key(task_id: &str, attempt: u32) -> String {
    format!("{task_id}-a{attempt}")
}

/// Writes a redacted checkpoint, bumps the task version, appends the
/// `checkpoint_saved` event and records the versioned history row inside the
/// caller's transaction. Returns the checkpoint, its event and its history
/// version.
#[allow(clippy::too_many_arguments)]
pub(crate) fn save_checkpoint_tx(
    tx: &Transaction<'_>,
    project_id: &str,
    task_id: &str,
    task: &Task,
    step: i64,
    state: &Value,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> Result<(Checkpoint, EventEnvelope, i64), StorageError> {
    let new_version = task.version + 1;
    let now = clock.now_unix_seconds();
    let redacted_state = redactor.redact(state)?;
    if crate::eta::eta_schema_present(tx)? {
        crate::eta::validate_checkpoint_agent_estimate(state, &redacted_state)?;
        crate::eta::record_checkpoint_agent_hint(
            tx,
            project_id,
            task_id,
            task.attempt,
            state,
            now,
        )?;
    }
    let state_json = serde_json::to_string(&redacted_state)?;
    let checkpoint_version: i64 = tx.query_row(
        "SELECT COALESCE(MAX(version), 0) + 1
         FROM checkpoint_history WHERE task_id = ?1",
        params![task_id],
        |row| row.get(0),
    )?;
    tx.execute(
        "UPDATE tasks
         SET step = ?1, version = ?2, updated_at = ?3
         WHERE task_id = ?4",
        params![step, i64::from(new_version), now, task_id],
    )?;
    let event = insert_event_tx(
        tx,
        project_id,
        task_id,
        EventType::CheckpointSaved,
        json!({"step": step, "checkpoint_version": checkpoint_version}),
        new_version,
        now,
        redactor,
    )?;
    tx.execute(
        "INSERT INTO checkpoints
            (task_id, project_id, step, state_json, event_seq, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(task_id) DO UPDATE SET
            project_id = excluded.project_id,
            step = excluded.step,
            state_json = excluded.state_json,
            event_seq = excluded.event_seq,
            updated_at = excluded.updated_at",
        params![task_id, project_id, step, state_json, event.seq, now],
    )?;
    tx.execute(
        "INSERT INTO checkpoint_history
            (project_id, task_id, version, step, state_json, event_seq, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            project_id,
            task_id,
            checkpoint_version,
            step,
            state_json,
            event.seq,
            now
        ],
    )?;
    crate::drift::record_checkpoint_attempt_tx(
        tx,
        project_id,
        task_id,
        checkpoint_version,
        task.attempt,
    )?;
    let checkpoint = Checkpoint {
        task_id: task_id.to_string(),
        project_id: project_id.to_string(),
        step,
        state: redacted_state,
        event_seq: event.seq,
        updated_at: now,
    };
    crate::eta::recompute_eta_tx(tx, project_id, task_id, redactor, now)?;
    Ok((checkpoint, event, checkpoint_version))
}

pub(crate) fn load_journal(
    conn: &Connection,
    idem_key: &str,
) -> Result<Option<JournalEntry>, StorageError> {
    let row: Option<JournalRow> = conn
        .query_row(
            "SELECT idem_key, task_id, project_id, effect_id, state,
                    payload_json, receipt_json, updated_at
             FROM journal WHERE idem_key = ?1",
            params![idem_key],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                ))
            },
        )
        .optional()?;
    row.map(map_journal_tuple).transpose()
}

fn map_journal_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<JournalEntry> {
    let state_text: String = row.get(4)?;
    let state = journal_state_from_str(&state_text).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let payload_json: String = row.get(5)?;
    let payload: Value = serde_json::from_str(&payload_json).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let receipt_json: Option<String> = row.get(6)?;
    let receipt = receipt_json
        .map(|text| serde_json::from_str(&text))
        .transpose()
        .map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(err))
        })?;
    Ok(JournalEntry {
        idem_key: row.get(0)?,
        task_id: row.get(1)?,
        project_id: row.get(2)?,
        effect_id: row.get(3)?,
        state,
        payload,
        receipt,
        updated_at: row.get(7)?,
    })
}

fn journal_state_from_str(state: &str) -> Result<JournalState, StorageError> {
    match state {
        "prepared" => Ok(JournalState::Prepared),
        "dispatched" => Ok(JournalState::Dispatched),
        "confirmed" => Ok(JournalState::Confirmed),
        "rejected" => Ok(JournalState::Rejected),
        "uncertain" => Ok(JournalState::Uncertain),
        "reconciled" => Ok(JournalState::Reconciled),
        "compensated" => Ok(JournalState::Compensated),
        other => Err(StorageError::UnknownJournalState(other.to_string())),
    }
}

fn map_journal_tuple(tuple: JournalRow) -> Result<JournalEntry, StorageError> {
    let (idem_key, task_id, project_id, effect_id, state, payload_json, receipt_json, updated_at) =
        tuple;
    let state = journal_state_from_str(&state)?;
    Ok(JournalEntry {
        idem_key,
        task_id,
        project_id,
        effect_id,
        state,
        payload: serde_json::from_str(&payload_json)?,
        receipt: receipt_json
            .map(|text| serde_json::from_str(&text))
            .transpose()?,
        updated_at,
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn insert_event_tx(
    tx: &Transaction<'_>,
    project_id: &str,
    task_id: &str,
    event_type: EventType,
    payload: Value,
    state_version: u32,
    created_at: i64,
    redactor: &dyn PayloadRedactor,
) -> Result<EventEnvelope, StorageError> {
    let redacted = redactor.redact(&payload)?;
    let payload_json = serde_json::to_string(&redacted)?;
    insert_event_row_tx(
        tx,
        project_id,
        task_id,
        event_type,
        redacted,
        &payload_json,
        state_version,
        created_at,
    )
}

/// Inserts an already-redacted event payload inside the caller's connection or
/// transaction.
#[allow(clippy::too_many_arguments)]
pub(crate) fn insert_event_row_tx(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    event_type: EventType,
    redacted: Value,
    payload_json: &str,
    state_version: u32,
    created_at: i64,
) -> Result<EventEnvelope, StorageError> {
    conn.execute(
        "INSERT INTO events
            (project_id, task_id, type, payload_json, state_version, created_at, schema_version)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            project_id,
            task_id,
            event_type.as_str(),
            payload_json,
            i64::from(state_version),
            created_at,
            i64::from(EVENT_SCHEMA_VERSION)
        ],
    )?;
    let seq = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO events_fts (rowid, project_id, task_id, event_type, text)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![seq, project_id, task_id, event_type.as_str(), payload_json],
    )?;
    Ok(EventEnvelope::new(
        seq,
        project_id,
        task_id,
        event_type,
        redacted,
        state_version,
        created_at,
    ))
}

fn select_events_after(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    after_seq: i64,
) -> Result<Vec<EventEnvelope>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT seq, project_id, task_id, type, payload_json,
                state_version, created_at, schema_version
         FROM events
         WHERE project_id = ?1 AND task_id = ?2 AND seq > ?3
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id, after_seq], map_event_row)?;
    let events = rows.collect::<Result<Vec<_>, _>>()?;
    Ok(events)
}

pub(crate) fn map_event_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<EventEnvelope> {
    let type_text: String = row.get(3)?;
    let event_type = match EventType::from_str(&type_text) {
        Ok(kind) => kind,
        Err(err) => {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                3,
                rusqlite::types::Type::Text,
                Box::new(err),
            ));
        }
    };
    let payload_json: String = row.get(4)?;
    let payload: Value = match serde_json::from_str(&payload_json) {
        Ok(value) => value,
        Err(err) => {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                4,
                rusqlite::types::Type::Text,
                Box::new(err),
            ));
        }
    };
    let state_version: i64 = row.get(5)?;
    let created_at: i64 = row.get(6)?;
    let schema_version: i64 = row.get(7)?;
    Ok(EventEnvelope {
        seq: row.get(0)?,
        project_id: row.get(1)?,
        task_id: row.get(2)?,
        event_type,
        payload,
        state_version: state_version as u32,
        created_at,
        schema_version: schema_version as u32,
    })
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(text: &str) -> Result<Vec<u8>, StorageError> {
    if !text.len().is_multiple_of(2) {
        return Err(StorageError::MissingCursorSecret);
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    for pair in text.as_bytes().as_chunks::<2>().0 {
        let hi = hex_digit(pair[0])?;
        let lo = hex_digit(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_digit(byte: u8) -> Result<u8, StorageError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(StorageError::MissingCursorSecret),
    }
}
