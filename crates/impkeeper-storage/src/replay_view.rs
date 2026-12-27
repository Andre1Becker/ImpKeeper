//! Recorded execution replay view (Q275): a read-only projection of one task's
//! recorded run. It only selects rows; nothing is dispatched, reconciled,
//! migrated or written, so it works on a connection opened read-only.

use rusqlite::params;
use serde::Serialize;

use impkeeper_core::event::EventEnvelope;

use crate::db::{Database, JournalEntry, Task, load_journal, load_task, map_event_row};
use crate::error::StorageError;
use crate::fork::{TaskFork, load_fork};
use crate::handover::TaskHandover;
use crate::migrations;
use crate::orchestrator::{CheckpointVersion, TaskAttempt};

pub const REPLAY_VIEW_VERSION: u32 = 1;
/// Events per page; continue with `after_seq = next_after_seq`.
pub const MAX_REPLAY_VIEW_EVENTS: usize = 1000;
/// Newest entries kept of each of attempts, checkpoints and effects.
pub const MAX_REPLAY_VIEW_ENTRIES: usize = 256;
/// First schema that has every table the view reads.
const MIN_SCHEMA_VERSION: i64 = 38;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReplayView {
    pub view_version: u32,
    pub task_id: String,
    pub project_id: String,
    pub status: String,
    pub task_version: u32,
    pub fork: Option<TaskFork>,
    pub attempts: Vec<TaskAttempt>,
    pub checkpoints: Vec<CheckpointVersion>,
    pub handovers: Vec<TaskHandover>,
    pub effects: Vec<JournalEntry>,
    pub events: Vec<EventEnvelope>,
    /// Set when more events follow this page.
    pub next_after_seq: Option<i64>,
    /// Lowest event sequence still retained, when older events were pruned.
    pub retained_from_seq: Option<i64>,
    /// Names of the sections cut to [`MAX_REPLAY_VIEW_ENTRIES`].
    pub truncated: Vec<&'static str>,
}

fn keep_newest<T>(items: &mut Vec<T>, name: &'static str, truncated: &mut Vec<&'static str>) {
    if items.len() > MAX_REPLAY_VIEW_ENTRIES {
        items.drain(..items.len() - MAX_REPLAY_VIEW_ENTRIES);
        truncated.push(name);
    }
}

impl Database {
    /// Reads one task's recorded run from a single deferred transaction.
    pub fn replay_view(
        &self,
        project_id: &str,
        task_id: &str,
        after_seq: i64,
    ) -> Result<ReplayView, StorageError> {
        if migrations::current_version(&self.conn)? < MIN_SCHEMA_VERSION {
            return Err(StorageError::InvalidInput("replay_view_schema".into()));
        }
        let tx = self.conn.unchecked_transaction()?;
        let task: Task = load_task(&tx, project_id, task_id)?;
        let mut truncated = Vec::new();

        let mut attempts = self.list_attempts(project_id, task_id)?;
        keep_newest(&mut attempts, "attempts", &mut truncated);
        let mut checkpoints = self.list_checkpoint_history(project_id, task_id)?;
        keep_newest(&mut checkpoints, "checkpoints", &mut truncated);

        let keys: Vec<String> = tx
            .prepare(
                "SELECT idem_key FROM journal
                 WHERE project_id = ?1 AND task_id = ?2 ORDER BY rowid ASC",
            )?
            .query_map(params![project_id, task_id], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        let mut effects = Vec::with_capacity(keys.len());
        for key in keys {
            effects.extend(load_journal(&tx, &key)?);
        }
        keep_newest(&mut effects, "effects", &mut truncated);

        let mut events: Vec<EventEnvelope> = tx
            .prepare(
                "SELECT seq, project_id, task_id, type, payload_json,
                        state_version, created_at, schema_version
                 FROM events
                 WHERE project_id = ?1 AND task_id = ?2 AND seq > ?3
                 ORDER BY seq ASC LIMIT ?4",
            )?
            .query_map(
                params![
                    project_id,
                    task_id,
                    after_seq,
                    MAX_REPLAY_VIEW_EVENTS as i64 + 1
                ],
                map_event_row,
            )?
            .collect::<Result<_, _>>()?;
        let next_after_seq = if events.len() > MAX_REPLAY_VIEW_EVENTS {
            events.truncate(MAX_REPLAY_VIEW_EVENTS);
            events.last().map(|event| event.seq)
        } else {
            None
        };
        let retained_from_seq = tx.query_row(
            "SELECT MAX(min_seq) FROM retention_floor
             WHERE project_id = ?1 AND task_id = ?2",
            params![project_id, task_id],
            |row| row.get(0),
        )?;

        Ok(ReplayView {
            view_version: REPLAY_VIEW_VERSION,
            fork: load_fork(&tx, task_id)?,
            handovers: self.list_handovers(project_id, task_id)?,
            status: task.status.as_str().to_string(),
            task_version: task.version,
            task_id: task.task_id,
            project_id: task.project_id,
            attempts,
            checkpoints,
            effects,
            events,
            next_after_seq,
            retained_from_seq,
            truncated,
        })
    }
}
