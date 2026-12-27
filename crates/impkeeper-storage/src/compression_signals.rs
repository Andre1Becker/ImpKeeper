//! WP07 compression-compatibility signals (Round 26 Q312/Q313, ADR 0181).
//!
//! A typed report that a model could not use a compressed result suppresses
//! compression for that project, model and action until an owner clears it.
//! A report refused by a bound leaves a saturation marker that suppresses all
//! compression for the task or project until an owner clears it.
//! A signal is evidence only: no call here changes a task, event, approval,
//! grant, budget or local-only and protected-context rule, or calls a model,
//! provider, worker or network.

use impkeeper_context::{
    FilterCategory, FilteredText, MAX_FILTER_BYTES, MIN_FILTER_BYTES, apply_filter,
};
use impkeeper_core::clock::Clock;
use impkeeper_core::quota::MAX_QUOTA_TOKEN_CHARS;
use impkeeper_core::redaction::PayloadRedactor;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::context_engine::{context_error_label, validate_context_identity};
use crate::db::{Database, load_task};
use crate::error::StorageError;
use crate::orchestrator::table_exists;
use crate::quota::validate_token;

pub const COMPRESSION_SIGNAL_SCHEMA_REASON: &str = "context_compression_signal_schema";
/// Active signals one task may hold.
pub const MAX_COMPRESSION_SIGNALS_PER_TASK: u32 = 8;
/// Active signals one project may hold; also bounds the inspector listing.
pub const MAX_ACTIVE_COMPRESSION_SIGNALS: u32 = 64;

const COLUMNS: [&str; 9] = [
    "project_id",
    "signal_seq",
    "task_id",
    "model",
    "action",
    "actor",
    "created_at",
    "cleared_at",
    "cleared_by",
];
const SELECT: &str = "SELECT project_id, signal_seq, task_id, model, action, actor, created_at,
        cleared_at, cleared_by
     FROM context_compression_signals";

const SATURATION_COLUMNS: [&str; 10] = [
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
];
const SATURATION_SELECT: &str = "SELECT project_id, marker_seq, scope, task_id, model, action,
        actor, created_at, cleared_at, cleared_by
     FROM context_compression_saturations";
/// Active markers that apply to one task: its own and the project's.
const APPLIES: &str = "project_id = ?1 AND cleared_at IS NULL
     AND (scope = 'project' OR task_id = ?2)";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaturationScope {
    Task,
    Project,
}

impl SaturationScope {
    fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Project => "project",
        }
    }
}

/// The first report a bound refused; while active, nothing is compressed for
/// its task (`task` scope) or project (`project` scope).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompressionSaturation {
    pub project_id: String,
    pub marker_seq: u32,
    pub scope: SaturationScope,
    pub task_id: String,
    pub model: String,
    pub action: String,
    pub actor: String,
    pub created_at: i64,
    pub cleared_at: Option<i64>,
    pub cleared_by: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct CompressionSignalDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub model: &'a str,
    pub action: &'a str,
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompressionSignal {
    pub project_id: String,
    pub signal_seq: u32,
    pub task_id: String,
    pub model: String,
    pub action: String,
    pub actor: String,
    pub created_at: i64,
    pub cleared_at: Option<i64>,
    pub cleared_by: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct ActionOutputDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub model: &'a str,
    pub action: &'a str,
    pub category: FilterCategory,
    pub content: &'a str,
    pub max_bytes: usize,
}

/// What the host may deliver to the model for one action output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionOutput {
    Compressed {
        filtered: FilteredText,
    },
    /// An active signal or saturation marker applies: the content is returned
    /// unchanged.
    Uncompressed {
        content: String,
    },
    /// Compression is suppressed and the content exceeds the bound: rotate,
    /// change model, restructure or ask (Q76). Never compress instead.
    DoesNotFit {
        byte_len: usize,
        max_bytes: usize,
    },
}

pub(crate) fn require_compression_signal_schema(conn: &Connection) -> Result<(), StorageError> {
    let fail = || StorageError::Context(COMPRESSION_SIGNAL_SCHEMA_REASON);
    for (table, expected) in [
        ("context_compression_signals", &COLUMNS[..]),
        ("context_compression_saturations", &SATURATION_COLUMNS[..]),
    ] {
        if !table_exists(conn, table)? {
            return Err(fail());
        }
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<_>, _>>()?;
        if columns != expected {
            return Err(fail());
        }
    }
    Ok(())
}

pub(crate) fn validate_signal_token(value: &str) -> Result<(), StorageError> {
    validate_token("context_identity", value, MAX_QUOTA_TOKEN_CHARS)
        .map_err(|_| StorageError::Context("context_identity"))
}

fn require_unredacted(redactor: &dyn PayloadRedactor, values: &[&str]) -> Result<(), StorageError> {
    let fail = || StorageError::Context("context_compression_signal_redaction");
    let payload = json!(values);
    if redactor.redact(&payload).map_err(|_| fail())? != payload {
        return Err(fail());
    }
    Ok(())
}

