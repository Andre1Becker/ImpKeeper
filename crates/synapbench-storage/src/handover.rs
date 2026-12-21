//! Versioned session rotation and provider-change handover: append-only
//! handover records, provider-neutral canonical context snapshots and the
//! handover attempt transition. Provider native state is never authority and
//! is never stored here; no handover call invokes a model, provider or worker.

use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use synapbench_core::clock::Clock;
use synapbench_core::event::EventType;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_core::task::TaskStatus;

use crate::db::{Database, Task, attempt_key, insert_event_tx, load_task};
use crate::error::StorageError;
use crate::orchestrator::{column_exists, table_exists};

pub const SESSION_HANDOVER_SCHEMA_REASON: &str = "session_handover_schema";
pub const MAX_HANDOVER_ACTOR_CHARS: usize = 128;
pub const MAX_HANDOVER_ROUTE_CHARS: usize = 128;
pub const MAX_HANDOVER_SESSION_CHARS: usize = 128;
pub const MAX_HANDOVER_NOTE_CHARS: usize = 256;
pub const MAX_HANDOVER_LIST: usize = 64;
pub const MAX_CONTEXT_ENTRIES: usize = 16;
pub const MAX_CONTEXT_ENTRY_KIND_CHARS: usize = 64;
pub const MAX_CONTEXT_ENTRY_CHARS: usize = 512;
pub const MAX_LOSS_NOTES: usize = 16;
pub const MAX_LOSS_NOTE_CHARS: usize = 256;

const HANDOVER_TABLES: [&str; 2] = ["task_handovers", "task_context_snapshots"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoverKind {
    SessionRotation,
    ProviderChange,
    Failover,
}

impl HandoverKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SessionRotation => "session_rotation",
            Self::ProviderChange => "provider_change",
            Self::Failover => "failover",
        }
    }
}

impl std::fmt::Display for HandoverKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("unknown handover kind: {0}")]
pub struct UnknownHandoverKind(pub String);

