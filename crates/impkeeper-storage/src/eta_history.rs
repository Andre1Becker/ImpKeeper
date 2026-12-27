//! Historical ETA samples (Round 18 Q252, ADR 0184): active work time of
//! verified completed tasks, derived from recorded status events. Read-only; an
//! unreliable timeline yields no sample and no estimate, never a guess.

use std::str::FromStr;

use impkeeper_core::event::EventType;
use impkeeper_core::task::TaskStatus;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::error::StorageError;
use crate::orchestrator::table_exists;
use crate::task_telemetry::parse_status_payload;

/// Minimum comparable samples before a historical ETA exists (Q252).
pub const MIN_ETA_HISTORY_SAMPLES: usize = 5;
/// Most recent completed tasks of a group examined per recomputation.
pub const MAX_ETA_HISTORY_SAMPLES: usize = 50;

/// Observed durations (nearest rank), so no statistic is an invented value.
pub(crate) struct HistoryStats {
    pub lower_quartile: i64,
    pub median: i64,
    pub upper_quartile: i64,
    pub sample_size: u32,
}

/// Active work of the latest retry or restart segment of one task.
pub(crate) struct ActiveWork {
    pub seconds: i64,
    /// The segment is a whole, verified completed attempt.
    completed_sample: bool,
}

fn is_active(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Planning | TaskStatus::Running | TaskStatus::Verifying
    )
}

/// Returns `None` when the recorded timeline cannot tell the active time:
/// missing creation event, broken status chain, decreasing timestamps, a
/// reclaimed stale lease or a reconciliation (both hide dead time).
pub(crate) fn active_work(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    now: i64,
) -> Result<Option<ActiveWork>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT type, payload_json, created_at FROM events
         WHERE project_id = ?1 AND task_id = ?2
           AND type IN ('task_created', 'task_status_changed')
         ORDER BY seq ASC",
    )?;
    let mut rows = stmt.query(params![project_id, task_id])?;
    let mut current: Option<(TaskStatus, i64)> = None;
    let mut seconds: i64 = 0;
    let mut interrupted = false;
    let mut completed = false;
    while let Some(row) = rows.next()? {
        let event_type: String = row.get(0)?;
        let payload: String = row.get(1)?;
        let at: i64 = row.get(2)?;
        if event_type == EventType::TaskCreated.as_str() {
            if current.is_some() || at < 0 {
                return Ok(None);
            }
            current = Some((TaskStatus::Queued, at));
            continue;
        }
        let Some((status, since)) = current else {
            return Ok(None);
        };
        let Ok((next, reason)) = parse_status_payload(&payload) else {
            return Ok(None);
        };
        let from = serde_json::from_str::<Value>(&payload)
            .ok()
            .and_then(|value| TaskStatus::from_str(value.get("from")?.as_str()?).ok());
        if from != Some(status) || at < since {
            return Ok(None);
        }
        if is_active(status) {
            seconds = seconds.saturating_add(at - since);
        }
        match reason.as_deref() {
            Some("stale_lease_reclaimed") => return Ok(None),
            Some("retry_scheduled" | "restart_scheduled") => {
                seconds = 0;
                interrupted = false;
            }
            // A handover splits the work over several attempts.
            Some("handover_scheduled") => interrupted = true,
            _ => {}
        }
        match next {
            TaskStatus::Reconciling => return Ok(None),
            TaskStatus::Paused | TaskStatus::Stopped => interrupted = true,
            _ => {}
        }
        completed = next == TaskStatus::Completed
            && is_active(status)
            && reason.as_deref() == Some("completed");
        current = Some((next, at));
    }
    let Some((status, since)) = current else {
        return Ok(None);
    };
    if is_active(status) {
        if now < since {
            return Ok(None);
        }
        seconds = seconds.saturating_add(now - since);
    }
    Ok(Some(ActiveWork {
        seconds,
        completed_sample: completed && !interrupted,
    }))
}

/// Statistics over the most recent completed tasks of the same project and,
/// when the task runs a workflow template, the same template. `None` below
/// [`MIN_ETA_HISTORY_SAMPLES`].
pub(crate) fn history_stats(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    now: i64,
) -> Result<Option<HistoryStats>, StorageError> {
    let has_workflows = table_exists(conn, "extension_workflow_runs")?;
    let template: Option<String> = if has_workflows {
        conn.query_row(
            "SELECT extension_id FROM extension_workflow_runs
             WHERE project_id = ?1 AND task_id = ?2",
            params![project_id, task_id],
            |row| row.get(0),
        )
        .optional()?
    } else {
        None
    };
    let limit = MAX_ETA_HISTORY_SAMPLES as i64;
    let candidates: Vec<String> = match &template {
        Some(extension_id) => conn
            .prepare(
                "SELECT t.task_id FROM tasks t
                 JOIN extension_workflow_runs r
                   ON r.project_id = t.project_id AND r.task_id = t.task_id
                 WHERE t.project_id = ?1 AND t.status = 'completed' AND r.extension_id = ?2
                 ORDER BY t.updated_at DESC, t.task_id DESC LIMIT ?3",
            )?
            .query_map(params![project_id, extension_id, limit], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?,
        None => conn
            .prepare(
                "SELECT task_id FROM tasks
                 WHERE project_id = ?1 AND status = 'completed'
                 ORDER BY updated_at DESC, task_id DESC LIMIT ?2",
            )?
            .query_map(params![project_id, limit], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?,
    };
    let mut durations = Vec::new();
    for candidate in candidates {
        if let Some(work) = active_work(conn, project_id, &candidate, now)?
            && work.completed_sample
        {
            durations.push(work.seconds);
        }
    }
    let count = durations.len();
    if count < MIN_ETA_HISTORY_SAMPLES {
        return Ok(None);
    }
    durations.sort_unstable();
    let rank = |quarter: usize| durations[(count * quarter).div_ceil(4) - 1];
    Ok(Some(HistoryStats {
        lower_quartile: rank(1),
        median: rank(2),
        upper_quartile: rank(3),
        sample_size: count as u32,
    }))
}