fn read_signal(row: &Row<'_>) -> rusqlite::Result<CompressionSignal> {
    Ok(CompressionSignal {
        project_id: row.get(0)?,
        signal_seq: row.get(1)?,
        task_id: row.get(2)?,
        model: row.get(3)?,
        action: row.get(4)?,
        actor: row.get(5)?,
        created_at: row.get(6)?,
        cleared_at: row.get(7)?,
        cleared_by: row.get(8)?,
    })
}

fn active_signal(
    conn: &Connection,
    project_id: &str,
    model: &str,
    action: &str,
) -> Result<Option<CompressionSignal>, StorageError> {
    Ok(conn
        .query_row(
            &format!(
                "{SELECT} WHERE project_id = ?1 AND model = ?2 AND action = ?3
                 AND cleared_at IS NULL"
            ),
            params![project_id, model, action],
            read_signal,
        )
        .optional()?)
}

fn read_saturation(row: &Row<'_>) -> rusqlite::Result<CompressionSaturation> {
    Ok(CompressionSaturation {
        project_id: row.get(0)?,
        marker_seq: row.get(1)?,
        // The column CHECK admits only these two values.
        scope: if row.get::<_, String>(2)? == "task" {
            SaturationScope::Task
        } else {
            SaturationScope::Project
        },
        task_id: row.get(3)?,
        model: row.get(4)?,
        action: row.get(5)?,
        actor: row.get(6)?,
        created_at: row.get(7)?,
        cleared_at: row.get(8)?,
        cleared_by: row.get(9)?,
    })
}

/// The project marker and this task's marker, when active.
pub(crate) fn list_active_saturations(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Vec<CompressionSaturation>, StorageError> {
    let mut stmt = conn.prepare(&format!(
        "{SATURATION_SELECT} WHERE {APPLIES} ORDER BY marker_seq ASC"
    ))?;
    let rows = stmt.query_map(params![project_id, task_id], read_saturation)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Whether an active signal or saturation marker forbids compression.
pub(crate) fn compression_suppressed(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    model: &str,
    action: &str,
) -> Result<bool, StorageError> {
    Ok(active_signal(conn, project_id, model, action)?.is_some()
        || !list_active_saturations(conn, project_id, task_id)?.is_empty())
}

/// Keeps one active marker per task and one per project.
fn mark_saturated(
    conn: &Connection,
    scope: SaturationScope,
    draft: CompressionSignalDraft<'_>,
    now: i64,
) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO context_compression_saturations
            (project_id, marker_seq, scope, task_id, model, action, actor, created_at)
         SELECT ?1, COALESCE(MAX(marker_seq), 0) + 1, ?2, ?3, ?4, ?5, ?6, ?7
         FROM context_compression_saturations WHERE project_id = ?1
         ON CONFLICT DO NOTHING",
        params![
            draft.project_id,
            scope.as_str(),
            draft.task_id,
            draft.model,
            draft.action,
            draft.actor,
            now
        ],
    )?;
    Ok(())
}