impl FromStr for HandoverKind {
    type Err = UnknownHandoverKind;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "session_rotation" => Ok(Self::SessionRotation),
            "provider_change" => Ok(Self::ProviderChange),
            "failover" => Ok(Self::Failover),
            other => Err(UnknownHandoverKind(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextEntry {
    pub kind: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextEntryDraft<'a> {
    pub kind: &'a str,
    pub content: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextSnapshotDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub entries: &'a [ContextEntryDraft<'a>],
    pub loss_notes: &'a [&'a str],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskContextSnapshot {
    pub project_id: String,
    pub task_id: String,
    pub version: u32,
    pub entries: Vec<ContextEntry>,
    pub loss_notes: Vec<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoverDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_task_version: u32,
    pub kind: &'a str,
    pub source_provider: &'a str,
    pub source_model: &'a str,
    pub target_provider: &'a str,
    pub target_model: &'a str,
    pub source_session: &'a str,
    pub target_session: &'a str,
    pub checkpoint_version: u32,
    pub context_version: u32,
    pub target_context_tokens: Option<u64>,
    pub actor: &'a str,
    pub note: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskHandover {
    pub project_id: String,
    pub task_id: String,
    pub handover_seq: u32,
    pub kind: HandoverKind,
    pub source_provider: String,
    pub source_model: String,
    pub target_provider: String,
    pub target_model: String,
    pub source_session: String,
    pub target_session: String,
    pub note: String,
    pub checkpoint_version: u32,
    pub context_version: u32,
    pub actor: String,
    pub recorded_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HandoverOutcome {
    pub handover: TaskHandover,
    pub task: Task,
    pub attempt: crate::orchestrator::TaskAttempt,
}

/// Conservative protected-context floor: one token per UTF-8 byte of every
/// canonical entry kind and content, so a target capacity below this value can
/// never hold the retained canonical context without truncation.
pub fn protected_context_floor(entries: &[ContextEntry]) -> u64 {
    entries
        .iter()
        .map(|entry| (entry.kind.len() + entry.content.len()) as u64)
        .sum()
}

pub(crate) fn require_handover_schema(conn: &Connection) -> Result<(), StorageError> {
    for table in HANDOVER_TABLES {
        if !table_exists(conn, table)? {
            return Err(StorageError::InvalidInput(
                SESSION_HANDOVER_SCHEMA_REASON.into(),
            ));
        }
    }
    if !column_exists(conn, "task_attempts", "handover_seq")? {
        return Err(StorageError::InvalidInput(
            SESSION_HANDOVER_SCHEMA_REASON.into(),
        ));
    }
    Ok(())
}

pub(crate) fn is_token(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

pub(crate) fn redact_text(
    redactor: &dyn PayloadRedactor,
    value: &str,
) -> Result<String, StorageError> {
    let redacted = redactor
        .redact(&Value::String(value.to_string()))
        .map_err(|_| StorageError::Handover("handover_redaction"))?;
    redacted
        .as_str()
        .map(str::to_string)
        .ok_or(StorageError::Handover("handover_redaction"))
}

pub(crate) fn redact_unchanged(
    redactor: &dyn PayloadRedactor,
    value: &str,
) -> Result<String, StorageError> {
    let redacted = redact_text(redactor, value)?;
    if redacted != value {
        return Err(StorageError::Handover("handover_redaction"));
    }
    Ok(redacted)
}

pub(crate) fn validate_text(
    label: &'static str,
    value: &str,
    max_chars: usize,
) -> Result<(), StorageError> {
    if value.is_empty() || value.chars().count() > max_chars || value.chars().any(char::is_control)
    {
        return Err(StorageError::Handover(label));
    }
    Ok(())
}

pub(crate) fn checkpoint_exists(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    version: u32,
) -> Result<bool, StorageError> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM checkpoint_history
             WHERE project_id = ?1 AND task_id = ?2 AND version = ?3",
            params![project_id, task_id, i64::from(version)],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

pub(crate) fn load_context_snapshot_conn(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    version: u32,
) -> Result<Option<TaskContextSnapshot>, StorageError> {
    let row: Option<(String, String, i64)> = conn
        .query_row(
            "SELECT entries_json, loss_notes_json, created_at
             FROM task_context_snapshots
             WHERE project_id = ?1 AND task_id = ?2 AND version = ?3",
            params![project_id, task_id, i64::from(version)],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((entries_json, loss_notes_json, created_at)) = row else {
        return Ok(None);
    };
    let entries: Vec<ContextEntry> = serde_json::from_str(&entries_json)?;
    let loss_notes: Vec<String> = serde_json::from_str(&loss_notes_json)?;
    Ok(Some(TaskContextSnapshot {
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        version,
        entries,
        loss_notes,
        created_at,
    }))
}

pub(crate) fn latest_handover_conn(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Option<TaskHandover>, StorageError> {
    conn.query_row(
        "SELECT project_id, task_id, handover_seq, kind, source_provider, source_model,
                target_provider, target_model, source_session, target_session, note,
                checkpoint_version, context_version, actor, recorded_at
         FROM task_handovers
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY handover_seq DESC LIMIT 1",
        params![project_id, task_id],
        map_handover_row,
    )
    .optional()
    .map_err(StorageError::from)
}

fn map_handover_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskHandover> {
    let kind_text: String = row.get(3)?;
    let kind = HandoverKind::from_str(&kind_text).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(err))
    })?;
    Ok(TaskHandover {
        project_id: row.get(0)?,
        task_id: row.get(1)?,
        handover_seq: row.get::<_, i64>(2)? as u32,
        kind,
        source_provider: row.get(4)?,
        source_model: row.get(5)?,
        target_provider: row.get(6)?,
        target_model: row.get(7)?,
        source_session: row.get(8)?,
        target_session: row.get(9)?,
        note: row.get(10)?,
        checkpoint_version: row.get::<_, i64>(11)? as u32,
        context_version: row.get::<_, i64>(12)? as u32,
        actor: row.get(13)?,
        recorded_at: row.get(14)?,
    })
}

impl Database {
    /// Explicit trusted-host call: append a versioned canonical, provider-
    /// neutral context snapshot with bounded redacted loss notes. Snapshots
    /// are immutable and never carry provider session, cache or reasoning
    /// handle state.
    pub fn record_context_snapshot(
        &mut self,
        draft: ContextSnapshotDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<TaskContextSnapshot, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_handover_schema(&tx)?;
        let _task = load_task(&tx, draft.project_id, draft.task_id)?;
        if draft.entries.is_empty() || draft.entries.len() > MAX_CONTEXT_ENTRIES {
            return Err(StorageError::Handover("handover_context"));
        }
        if draft.loss_notes.len() > MAX_LOSS_NOTES {
            return Err(StorageError::Handover("handover_context"));
        }
        let mut entries = Vec::with_capacity(draft.entries.len());
        for entry in draft.entries {
            if !is_token(entry.kind, MAX_CONTEXT_ENTRY_KIND_CHARS) {
                return Err(StorageError::Handover("handover_context"));
            }
            validate_text("handover_context", entry.content, MAX_CONTEXT_ENTRY_CHARS)?;
            entries.push(ContextEntry {
                kind: redact_text(redactor, entry.kind)?,
                content: redact_text(redactor, entry.content)?,
            });
        }
        let mut loss_notes = Vec::with_capacity(draft.loss_notes.len());
        for note in draft.loss_notes {
            validate_text("handover_context", note, MAX_LOSS_NOTE_CHARS)?;
            loss_notes.push(redact_text(redactor, note)?);
        }
        let next_version: i64 = tx.query_row(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM task_context_snapshots
             WHERE project_id = ?1 AND task_id = ?2",
            params![draft.project_id, draft.task_id],
            |row| row.get(0),
        )?;
        let now = clock.now_unix_seconds();
        let entries_json = serde_json::to_string(&entries)?;
        let loss_notes_json = serde_json::to_string(&loss_notes)?;
        tx.execute(
            "INSERT INTO task_context_snapshots
                (project_id, task_id, version, entries_json, loss_notes_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                draft.project_id,
                draft.task_id,
                next_version,
                entries_json,
                loss_notes_json,
                now
            ],
        )?;
        tx.commit()?;
        Ok(TaskContextSnapshot {
            project_id: draft.project_id.to_string(),
            task_id: draft.task_id.to_string(),
            version: u32::try_from(next_version)
                .map_err(|_| StorageError::InvalidStoredValue("context_version".into()))?,
            entries,
            loss_notes,
            created_at: now,
        })
    }

    /// Exact provider-neutral context snapshot readback for one project/task.
    pub fn context_snapshot(
        &self,
        project_id: &str,
        task_id: &str,
        version: u32,
    ) -> Result<Option<TaskContextSnapshot>, StorageError> {
        require_handover_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        load_context_snapshot_conn(&self.conn, project_id, task_id, version)
    }

    /// Ordered bounded listing (at most the 64 most recent handovers, oldest
    /// first) scoped to one project/task.
    pub fn list_handovers(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<TaskHandover>, StorageError> {
        require_handover_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT project_id, task_id, handover_seq, kind, source_provider, source_model,
                    target_provider, target_model, source_session, target_session, note,
                    checkpoint_version, context_version, actor, recorded_at
             FROM (
                 SELECT * FROM task_handovers
                 WHERE project_id = ?1 AND task_id = ?2
                 ORDER BY handover_seq DESC
                 LIMIT ?3
             )
             ORDER BY handover_seq ASC",
        )?;
        let rows = stmt.query_map(
            params![project_id, task_id, MAX_HANDOVER_LIST as i64],
            map_handover_row,
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Explicit trusted-host handover: validates in fixed order with fixed
    /// `handover_*` labels and no partial writes, then closes the open
    /// attempt, opens the next attempt in mode `handover`, queues the task and
    /// appends the handover and status-change events in one immediate
    /// transaction. The replacement attempt carries only references.
    pub fn handover_task(
        &mut self,
        draft: HandoverDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<HandoverOutcome, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_handover_schema(&tx)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let task = load_task(&tx, draft.project_id, draft.task_id)?;
        if task.version != draft.expected_task_version {
            return Err(StorageError::VersionConflict {
                task_id: task.task_id.clone(),
                expected: draft.expected_task_version,
                found: task.version,
            });
        }
        crate::emergency_stop::require_task_emergency_clear(&tx, draft.project_id, draft.task_id)?;
        require_handover_task_state(&tx, &task)?;
        let (kind, note) = validate_handover_fields(&tx, &draft, redactor)?;
        let now = clock.now_unix_seconds();
        let outcome = write_handover_tx(&tx, &task, &draft, kind, note, now, redactor)?;
        tx.commit()?;
        Ok(outcome)
    }
}

/// Validates every handover status, token, route/session, checkpoint,
/// canonical-context, capacity, note and redaction rule in the recorded fixed
/// order. Shared by `handover_task` and the atomic failover application.
pub(crate) struct HandoverEnvelope<'a> {
    pub kind: &'a str,
    pub source_provider: &'a str,
    pub source_model: &'a str,
    pub target_provider: &'a str,
    pub target_model: &'a str,
    pub source_session: &'a str,
    pub target_session: &'a str,
    pub actor: &'a str,
}

/// Shared state gate for all handover paths, before envelope validation.
pub(crate) fn require_handover_task_state(
    conn: &Connection,
    task: &Task,
) -> Result<(), StorageError> {
    if !matches!(
        task.status,
        TaskStatus::Paused | TaskStatus::Stopped | TaskStatus::Failed | TaskStatus::Cancelled
    ) {
        return Err(StorageError::Handover("handover_task_state"));
    }
    match crate::drift::require_stagnation_clear(conn, task) {
        Err(StorageError::Drift(_)) => Err(StorageError::Handover("handover_task_state")),
        result => result,
    }
}

/// Validates actor, kind, route/session tokens and kind semantics in order.
pub(crate) fn validate_handover_envelope(
    envelope: &HandoverEnvelope<'_>,
) -> Result<HandoverKind, StorageError> {
    if !is_token(envelope.actor, MAX_HANDOVER_ACTOR_CHARS) {
        return Err(StorageError::Handover("handover_actor"));
    }
    let kind = HandoverKind::from_str(envelope.kind)
        .map_err(|_| StorageError::Handover("handover_kind"))?;
    for route in [
        envelope.source_provider,
        envelope.source_model,
        envelope.target_provider,
        envelope.target_model,
    ] {
        if !is_token(route, MAX_HANDOVER_ROUTE_CHARS) {
            return Err(StorageError::Handover("handover_route"));
        }
    }
    for session in [envelope.source_session, envelope.target_session] {
        if !is_token(session, MAX_HANDOVER_SESSION_CHARS) {
            return Err(StorageError::Handover("handover_session"));
        }
    }
    let route_changed = envelope.source_provider != envelope.target_provider
        || envelope.source_model != envelope.target_model;
    let session_changed = envelope.source_session != envelope.target_session;
    match kind {
        HandoverKind::SessionRotation => {
            if route_changed {
                return Err(StorageError::Handover("handover_kind"));
            }
            if !session_changed {
                return Err(StorageError::Handover("handover_unchanged"));
            }
        }
        HandoverKind::ProviderChange => {
            if !route_changed {
                return Err(StorageError::Handover("handover_unchanged"));
            }
        }
        HandoverKind::Failover => {
            if !route_changed && !session_changed {
                return Err(StorageError::Handover("handover_unchanged"));
            }
        }
    }
    Ok(kind)
}

pub(crate) fn validate_handover_fields(
    tx: &Connection,
    draft: &HandoverDraft<'_>,
    redactor: &dyn PayloadRedactor,
) -> Result<(HandoverKind, String), StorageError> {
    let kind = validate_handover_envelope(&HandoverEnvelope {
        kind: draft.kind,
        source_provider: draft.source_provider,
        source_model: draft.source_model,
        target_provider: draft.target_provider,
        target_model: draft.target_model,
        source_session: draft.source_session,
        target_session: draft.target_session,
        actor: draft.actor,
    })?;
    if draft.checkpoint_version == 0
        || !checkpoint_exists(
            tx,
            draft.project_id,
            draft.task_id,
            draft.checkpoint_version,
        )?
    {
        return Err(StorageError::Handover("handover_checkpoint_missing"));
    }
    let snapshot =
        load_context_snapshot_conn(tx, draft.project_id, draft.task_id, draft.context_version)?
            .ok_or(StorageError::Handover("handover_context_missing"))?;
    let floor = protected_context_floor(&snapshot.entries);
    if draft
        .target_context_tokens
        .is_none_or(|capacity| capacity < floor)
    {
        return Err(StorageError::Handover("handover_context_too_small"));
    }
    validate_text("handover_note", draft.note, MAX_HANDOVER_NOTE_CHARS)?;
    redact_unchanged(redactor, draft.actor)?;
    redact_unchanged(redactor, kind.as_str())?;
    for token in [
        draft.source_provider,
        draft.source_model,
        draft.target_provider,
        draft.target_model,
        draft.source_session,
        draft.target_session,
    ] {
        redact_unchanged(redactor, token)?;
    }
    for entry in &snapshot.entries {
        redact_unchanged(redactor, &entry.kind)?;
        redact_unchanged(redactor, &entry.content)?;
    }
    for note in &snapshot.loss_notes {
        redact_unchanged(redactor, note)?;
    }
    let note = redact_text(redactor, draft.note)?;
    if note.chars().count() > MAX_HANDOVER_NOTE_CHARS {
        return Err(StorageError::Handover("handover_note"));
    }
    Ok((kind, note))
}

/// Writes the validated handover transition inside the caller's immediate
/// transaction: closes the open attempt, opens the next `handover` attempt
/// with reference-only settings, queues the task, records the handover and
/// appends events. Shared by `handover_task` and the atomic failover
/// application.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_handover_tx(
    tx: &rusqlite::Transaction<'_>,
    task: &Task,
    draft: &HandoverDraft<'_>,
    kind: HandoverKind,
    note: String,
    now: i64,
    redactor: &dyn PayloadRedactor,
) -> Result<HandoverOutcome, StorageError> {
    let handover_seq: i64 = tx.query_row(
        "SELECT COALESCE(MAX(handover_seq), 0) + 1 FROM task_handovers
         WHERE project_id = ?1 AND task_id = ?2",
        params![draft.project_id, draft.task_id],
        |row| row.get(0),
    )?;
    let handover_seq_u32 = u32::try_from(handover_seq)
        .map_err(|_| StorageError::InvalidStoredValue("handover_seq".into()))?;
    let new_attempt = task.attempt + 1;
    let new_version = task.version + 1;
    tx.execute(
        "UPDATE task_attempts SET ended_at = ?1
         WHERE project_id = ?2 AND task_id = ?3 AND ended_at IS NULL",
        params![now, draft.project_id, draft.task_id],
    )?;
    let references = json!({
        "handover_seq": handover_seq,
        "checkpoint_version": draft.checkpoint_version,
        "context_version": draft.context_version,
    });
    let settings_json = serde_json::to_string(&references)?;
    tx.execute(
        "INSERT INTO task_attempts
            (attempt_id, project_id, task_id, attempt_number, mode,
             settings_json, created_at, ended_at, handover_seq)
         VALUES (?1, ?2, ?3, ?4, 'handover', ?5, ?6, NULL, ?7)",
        params![
            attempt_key(draft.task_id, new_attempt),
            draft.project_id,
            draft.task_id,
            i64::from(new_attempt),
            settings_json,
            now,
            handover_seq
        ],
    )?;
    tx.execute(
        "UPDATE tasks
         SET status = 'queued', wait_reason = NULL, next_eligible_at = NULL,
             resume_policy = 'auto', attempt = ?1, version = ?2, updated_at = ?3
         WHERE task_id = ?4",
        params![
            i64::from(new_attempt),
            i64::from(new_version),
            now,
            draft.task_id
        ],
    )?;
    tx.execute(
        "INSERT INTO task_handovers
            (project_id, task_id, handover_seq, kind, source_provider, source_model,
             target_provider, target_model, source_session, target_session, note,
             checkpoint_version, context_version, actor, recorded_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            draft.project_id,
            draft.task_id,
            handover_seq,
            kind.as_str(),
            draft.source_provider,
            draft.source_model,
            draft.target_provider,
            draft.target_model,
            draft.source_session,
            draft.target_session,
            note,
            i64::from(draft.checkpoint_version),
            i64::from(draft.context_version),
            draft.actor,
            now
        ],
    )?;
    insert_event_tx(
        tx,
        draft.project_id,
        draft.task_id,
        EventType::TaskHandoverRecorded,
        json!({
            "handover_seq": handover_seq,
            "kind": kind.as_str(),
            "source_provider": draft.source_provider,
            "source_model": draft.source_model,
            "target_provider": draft.target_provider,
            "target_model": draft.target_model,
            "source_session": draft.source_session,
            "target_session": draft.target_session,
            "checkpoint_version": draft.checkpoint_version,
            "context_version": draft.context_version,
            "actor": draft.actor,
            "note": note,
            "attempt": new_attempt
        }),
        new_version,
        now,
        redactor,
    )?;
    insert_event_tx(
        tx,
        draft.project_id,
        draft.task_id,
        EventType::TaskStatusChanged,
        json!({
            "from": task.status.as_str(),
            "to": "queued",
            "reason": "handover_scheduled",
            "attempt": new_attempt,
            "handover_seq": handover_seq
        }),
        new_version,
        now,
        redactor,
    )?;
    crate::eta::recompute_eta_tx(tx, draft.project_id, draft.task_id, redactor, now)?;
    let handover = TaskHandover {
        project_id: draft.project_id.to_string(),
        task_id: draft.task_id.to_string(),
        handover_seq: handover_seq_u32,
        kind,
        source_provider: draft.source_provider.to_string(),
        source_model: draft.source_model.to_string(),
        target_provider: draft.target_provider.to_string(),
        target_model: draft.target_model.to_string(),
        source_session: draft.source_session.to_string(),
        target_session: draft.target_session.to_string(),
        note,
        checkpoint_version: draft.checkpoint_version,
        context_version: draft.context_version,
        actor: draft.actor.to_string(),
        recorded_at: now,
    };
    let updated = Task {
        status: TaskStatus::Queued,
        version: new_version,
        wait_reason: None,
        next_eligible_at: None,
        resume_policy: synapbench_core::task::ResumePolicy::Auto,
        attempt: new_attempt,
        updated_at: now,
        ..task.clone()
    };
    let attempt = crate::orchestrator::TaskAttempt {
        attempt_id: attempt_key(draft.task_id, new_attempt),
        project_id: draft.project_id.to_string(),
        task_id: draft.task_id.to_string(),
        attempt_number: new_attempt,
        mode: crate::orchestrator::AttemptMode::Handover,
        settings: references,
        created_at: now,
        ended_at: None,
        handover_seq: Some(handover_seq_u32),
    };
    Ok(HandoverOutcome {
        handover,
        task: updated,
        attempt,
    })
}
