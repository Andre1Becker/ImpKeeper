//! Checkpoint fork (Q275, ADR 0179): fork a task from a recorded checkpoint
//! and keep journalled effects from being executed twice within the fork
//! family.

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Serialize;
use serde_json::{Value, json};

use crate::db::{Database, create_task_tx, load_task, save_checkpoint_tx};
use crate::error::StorageError;

#[derive(Debug, Clone, Copy)]
pub struct ForkRequest<'a> {
    pub project_id: &'a str,
    pub origin_task_id: &'a str,
    pub checkpoint_version: u32,
    pub new_task_id: &'a str,
    /// Host-supplied relative reference of the fork's own worktree.
    pub worktree_ref: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskFork {
    pub task_id: String,
    pub project_id: String,
    pub origin_task_id: String,
    pub root_task_id: String,
    pub checkpoint_version: u32,
    pub worktree_ref: String,
    pub created_at: i64,
}

fn schema_present(conn: &Connection) -> Result<bool, StorageError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'task_forks'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

pub(crate) fn load_fork(
    conn: &Connection,
    task_id: &str,
) -> Result<Option<TaskFork>, StorageError> {
    Ok(conn
        .query_row(
            "SELECT task_id, project_id, origin_task_id, root_task_id,
                    checkpoint_version, worktree_ref, created_at
             FROM task_forks WHERE task_id = ?1",
            params![task_id],
            |row| {
                Ok(TaskFork {
                    task_id: row.get(0)?,
                    project_id: row.get(1)?,
                    origin_task_id: row.get(2)?,
                    root_task_id: row.get(3)?,
                    checkpoint_version: row.get(4)?,
                    worktree_ref: row.get(5)?,
                    created_at: row.get(6)?,
                })
            },
        )
        .optional()?)
}

struct FamilyEffect {
    task_id: String,
    state: String,
    payload: Value,
    receipt: Option<Value>,
}

/// Journal rows of the whole fork family of `task_id`, including its own.
/// Empty for a task that was never forked or forked from.
fn family_effects(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Vec<FamilyEffect>, StorageError> {
    let root = match load_fork(conn, task_id)? {
        Some(fork) if fork.project_id == project_id => fork.root_task_id,
        _ => task_id.to_string(),
    };
    let mut stmt = conn.prepare(
        "SELECT task_id, state, payload_json, receipt_json FROM journal
         WHERE project_id = ?1 AND task_id IN (
             SELECT ?2 UNION SELECT task_id FROM task_forks
             WHERE project_id = ?1 AND root_task_id = ?2)
         ORDER BY idem_key",
    )?;
    let rows = stmt.query_map(params![project_id, root], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
        ))
    })?;
    let mut effects = Vec::new();
    for row in rows {
        let (task_id, state, payload, receipt) = row?;
        effects.push(FamilyEffect {
            task_id,
            state,
            payload: serde_json::from_str(&payload)?,
            receipt: receipt
                .map(|receipt| serde_json::from_str(&receipt))
                .transpose()?,
        });
    }
    Ok(effects)
}