pub(crate) fn list_active_signals(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<CompressionSignal>, StorageError> {
    let mut stmt = conn.prepare(&format!(
        "{SELECT} WHERE project_id = ?1 AND cleared_at IS NULL ORDER BY signal_seq ASC LIMIT ?2"
    ))?;
    let rows = stmt.query_map(
        params![project_id, MAX_ACTIVE_COMPRESSION_SIGNALS],
        read_signal,
    )?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

impl Database {
    /// Records one typed incompatibility report. Repeating an active signal
    /// returns the stored record. A report over the per-task or per-project
    /// bound stores a saturation marker for that scope and then refuses with
    /// `context_compression_signal_limit`.
    pub fn report_compression_incompatibility(
        &mut self,
        draft: CompressionSignalDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CompressionSignal, StorageError> {
        require_compression_signal_schema(&self.conn)?;
        validate_context_identity(draft.project_id, draft.task_id)?;
        for value in [draft.model, draft.action, draft.actor] {
            validate_signal_token(value)?;
        }
        require_unredacted(
            redactor,
            &[
                draft.project_id,
                draft.task_id,
                draft.model,
                draft.action,
                draft.actor,
            ],
        )?;
        load_task(&self.conn, draft.project_id, draft.task_id)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(existing) = active_signal(&tx, draft.project_id, draft.model, draft.action)? {
            return Ok(existing);
        }
        let (for_task, active, next_seq): (u32, u32, u32) = tx.query_row(
            "SELECT COALESCE(SUM(task_id = ?2 AND cleared_at IS NULL), 0),
                    COALESCE(SUM(cleared_at IS NULL), 0),
                    COALESCE(MAX(signal_seq), 0) + 1
             FROM context_compression_signals WHERE project_id = ?1",
            params![draft.project_id, draft.task_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let task_full = for_task >= MAX_COMPRESSION_SIGNALS_PER_TASK;
        let project_full = active >= MAX_ACTIVE_COMPRESSION_SIGNALS;
        if task_full || project_full {
            if task_full {
                mark_saturated(&tx, SaturationScope::Task, draft, now)?;
            }
            if project_full {
                mark_saturated(&tx, SaturationScope::Project, draft, now)?;
            }
            tx.commit()?;
            return Err(StorageError::Context("context_compression_signal_limit"));
        }
        tx.execute(
            "INSERT INTO context_compression_signals
                (project_id, signal_seq, task_id, model, action, actor, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                draft.project_id,
                next_seq,
                draft.task_id,
                draft.model,
                draft.action,
                draft.actor,
                now
            ],
        )?;
        tx.commit()?;
        Ok(CompressionSignal {
            project_id: draft.project_id.to_string(),
            signal_seq: next_seq,
            task_id: draft.task_id.to_string(),
            model: draft.model.to_string(),
            action: draft.action.to_string(),
            actor: draft.actor.to_string(),
            created_at: now,
            cleared_at: None,
            cleared_by: None,
        })
    }

    /// Explicit owner call that ends a suppression; the record is kept. The
    /// trusted host is responsible for `actor` being the owner.
    pub fn clear_compression_signal(
        &mut self,
        project_id: &str,
        model: &str,
        action: &str,
        actor: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CompressionSignal, StorageError> {
        require_compression_signal_schema(&self.conn)?;
        for value in [project_id, model, action, actor] {
            validate_signal_token(value)?;
        }
        require_unredacted(redactor, &[project_id, model, action, actor])?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut signal = active_signal(&tx, project_id, model, action)?
            .ok_or(StorageError::Context("context_compression_signal_missing"))?;
        tx.execute(
            "UPDATE context_compression_signals SET cleared_at = ?3, cleared_by = ?4
             WHERE project_id = ?1 AND signal_seq = ?2",
            params![project_id, signal.signal_seq, now, actor],
        )?;
        tx.commit()?;
        signal.cleared_at = Some(now);
        signal.cleared_by = Some(actor.to_string());
        Ok(signal)
    }

    /// Explicit owner call that ends a saturation marker: the task's marker
    /// with `Some(task_id)`, the project's with `None`. The record is kept.
    pub fn clear_compression_saturation(
        &mut self,
        project_id: &str,
        task_id: Option<&str>,
        actor: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CompressionSaturation, StorageError> {
        require_compression_signal_schema(&self.conn)?;
        let mut values = vec![project_id, actor];
        values.extend(task_id);
        for value in &values {
            validate_signal_token(value)?;
        }
        require_unredacted(redactor, &values)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut marker = tx
            .query_row(
                &format!(
                    "{SATURATION_SELECT} WHERE project_id = ?1 AND cleared_at IS NULL
                     AND scope = ?2 AND (?3 IS NULL OR task_id = ?3)"
                ),
                params![
                    project_id,
                    task_id
                        .map_or(SaturationScope::Project, |_| SaturationScope::Task)
                        .as_str(),
                    task_id
                ],
                read_saturation,
            )
            .optional()?
            .ok_or(StorageError::Context("context_compression_signal_missing"))?;
        tx.execute(
            "UPDATE context_compression_saturations SET cleared_at = ?3, cleared_by = ?4
             WHERE project_id = ?1 AND marker_seq = ?2",
            params![project_id, marker.marker_seq, now, actor],
        )?;
        tx.commit()?;
        marker.cleared_at = Some(now);
        marker.cleared_by = Some(actor.to_string());
        Ok(marker)
    }

    /// Active signals of one project in ascending sequence order.
    pub fn active_compression_signals(
        &self,
        project_id: &str,
    ) -> Result<Vec<CompressionSignal>, StorageError> {
        require_compression_signal_schema(&self.conn)?;
        validate_signal_token(project_id)?;
        list_active_signals(&self.conn, project_id)
    }

    /// Deterministic filtering of one action output, honouring active signals
    /// and saturation markers.
    pub fn compress_action_output(
        &self,
        draft: ActionOutputDraft<'_>,
    ) -> Result<ActionOutput, StorageError> {
        require_compression_signal_schema(&self.conn)?;
        validate_context_identity(draft.project_id, draft.task_id)?;
        validate_signal_token(draft.model)?;
        validate_signal_token(draft.action)?;
        load_task(&self.conn, draft.project_id, draft.task_id)?;
        if !compression_suppressed(
            &self.conn,
            draft.project_id,
            draft.task_id,
            draft.model,
            draft.action,
        )? {
            let filtered = apply_filter(draft.category, draft.content, draft.max_bytes)
                .map_err(context_error_label)?;
            return Ok(ActionOutput::Compressed { filtered });
        }
        if !(MIN_FILTER_BYTES..=MAX_FILTER_BYTES).contains(&draft.max_bytes) {
            return Err(StorageError::Context("context_filter_bounds"));
        }
        if draft.content.len() > draft.max_bytes {
            return Ok(ActionOutput::DoesNotFit {
                byte_len: draft.content.len(),
                max_bytes: draft.max_bytes,
            });
        }
        Ok(ActionOutput::Uncompressed {
            content: draft.content.to_string(),
        })
    }
}