fn in_family(conn: &Connection, project_id: &str, task_id: &str) -> Result<bool, StorageError> {
    Ok(schema_present(conn)?
        && conn
            .query_row(
                "SELECT 1 FROM task_forks
                 WHERE project_id = ?1 AND (task_id = ?2 OR root_task_id = ?2) LIMIT 1",
                params![project_id, task_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
}

/// Whether two journal payloads describe the same effect. Conflict promotion
/// payloads carry task-local fields, so their identity is the write itself.
fn same_effect(left: &Value, right: &Value) -> bool {
    if left["kind"] == "conflict_promotion" && right["kind"] == "conflict_promotion" {
        left["write_target"] == right["write_target"]
            && left["base_revision"] == right["base_revision"]
    } else {
        left == right
    }
}

/// Refuses preparing or dispatching an effect that another member of the fork
/// family already dispatched.
pub(crate) fn require_effect_not_executed(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    payload: &Value,
) -> Result<(), StorageError> {
    if !in_family(conn, project_id, task_id)? {
        return Ok(());
    }
    let executed = family_effects(conn, project_id, task_id)?
        .iter()
        .any(|effect| {
            effect.task_id != task_id
                && same_effect(&effect.payload, payload)
                && !matches!(effect.state.as_str(), "prepared" | "rejected")
        });
    if executed {
        return Err(StorageError::Fork("fork_effect_already_executed"));
    }
    Ok(())
}

fn valid_identifier(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}

fn valid_worktree_ref(value: &str) -> bool {
    value.len() <= 256
        && value
            .split('/')
            .all(|part| valid_identifier(part) && part != "." && part != "..")
}

fn require_no_uncertain_effect(
    tx: &Transaction<'_>,
    project_id: &str,
    task_id: &str,
) -> Result<(), StorageError> {
    if family_effects(tx, project_id, task_id)?
        .iter()
        .any(|effect| matches!(effect.state.as_str(), "dispatched" | "uncertain"))
    {
        return Err(StorageError::Fork("fork_effect_uncertain"));
    }
    Ok(())
}

impl Database {
    /// Forks a queued task from a recorded checkpoint in one immediate
    /// transaction. Repeating an identical request returns the existing fork.
    /// Approvals, grants and leases are never copied.
    pub fn fork_task(
        &mut self,
        request: &ForkRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<TaskFork, StorageError> {
        let ForkRequest {
            project_id,
            origin_task_id,
            checkpoint_version,
            new_task_id,
            worktree_ref,
        } = *request;
        if !valid_identifier(new_task_id) {
            return Err(StorageError::InvalidInput("task_id".to_string()));
        }
        if !valid_worktree_ref(worktree_ref) {
            return Err(StorageError::InvalidInput("worktree_ref".to_string()));
        }
        let reference = json!({"worktree_ref": worktree_ref});
        if redactor.redact(&reference)? != reference {
            return Err(StorageError::InvalidInput("worktree_ref".to_string()));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !schema_present(&tx)? {
            return Err(StorageError::InvalidInput("task_fork_schema".to_string()));
        }
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        crate::emergency_stop::require_task_emergency_clear(&tx, project_id, origin_task_id)?;
        load_task(&tx, project_id, origin_task_id)?;
        if let Some(fork) = load_fork(&tx, new_task_id)?
            && fork.project_id == project_id
            && fork.origin_task_id == origin_task_id
            && fork.checkpoint_version == checkpoint_version
            && fork.worktree_ref == worktree_ref
        {
            return Ok(fork);
        }
        // A fork must not leave an unresolved write or result conflict behind.
        if crate::conflicts::open_conflict_exists(&tx, project_id, origin_task_id)? {
            return Err(StorageError::Fork("fork_conflict_open"));
        }
        let checkpoint: Option<(i64, String)> = tx
            .query_row(
                "SELECT step, state_json FROM checkpoint_history
                 WHERE project_id = ?1 AND task_id = ?2 AND version = ?3",
                params![project_id, origin_task_id, checkpoint_version],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (step, state) = checkpoint.ok_or(StorageError::Fork("fork_checkpoint_unknown"))?;
        require_no_uncertain_effect(&tx, project_id, origin_task_id)?;
        let taken: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM task_forks WHERE project_id = ?1 AND worktree_ref = ?2",
                params![project_id, worktree_ref],
                |row| row.get(0),
            )
            .optional()?;
        let root = load_fork(&tx, origin_task_id)?
            .map_or_else(|| origin_task_id.to_string(), |fork| fork.root_task_id);
        let now = clock.now_unix_seconds();
        // Refuses an existing task id before the worktree check can mask it.
        create_task_tx(&tx, project_id, new_task_id, now, redactor)?;
        if taken.is_some() {
            return Err(StorageError::Fork("fork_worktree_in_use"));
        }
        tx.execute(
            "INSERT INTO task_forks
                (task_id, project_id, origin_task_id, root_task_id,
                 checkpoint_version, worktree_ref, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                new_task_id,
                project_id,
                origin_task_id,
                root,
                checkpoint_version,
                worktree_ref,
                now
            ],
        )?;
        let mut state: Value = serde_json::from_str(&state)?;
        if let Value::Object(map) = &mut state {
            map.remove("agent_estimate");
            if let Some(pending) = map.get_mut("pending_approvals") {
                *pending = json!([]);
            }
        }
        let task = load_task(&tx, project_id, new_task_id)?;
        save_checkpoint_tx(
            &tx,
            project_id,
            new_task_id,
            &task,
            step,
            &state,
            clock,
            redactor,
        )?;
        let fork = load_fork(&tx, new_task_id)?.ok_or(StorageError::Fork("fork_missing"))?;
        tx.commit()?;
        Ok(fork)
    }

    /// The fork link of a task, scoped to its project.
    pub fn task_fork(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Option<TaskFork>, StorageError> {
        if !schema_present(&self.conn)? {
            return Ok(None);
        }
        Ok(load_fork(&self.conn, task_id)?.filter(|fork| fork.project_id == project_id))
    }

    /// Receipt of a confirmed effect with exactly this payload that another
    /// member of the task's fork family executed.
    pub fn fork_family_receipt(
        &self,
        project_id: &str,
        task_id: &str,
        payload: &Value,
    ) -> Result<Option<Value>, StorageError> {
        if !in_family(&self.conn, project_id, task_id)? {
            return Ok(None);
        }
        Ok(family_effects(&self.conn, project_id, task_id)?
            .into_iter()
            .filter(|effect| {
                effect.task_id != task_id
                    && effect.payload == *payload
                    && matches!(effect.state.as_str(), "confirmed" | "reconciled")
            })
            .find_map(|effect| effect.receipt))
    }
}
