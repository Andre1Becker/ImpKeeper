use std::str::FromStr;

use impkeeper_core::clock::Clock;
use impkeeper_core::event::EventType;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::db::{Database, Task, attempt_key, insert_event_tx, load_task, save_checkpoint_tx};
use crate::error::StorageError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteerUpdate {
    pub from_step: i64,
    pub invalidated_steps: Vec<i64>,
    pub invalidated_approvals: Vec<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteeringRecord {
    pub project_id: String,
    pub task_id: String,
    pub version: u32,
    pub from_step: i64,
    pub invalidated_steps: Vec<i64>,
    pub invalidated_approvals: Vec<String>,
    pub note: Option<String>,
    pub created_at: i64,
}

/// Durable execution lease for one active task. Leases are fenced by a
/// monotonically increasing epoch stored on the task row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskLease {
    pub task_id: String,
    pub project_id: String,
    pub owner: String,
    pub lease_epoch: u32,
    pub acquired_at: i64,
    pub expires_at: i64,
    pub heartbeat_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptMode {
    Initial,
    Retry,
    Restart,
    Handover,
}

impl AttemptMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Initial => "initial",
            Self::Retry => "retry",
            Self::Restart => "restart",
            Self::Handover => "handover",
        }
    }
}

impl std::fmt::Display for AttemptMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("unknown attempt mode: {0}")]
pub struct UnknownAttemptMode(pub String);

impl FromStr for AttemptMode {
    type Err = UnknownAttemptMode;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "initial" => Ok(Self::Initial),
            "retry" => Ok(Self::Retry),
            "restart" => Ok(Self::Restart),
            "handover" => Ok(Self::Handover),
            other => Err(UnknownAttemptMode(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskAttempt {
    pub attempt_id: String,
    pub project_id: String,
    pub task_id: String,
    pub attempt_number: u32,
    pub mode: AttemptMode,
    pub settings: Value,
    pub created_at: i64,
    pub ended_at: Option<i64>,
    pub handover_seq: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClaimedTask {
    pub task: Task,
    pub lease: TaskLease,
    pub attempt: TaskAttempt,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointVersion {
    pub project_id: String,
    pub task_id: String,
    pub version: u32,
    pub step: i64,
    pub state: Value,
    pub event_seq: i64,
    pub created_at: i64,
}

/// Fencing proof presented by a worker that holds the current lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeaseProof<'a> {
    pub owner: &'a str,
    pub lease_epoch: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishOutcome<'a> {
    Completed,
    Failed { reason: &'a str },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitRequest<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_version: u32,
    pub reason: WaitReason,
    pub resume_policy: ResumePolicy,
    pub next_eligible_at: Option<i64>,
}

pub(crate) fn validate_owner(owner: &str) -> Result<(), StorageError> {
    validate_token("owner", owner)
}

pub(crate) fn validate_token(label: &str, value: &str) -> Result<(), StorageError> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
    {
        return Err(StorageError::InvalidInput(label.to_string()));
    }
    Ok(())
}

pub(crate) fn validate_label(label: &str, value: &str) -> Result<(), StorageError> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        return Err(StorageError::InvalidInput(label.to_string()));
    }
    Ok(())
}

fn check_version(task: &Task, expected_version: u32) -> Result<(), StorageError> {
    if task.version != expected_version {
        return Err(StorageError::VersionConflict {
            task_id: task.task_id.clone(),
            expected: expected_version,
            found: task.version,
        });
    }
    Ok(())
}

fn invalid_transition(task: &Task, to: &str) -> StorageError {
    StorageError::InvalidTaskTransition {
        task_id: task.task_id.clone(),
        from: task.status.as_str().to_string(),
        to: to.to_string(),
    }
}

/// Releases the lease and records the `paused` transition of an already
/// checked task.
fn commit_pause(
    tx: rusqlite::Transaction<'_>,
    task: Task,
    now: i64,
    redactor: &dyn PayloadRedactor,
) -> Result<Task, StorageError> {
    let new_version = task.version + 1;
    tx.execute(
        "DELETE FROM task_leases WHERE task_id = ?1",
        params![task.task_id],
    )?;
    tx.execute(
        "UPDATE tasks
         SET status = 'paused', wait_reason = NULL,
             version = ?1, updated_at = ?2
         WHERE task_id = ?3",
        params![i64::from(new_version), now, task.task_id],
    )?;
    insert_event_tx(
        &tx,
        &task.project_id,
        &task.task_id,
        EventType::TaskStatusChanged,
        json!({"from": task.status.as_str(), "to": "paused", "reason": "paused"}),
        new_version,
        now,
        redactor,
    )?;
    crate::eta::recompute_eta_tx(&tx, &task.project_id, &task.task_id, redactor, now)?;
    tx.commit()?;
    Ok(Task {
        status: TaskStatus::Paused,
        version: new_version,
        wait_reason: None,
        updated_at: now,
        ..task
    })
}

fn pausable(task: &Task) -> bool {
    matches!(
        task.status,
        TaskStatus::Queued
            | TaskStatus::Planning
            | TaskStatus::Running
            | TaskStatus::Waiting
            | TaskStatus::WaitingForApproval
            | TaskStatus::WaitingForQuota
            | TaskStatus::Retrying
            | TaskStatus::Verifying
    )
}

fn stoppable(task: &Task) -> bool {
    !task.status.is_terminal()
        && !matches!(
            task.status,
            TaskStatus::Draft | TaskStatus::Reconciling | TaskStatus::Blocked | TaskStatus::Stopped
        )
}

pub(crate) fn load_lease_tx(
    conn: &rusqlite::Connection,
    task_id: &str,
) -> Result<Option<TaskLease>, StorageError> {
    conn.query_row(
        "SELECT task_id, project_id, owner, lease_epoch, acquired_at, expires_at, heartbeat_at
         FROM task_leases WHERE task_id = ?1",
        params![task_id],
        |row| {
            Ok(TaskLease {
                task_id: row.get(0)?,
                project_id: row.get(1)?,
                owner: row.get(2)?,
                lease_epoch: row.get::<_, i64>(3)? as u32,
                acquired_at: row.get(4)?,
                expires_at: row.get(5)?,
                heartbeat_at: row.get(6)?,
            })
        },
    )
    .optional()
    .map_err(StorageError::from)
}

pub(crate) fn load_attempt_tx(
    conn: &rusqlite::Connection,
    task_id: &str,
    attempt_number: u32,
) -> Result<TaskAttempt, StorageError> {
    let has_handover = column_exists(conn, "task_attempts", "handover_seq")?;
    let query = if has_handover {
        "SELECT attempt_id, project_id, task_id, attempt_number, mode,
                settings_json, created_at, ended_at, handover_seq
         FROM task_attempts WHERE task_id = ?1 AND attempt_number = ?2"
    } else {
        "SELECT attempt_id, project_id, task_id, attempt_number, mode,
                settings_json, created_at, ended_at
         FROM task_attempts WHERE task_id = ?1 AND attempt_number = ?2"
    };
    let row = conn
        .query_row(query, params![task_id, i64::from(attempt_number)], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, Option<i64>>(7)?,
                if has_handover {
                    row.get::<_, Option<i64>>(8)?
                } else {
                    None
                },
            ))
        })
        .optional()?
        .ok_or_else(|| StorageError::InvalidInput("missing_attempt".to_string()))?;
    let mode = AttemptMode::from_str(&row.4)
        .map_err(|err| StorageError::InvalidStoredValue(err.to_string()))?;
    let handover_seq = row
        .8
        .map(|value| {
            u32::try_from(value)
                .map_err(|_| StorageError::InvalidStoredValue("handover_seq".into()))
        })
        .transpose()?;
    Ok(TaskAttempt {
        attempt_id: row.0,
        project_id: row.1,
        task_id: row.2,
        attempt_number: row.3 as u32,
        mode,
        settings: serde_json::from_str(&row.5)?,
        created_at: row.6,
        ended_at: row.7,
        handover_seq,
    })
}

/// Shared claim-head selection: the guard SQL and queue order used by both
/// `claim_next_task` and the read-only `peek_claimable_task`. Returns the
/// earliest claimable task id (queued, or due retrying) of the project.
fn claimable_task_id(
    conn: &rusqlite::Connection,
    project_id: &str,
    now: i64,
) -> Result<Option<String>, StorageError> {
    let delegation_guard = if table_exists(conn, "task_delegations")? {
        let root_only = if column_exists(conn, "task_delegations", "parent_slot")? {
            "AND task_delegations.parent_slot IS NULL"
        } else {
            ""
        };
        format!(
            "AND NOT EXISTS (
             SELECT 1 FROM task_delegations
             WHERE task_delegations.project_id = tasks.project_id
               AND task_delegations.task_id = tasks.task_id
               AND task_delegations.required = 1
               AND task_delegations.state IN ('started', 'required_failed')
               {root_only}
         )"
        )
    } else {
        String::new()
    };
    let conflict_guard = if table_exists(conn, "write_conflicts")? {
        "AND NOT EXISTS (
            SELECT 1 FROM write_conflicts
            WHERE write_conflicts.project_id = tasks.project_id
              AND write_conflicts.task_id = tasks.task_id
              AND write_conflicts.state = 'open'
         )"
        .to_string()
    } else {
        String::new()
    };
    let result_guard = if table_exists(conn, "result_conflicts")? {
        "AND NOT EXISTS (
            SELECT 1 FROM result_conflicts
            WHERE result_conflicts.project_id = tasks.project_id
              AND result_conflicts.task_id = tasks.task_id
              AND result_conflicts.state = 'open'
         )"
    } else {
        ""
    };
    let emergency_guard = if table_exists(conn, "emergency_stop_state")? {
        "AND NOT EXISTS (
            SELECT 1 FROM emergency_stop_halted_tasks
            WHERE emergency_stop_halted_tasks.stop_epoch =
                    (SELECT stop_epoch FROM emergency_stop_state WHERE id = 1)
              AND emergency_stop_halted_tasks.project_id = tasks.project_id
              AND emergency_stop_halted_tasks.task_id = tasks.task_id
              AND NOT EXISTS (
                  SELECT 1 FROM emergency_stop_release_selections
                  WHERE emergency_stop_release_selections.stop_epoch =
                        emergency_stop_halted_tasks.stop_epoch
                    AND emergency_stop_release_selections.project_id = tasks.project_id
                    AND emergency_stop_release_selections.task_id = tasks.task_id
              )
        )"
        .to_string()
    } else {
        String::new()
    };
    let stagnation_guard = crate::drift::stagnation_claim_guard(conn)?;
    let query = format!(
        "SELECT task_id FROM tasks
         WHERE project_id = ?1
           AND (status = 'queued'
                OR (status = 'retrying'
                    AND (next_eligible_at IS NULL OR next_eligible_at <= ?2)))
           AND NOT EXISTS (
                SELECT 1 FROM task_leases WHERE task_leases.task_id = tasks.task_id
           )
           AND NOT EXISTS (
                SELECT 1 FROM journal
                WHERE journal.task_id = tasks.task_id AND journal.state = 'uncertain'
           )
           {delegation_guard}
           {conflict_guard}
           {result_guard}
           {emergency_guard}
           {stagnation_guard}
         ORDER BY rowid ASC LIMIT 1"
    );
    Ok(conn
        .query_row(&query, params![project_id, now], |row| row.get(0))
        .optional()?)
}

impl Database {
    // ------------------------------------------------------------------
    // Durable queue and leases
    // ------------------------------------------------------------------

    /// Read-only peek of the task `claim_next_task` would select for
    /// `project_id` at `now`: the same guard SQL, queue order and emergency
    /// stop refusal, without claiming, leasing or writing anything.
    pub fn peek_claimable_task(
        &self,
        project_id: &str,
        now: i64,
    ) -> Result<Option<Task>, StorageError> {
        validate_token("project_id", project_id)?;
        crate::emergency_stop::require_emergency_not_active(&self.conn)?;
        crate::setup::require_activated(&self.conn)?;
        let Some(task_id) = claimable_task_id(&self.conn, project_id, now)? else {
            return Ok(None);
        };
        load_task(&self.conn, project_id, &task_id).map(Some)
    }

    /// Claims the oldest eligible task of one project for `owner` with a
    /// bounded lease. Only `queued` tasks and due `retrying` tasks without an
    /// active lease are eligible; project ownership and FIFO order are
    /// enforced inside one immediate transaction.
    pub fn claim_next_task(
        &mut self,
        project_id: &str,
        owner: &str,
        lease_seconds: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Option<ClaimedTask>, StorageError> {
        self.claim_head(project_id, None, owner, lease_seconds, clock, redactor)
    }

    /// Like [`Self::claim_next_task`], but claims nothing when `task_id` is no
    /// longer `queued`: a control that moved it after the caller read it must
    /// not hand the caller the next task.
    pub fn claim_next_task_if_queued(
        &mut self,
        project_id: &str,
        task_id: &str,
        owner: &str,
        lease_seconds: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Option<ClaimedTask>, StorageError> {
        self.claim_head(
            project_id,
            Some(task_id),
            owner,
            lease_seconds,
            clock,
            redactor,
        )
    }

    fn claim_head(
        &mut self,
        project_id: &str,
        queued_task_id: Option<&str>,
        owner: &str,
        lease_seconds: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Option<ClaimedTask>, StorageError> {
        validate_token("project_id", project_id)?;
        validate_owner(owner)?;
        if lease_seconds == 0 || lease_seconds > 3600 {
            return Err(StorageError::InvalidInput("lease_seconds".to_string()));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        crate::setup::require_activated(&tx)?;
        let now = clock.now_unix_seconds();
        if let Some(requested) = queued_task_id
            && load_task(&tx, project_id, requested)?.status != TaskStatus::Queued
        {
            return Ok(None);
        }
        let Some(task_id) = claimable_task_id(&tx, project_id, now)? else {
            tx.commit()?;
            return Ok(None);
        };
        let task = load_task(&tx, project_id, &task_id)?;
        let new_epoch = task.lease_epoch + 1;
        let new_version = task.version + 1;
        let expires_at = now + i64::from(lease_seconds);
        tx.execute(
            "UPDATE tasks
             SET status = 'running', wait_reason = NULL, next_eligible_at = NULL,
                 version = ?1, lease_epoch = ?2, updated_at = ?3
             WHERE task_id = ?4",
            params![i64::from(new_version), i64::from(new_epoch), now, task_id],
        )?;
        tx.execute(
            "INSERT INTO task_leases
                (task_id, project_id, owner, lease_epoch, acquired_at, expires_at, heartbeat_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?5)",
            params![
                task_id,
                project_id,
                owner,
                i64::from(new_epoch),
                now,
                expires_at
            ],
        )?;
        insert_event_tx(
            &tx,
            project_id,
            &task_id,
            EventType::TaskStatusChanged,
            json!({
                "from": task.status.as_str(),
                "to": "running",
                "reason": "lease_acquired",
                "owner": owner,
                "lease_epoch": new_epoch,
                "attempt": task.attempt
            }),
            new_version,
            now,
            redactor,
        )?;
        let attempt = load_attempt_tx(&tx, &task_id, task.attempt)?;
        crate::eta::recompute_eta_tx(&tx, project_id, &task_id, redactor, now)?;
        tx.commit()?;
        let lease = TaskLease {
            task_id: task.task_id.clone(),
            project_id: project_id.to_string(),
            owner: owner.to_string(),
            lease_epoch: new_epoch,
            acquired_at: now,
            expires_at,
            heartbeat_at: now,
        };
        let updated = Task {
            status: TaskStatus::Running,
            version: new_version,
            wait_reason: None,
            next_eligible_at: None,
            lease_epoch: new_epoch,
            updated_at: now,
            ..task
        };
        Ok(Some(ClaimedTask {
            task: updated,
            lease,
            attempt,
        }))
    }

    /// Renews a lease only for the current owner and epoch before expiry.
    /// Heartbeats never change task state, authority or version.
    pub fn heartbeat_lease(
        &mut self,
        project_id: &str,
        task_id: &str,
        proof: LeaseProof<'_>,
        lease_seconds: u32,
        clock: &dyn Clock,
    ) -> Result<TaskLease, StorageError> {
        validate_owner(proof.owner)?;
        if lease_seconds == 0 || lease_seconds > 3600 {
            return Err(StorageError::InvalidInput("lease_seconds".to_string()));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = clock.now_unix_seconds();
        let task = load_task(&tx, project_id, task_id)?;
        if !task.status.requires_lease() {
            return Err(invalid_transition(&task, "heartbeat"));
        }
        let lease = load_lease_tx(&tx, task_id)?.ok_or_else(|| StorageError::LeaseNotFound {
            task_id: task_id.to_string(),
        })?;
        if lease.owner != proof.owner || lease.lease_epoch != proof.lease_epoch {
            return Err(StorageError::StaleLease {
                task_id: task_id.to_string(),
            });
        }
        if now >= lease.expires_at {
            return Err(StorageError::LeaseExpired {
                task_id: task_id.to_string(),
            });
        }
        let expires_at = now + i64::from(lease_seconds);
        tx.execute(
            "UPDATE task_leases
             SET heartbeat_at = ?1, expires_at = ?2
             WHERE task_id = ?3",
            params![now, expires_at, task_id],
        )?;
        tx.commit()?;
        Ok(TaskLease {
            heartbeat_at: now,
            expires_at,
            ..lease
        })
    }

    pub fn get_lease(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Option<TaskLease>, StorageError> {
        let _task = load_task(&self.conn, project_id, task_id)?;
        load_lease_tx(&self.conn, task_id)
    }

    /// Reclaims an expired or missing lease for an active task and returns it
    /// to the queue without changing its attempt or retained evidence.
    pub fn reclaim_stale_lease(
        &mut self,
        project_id: &str,
        task_id: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let now = clock.now_unix_seconds();
        let task = load_task(&tx, project_id, task_id)?;
        crate::emergency_stop::require_task_emergency_clear(&tx, project_id, task_id)?;
        crate::drift::require_stagnation_clear(&tx, &task)?;
        if !task.status.requires_lease() {
            return Err(invalid_transition(&task, "queued"));
        }
        if let Some(lease) = load_lease_tx(&tx, task_id)?
            && lease.expires_at > now
        {
            return Err(StorageError::LeaseActive {
                task_id: task_id.to_string(),
            });
        }
        let new_version = task.version + 1;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![task_id],
        )?;
        tx.execute(
            "UPDATE tasks
             SET status = 'queued', wait_reason = NULL, next_eligible_at = NULL,
                 version = ?1, updated_at = ?2
             WHERE task_id = ?3",
            params![i64::from(new_version), now, task_id],
        )?;
        insert_event_tx(
            &tx,
            project_id,
            task_id,
            EventType::TaskStatusChanged,
            json!({
                "from": task.status.as_str(),
                "to": "queued",
                "reason": "stale_lease_reclaimed"
            }),
            new_version,
            now,
            redactor,
        )?;
        crate::eta::recompute_eta_tx(&tx, project_id, task_id, redactor, now)?;
        tx.commit()?;
        Ok(Task {
            status: TaskStatus::Queued,
            version: new_version,
            wait_reason: None,
            next_eligible_at: None,
            updated_at: now,
            ..task
        })
    }

    // ------------------------------------------------------------------
    // Versioned checkpoints and attempts
    // ------------------------------------------------------------------

    pub fn latest_checkpoint_version(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Option<CheckpointVersion>, StorageError> {
        let _task = load_task(&self.conn, project_id, task_id)?;
        self.conn
            .query_row(
                "SELECT project_id, task_id, version, step, state_json, event_seq, created_at
                 FROM checkpoint_history
                 WHERE project_id = ?1 AND task_id = ?2
                 ORDER BY version DESC LIMIT 1",
                params![project_id, task_id],
                map_checkpoint_version,
            )
            .optional()
            .map_err(StorageError::from)
    }

    pub fn list_checkpoint_history(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<CheckpointVersion>, StorageError> {
        let _task = load_task(&self.conn, project_id, task_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT project_id, task_id, version, step, state_json, event_seq, created_at
             FROM checkpoint_history
             WHERE project_id = ?1 AND task_id = ?2
             ORDER BY version ASC",
        )?;
        let rows = stmt.query_map(params![project_id, task_id], map_checkpoint_version)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn list_attempts(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<TaskAttempt>, StorageError> {
        let _task = load_task(&self.conn, project_id, task_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT attempt_number FROM task_attempts
             WHERE project_id = ?1 AND task_id = ?2
             ORDER BY attempt_number ASC",
        )?;
        let numbers: Vec<i64> = stmt
            .query_map(params![project_id, task_id], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut attempts = Vec::with_capacity(numbers.len());
        for number in numbers {
            attempts.push(load_attempt_tx(&self.conn, task_id, number as u32)?);
        }
        Ok(attempts)
    }

    // ------------------------------------------------------------------
    // Controls
    // ------------------------------------------------------------------

    pub fn pause_task(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        if !pausable(&task) {
            return Err(invalid_transition(&task, "paused"));
        }
        commit_pause(tx, task, clock.now_unix_seconds(), redactor)
    }

    /// Pauses at the retained checkpoint: no checkpoint or step is written.
    /// Refused while an effect of the task is dispatched, because releasing the
    /// lease then would keep the runner from recording the receipt.
    pub fn pause_task_at_checkpoint(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        let has_checkpoint: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM checkpoints WHERE project_id = ?1 AND task_id = ?2)",
            params![project_id, task_id],
            |row| row.get(0),
        )?;
        if !has_checkpoint {
            return Err(StorageError::MissingCheckpoint {
                task_id: task_id.to_string(),
            });
        }
        if !pausable(&task) {
            return Err(invalid_transition(&task, "paused"));
        }
        let effect_dispatched: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM journal
             WHERE project_id = ?1 AND task_id = ?2 AND state = 'dispatched')",
            params![project_id, task_id],
            |row| row.get(0),
        )?;
        if effect_dispatched {
            return Err(StorageError::EffectInFlight {
                task_id: task_id.to_string(),
            });
        }
        commit_pause(tx, task, clock.now_unix_seconds(), redactor)
    }

    /// Pauses at a safe point in one transaction: the checkpoint, its event,
    /// the status transition and lease release commit together or not at all.
    #[allow(clippy::too_many_arguments)]
    pub fn pause_task_with_checkpoint(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        step: i64,
        state: &Value,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(CheckpointVersion, Task), StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        if !pausable(&task) {
            return Err(invalid_transition(&task, "paused"));
        }
        let (checkpoint, event, version) = save_checkpoint_tx(
            &tx, project_id, task_id, &task, step, state, clock, redactor,
        )?;
        let now = clock.now_unix_seconds();
        let new_version = event.state_version + 1;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![task_id],
        )?;
        tx.execute(
            "UPDATE tasks
             SET status = 'paused', wait_reason = NULL,
                 version = ?1, updated_at = ?2
             WHERE task_id = ?3",
            params![i64::from(new_version), now, task_id],
        )?;
        insert_event_tx(
            &tx,
            project_id,
            task_id,
            EventType::TaskStatusChanged,
            json!({"from": task.status.as_str(), "to": "paused", "reason": "paused"}),
            new_version,
            now,
            redactor,
        )?;
        crate::eta::recompute_eta_tx(&tx, project_id, task_id, redactor, now)?;
        tx.commit()?;
        Ok((
            CheckpointVersion {
                project_id: project_id.to_string(),
                task_id: task_id.to_string(),
                version: version as u32,
                step: checkpoint.step,
                state: checkpoint.state,
                event_seq: checkpoint.event_seq,
                created_at: checkpoint.updated_at,
            },
            Task {
                status: TaskStatus::Paused,
                step: checkpoint.step,
                version: new_version,
                wait_reason: None,
                updated_at: now,
                ..task
            },
        ))
    }

    pub fn stop_task(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        if !stoppable(&task) {
            return Err(invalid_transition(&task, "stopped"));
        }
        let now = clock.now_unix_seconds();
        let new_version = task.version + 1;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![task_id],
        )?;
        tx.execute(
            "UPDATE tasks
             SET status = 'stopped', wait_reason = NULL,
                 version = ?1, updated_at = ?2
             WHERE task_id = ?3",
            params![i64::from(new_version), now, task_id],
        )?;
        insert_event_tx(
            &tx,
            project_id,
            task_id,
            EventType::TaskStatusChanged,
            json!({"from": task.status.as_str(), "to": "stopped", "reason": "stopped"}),
            new_version,
            now,
            redactor,
        )?;
        crate::eta::recompute_eta_tx(&tx, project_id, task_id, redactor, now)?;
        tx.commit()?;
        Ok(Task {
            status: TaskStatus::Stopped,
            version: new_version,
            wait_reason: None,
            updated_at: now,
            ..task
        })
    }

    /// Stops a task and records its safe-point checkpoint in one transaction.
    #[allow(clippy::too_many_arguments)]
    pub fn stop_task_with_checkpoint(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        step: i64,
        state: &Value,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(CheckpointVersion, Task), StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        if !stoppable(&task) {
            return Err(invalid_transition(&task, "stopped"));
        }
        let (checkpoint, event, version) = save_checkpoint_tx(
            &tx, project_id, task_id, &task, step, state, clock, redactor,
        )?;
        let now = clock.now_unix_seconds();
        let new_version = event.state_version + 1;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![task_id],
        )?;
        tx.execute(
            "UPDATE tasks
             SET status = 'stopped', wait_reason = NULL,
                 version = ?1, updated_at = ?2
             WHERE task_id = ?3",
            params![i64::from(new_version), now, task_id],
        )?;
        insert_event_tx(
            &tx,
            project_id,
            task_id,
            EventType::TaskStatusChanged,
            json!({"from": task.status.as_str(), "to": "stopped", "reason": "stopped"}),
            new_version,
            now,
            redactor,
        )?;
        crate::eta::recompute_eta_tx(&tx, project_id, task_id, redactor, now)?;
        tx.commit()?;
        Ok((
            CheckpointVersion {
                project_id: project_id.to_string(),
                task_id: task_id.to_string(),
                version: version as u32,
                step: checkpoint.step,
                state: checkpoint.state,
                event_seq: checkpoint.event_seq,
                created_at: checkpoint.updated_at,
            },
            Task {
                status: TaskStatus::Stopped,
                step: checkpoint.step,
                version: new_version,
                wait_reason: None,
                updated_at: now,
                ..task
            },
        ))
    }

    pub fn cancel_task(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        if task.status.is_terminal() {
            return Err(invalid_transition(&task, "cancelled"));
        }
        let now = clock.now_unix_seconds();
        let new_version = task.version + 1;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![task_id],
        )?;
        tx.execute(
            "UPDATE tasks
             SET status = 'cancelled', wait_reason = NULL, next_eligible_at = NULL,
                 version = ?1, updated_at = ?2
             WHERE task_id = ?3",
            params![i64::from(new_version), now, task_id],
        )?;
        insert_event_tx(
            &tx,
            project_id,
            task_id,
            EventType::TaskStatusChanged,
            json!({"from": task.status.as_str(), "to": "cancelled", "reason": "cancelled"}),
            new_version,
            now,
            redactor,
        )?;
        crate::eta::recompute_eta_tx(&tx, project_id, task_id, redactor, now)?;
        tx.commit()?;
        Ok(Task {
            status: TaskStatus::Cancelled,
            version: new_version,
            wait_reason: None,
            next_eligible_at: None,
            updated_at: now,
            ..task
        })
    }

    /// Resumes a paused, stopped, blocked or waiting task only when a retained
    /// checkpoint exists to validate; retained state is never authority.
    pub fn resume_task(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let task = load_task(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        if !matches!(
            task.status,
            TaskStatus::Paused
                | TaskStatus::Stopped
                | TaskStatus::Blocked
                | TaskStatus::Waiting
                | TaskStatus::WaitingForApproval
                | TaskStatus::WaitingForQuota
        ) {
            return Err(invalid_transition(&task, "queued"));
        }
        crate::loop_detection::loop_resume_guard(&tx, project_id, task_id, &task)?;
        crate::drift::require_stagnation_clear(&tx, &task)?;
        let raw_now = clock.now_unix_seconds();
        let now = if crate::health::has_health_clock_schema(&tx)? {
            crate::health::observe_effective_now_tx(&tx, raw_now)?
        } else {
            raw_now
        };
        // Pause and stop keep the due time of a quota wait or retry delay, so
        // a resume cannot skip it.
        if matches!(
            task.status,
            TaskStatus::WaitingForQuota | TaskStatus::Paused | TaskStatus::Stopped
        ) && task.next_eligible_at.is_some_and(|eligible| eligible > now)
        {
            return Err(StorageError::Quota("quota_wait_not_due"));
        }
        let has_checkpoint: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM checkpoints WHERE project_id = ?1 AND task_id = ?2",
                params![project_id, task_id],
                |row| row.get(0),
            )
            .optional()?;
        if has_checkpoint.is_none() {
            return Err(StorageError::MissingCheckpoint {
                task_id: task_id.to_string(),
            });
        }
        let new_version = task.version + 1;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![task_id],
        )?;
        tx.execute(
            "UPDATE tasks
             SET status = 'queued', wait_reason = NULL, next_eligible_at = NULL,
                 resume_policy = 'auto', version = ?1, updated_at = ?2
             WHERE task_id = ?3",
            params![i64::from(new_version), now, task_id],
        )?;
        insert_event_tx(
            &tx,
            project_id,
            task_id,
            EventType::TaskStatusChanged,
            json!({"from": task.status.as_str(), "to": "queued", "reason": "resumed"}),
            new_version,
            now,
            redactor,
        )?;
        crate::emergency_stop::release_task_halt_explicit(&tx, project_id, task_id)?;
        crate::eta::recompute_eta_tx(&tx, project_id, task_id, redactor, now)?;
        tx.commit()?;
        Ok(Task {
            status: TaskStatus::Queued,
            version: new_version,
            wait_reason: None,
            next_eligible_at: None,
            resume_policy: ResumePolicy::Auto,
            updated_at: now,
            ..task
        })
    }

    /// Retries create a new attempt with retained evidence; prior effects,
    /// checkpoints and attempt records are never erased.
    pub fn retry_task(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        settings: Option<&Value>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let task = load_task(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        // An escalated stagnation stop refuses retry before the status check
        // so a paused escalated task reports the fixed escalation label.
        crate::drift::stagnation_retry_guard(&tx, project_id, task_id, &task)?;
        if !matches!(
            task.status,
            TaskStatus::Failed | TaskStatus::Cancelled | TaskStatus::Blocked
        ) {
            return Err(invalid_transition(&task, "queued"));
        }
        crate::loop_detection::loop_retry_guard(&tx, project_id, task_id, &task)?;
        let previous = load_attempt_tx(&tx, task_id, task.attempt)?;
        let redacted_settings = match settings {
            Some(value) => redactor.redact(value)?,
            None => previous.settings,
        };
        let settings_json = serde_json::to_string(&redacted_settings)?;
        let now = clock.now_unix_seconds();
        let new_attempt = task.attempt + 1;
        let new_version = task.version + 1;
        schedule_attempt_tx(
            &tx,
            &task,
            new_attempt,
            AttemptMode::Retry,
            &settings_json,
            "retry_scheduled",
            new_version,
            now,
            redactor,
        )?;
        crate::emergency_stop::release_task_halt_explicit(&tx, project_id, task_id)?;
        tx.commit()?;
        Ok(Task {
            status: TaskStatus::Queued,
            version: new_version,
            wait_reason: None,
            next_eligible_at: None,
            attempt: new_attempt,
            updated_at: now,
            ..task
        })
    }

    /// Restart creates a fresh attempt under explicit, changed settings while
    /// preserving prior evidence and external-effect records.
    pub fn restart_task(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        settings: &Value,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let task = load_task(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        if !matches!(
            task.status,
            TaskStatus::Failed
                | TaskStatus::Cancelled
                | TaskStatus::Stopped
                | TaskStatus::Paused
                | TaskStatus::Blocked
        ) {
            return Err(invalid_transition(&task, "queued"));
        }
        let redacted_settings = redactor.redact(settings)?;
        let previous = load_attempt_tx(&tx, task_id, task.attempt)?;
        if redacted_settings == previous.settings {
            return Err(StorageError::SettingsUnchanged {
                task_id: task_id.to_string(),
            });
        }
        if settings.as_object().is_none_or(|map| map.is_empty()) {
            return Err(StorageError::InvalidInput("settings".to_string()));
        }
        let settings_json = serde_json::to_string(&redacted_settings)?;
        let now = clock.now_unix_seconds();
        let new_attempt = task.attempt + 1;
        let new_version = task.version + 1;
        schedule_attempt_tx(
            &tx,
            &task,
            new_attempt,
            AttemptMode::Restart,
            &settings_json,
            "restart_scheduled",
            new_version,
            now,
            redactor,
        )?;
        crate::emergency_stop::release_task_halt_explicit(&tx, project_id, task_id)?;
        tx.commit()?;
        Ok(Task {
            status: TaskStatus::Queued,
            version: new_version,
            wait_reason: None,
            next_eligible_at: None,
            attempt: new_attempt,
            updated_at: now,
            ..task
        })
    }

    /// Schedules a retry state with an optional earliest eligible time. A
    /// stored time only gates eligibility; it never grants authority.
    pub fn retry_later(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        next_eligible_at: Option<i64>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let task = load_task(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        crate::drift::require_stagnation_clear(&tx, &task)?;
        if task.status.is_terminal()
            || matches!(
                task.status,
                TaskStatus::Draft
                    | TaskStatus::Paused
                    | TaskStatus::Stopped
                    | TaskStatus::Blocked
                    | TaskStatus::Reconciling
            )
        {
            return Err(invalid_transition(&task, "retrying"));
        }
        let now = clock.now_unix_seconds();
        let new_version = task.version + 1;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![task_id],
        )?;
        tx.execute(
            "UPDATE tasks
             SET status = 'retrying', wait_reason = NULL, next_eligible_at = ?1,
                 version = ?2, updated_at = ?3
             WHERE task_id = ?4",
            params![next_eligible_at, i64::from(new_version), now, task_id],
        )?;
        insert_event_tx(
            &tx,
            project_id,
            task_id,
            EventType::TaskStatusChanged,
            json!({
                "from": task.status.as_str(),
                "to": "retrying",
                "reason": "retry_delayed",
                "next_eligible_at": next_eligible_at
            }),
            new_version,
            now,
            redactor,
        )?;
        crate::emergency_stop::release_task_halt_explicit(&tx, project_id, task_id)?;
        crate::eta::recompute_eta_tx(&tx, project_id, task_id, redactor, now)?;
        tx.commit()?;
        Ok(Task {
            status: TaskStatus::Retrying,
            version: new_version,
            wait_reason: None,
            next_eligible_at,
            updated_at: now,
            ..task
        })
    }

    /// Persists `reconciling` with its wait reason so an uncertain effect can
    /// never be claimed or retried automatically.
    pub fn require_reconciliation(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        reason: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        validate_label("reconciliation_reason", reason)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        if task.status.is_terminal() {
            return Err(invalid_transition(&task, "reconciling"));
        }
        let now = clock.now_unix_seconds();
        let new_version = task.version + 1;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![task_id],
        )?;
        tx.execute(
            "UPDATE tasks
             SET status = 'reconciling', wait_reason = ?1, next_eligible_at = NULL,
                 version = ?2, updated_at = ?3
             WHERE task_id = ?4",
            params![reason, i64::from(new_version), now, task_id],
        )?;
        insert_event_tx(
            &tx,
            project_id,
            task_id,
            EventType::TaskStatusChanged,
            json!({
                "from": task.status.as_str(),
                "to": "reconciling",
                "reason": reason
            }),
            new_version,
            now,
            redactor,
        )?;
        crate::eta::recompute_eta_tx(&tx, project_id, task_id, redactor, now)?;
        tx.commit()?;
        Ok(Task {
            status: TaskStatus::Reconciling,
            version: new_version,
            wait_reason: Some(reason.to_string()),
            next_eligible_at: None,
            updated_at: now,
            ..task
        })
    }

    /// Fences completion or failure by the current lease owner and epoch.
    #[allow(clippy::too_many_arguments)]
    pub fn finish_task(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        proof: LeaseProof<'_>,
        outcome: FinishOutcome<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        validate_owner(proof.owner)?;
        if let FinishOutcome::Failed { reason } = &outcome {
            validate_label("failure_reason", reason)?;
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        if !task.status.requires_lease() {
            let to = match outcome {
                FinishOutcome::Completed => "completed",
                FinishOutcome::Failed { .. } => "failed",
            };
            return Err(invalid_transition(&task, to));
        }
        let lease = load_lease_tx(&tx, task_id)?.ok_or_else(|| StorageError::LeaseNotFound {
            task_id: task_id.to_string(),
        })?;
        if lease.owner != proof.owner || lease.lease_epoch != proof.lease_epoch {
            return Err(StorageError::StaleLease {
                task_id: task_id.to_string(),
            });
        }
        let now = clock.now_unix_seconds();
        if now >= lease.expires_at {
            return Err(StorageError::LeaseExpired {
                task_id: task_id.to_string(),
            });
        }
        if matches!(outcome, FinishOutcome::Completed) && table_exists(&tx, "task_delegations")? {
            let root_query = if column_exists(&tx, "task_delegations", "parent_slot")? {
                "SELECT EXISTS (
                    SELECT 1 FROM task_delegations
                    WHERE project_id = ?1 AND task_id = ?2
                      AND parent_slot IS NULL
                      AND required = 1 AND state <> 'verified'
                )"
            } else {
                "SELECT EXISTS (
                    SELECT 1 FROM task_delegations
                    WHERE project_id = ?1 AND task_id = ?2
                      AND required = 1 AND state <> 'verified'
                )"
            };
            let required_incomplete: bool =
                tx.query_row(root_query, params![project_id, task_id], |row| row.get(0))?;
            if required_incomplete {
                return Err(StorageError::DelegationJoinBlocked {
                    task_id: task_id.to_string(),
                });
            }
        }
        if matches!(outcome, FinishOutcome::Completed)
            && crate::conflicts::open_conflict_exists(&tx, project_id, task_id)?
        {
            return Err(StorageError::ConflictReviewBlocked {
                task_id: task_id.to_string(),
            });
        }
        let (new_status, reason) = match outcome {
            FinishOutcome::Completed => (TaskStatus::Completed, "completed"),
            FinishOutcome::Failed { reason } => (TaskStatus::Failed, reason),
        };
        let new_version = task.version + 1;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![task_id],
        )?;
        tx.execute(
            "UPDATE tasks
             SET status = ?1, wait_reason = NULL, next_eligible_at = NULL,
                 version = ?2, updated_at = ?3
             WHERE task_id = ?4",
            params![new_status.as_str(), i64::from(new_version), now, task_id],
        )?;
        tx.execute(
            "UPDATE task_attempts SET ended_at = ?1
             WHERE project_id = ?2 AND task_id = ?3 AND attempt_number = ?4
               AND ended_at IS NULL",
            params![now, project_id, task_id, i64::from(task.attempt)],
        )?;
        insert_event_tx(
            &tx,
            project_id,
            task_id,
            EventType::TaskStatusChanged,
            json!({
                "from": task.status.as_str(),
                "to": new_status.as_str(),
                "reason": reason,
                "owner": proof.owner,
                "lease_epoch": proof.lease_epoch
            }),
            new_version,
            now,
            redactor,
        )?;
        crate::eta::recompute_eta_tx(&tx, project_id, task_id, redactor, now)?;
        tx.commit()?;
        Ok(Task {
            status: new_status,
            version: new_version,
            wait_reason: None,
            next_eligible_at: None,
            updated_at: now,
            ..task
        })
    }

    pub fn mark_waiting(
        &mut self,
        request: &WaitRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        self.mark_waiting_inner(request, None, clock, redactor)
    }

    /// Lease-fenced waiting transition: validates the current lease owner,
    /// epoch and expiry inside the same transaction as the waiting transition
    /// and mutates nothing on a lease refusal.
    pub fn mark_waiting_fenced(
        &mut self,
        request: &WaitRequest<'_>,
        proof: LeaseProof<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        self.mark_waiting_inner(request, Some(proof), clock, redactor)
    }

    fn mark_waiting_inner(
        &mut self,
        request: &WaitRequest<'_>,
        proof: Option<LeaseProof<'_>>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, request.project_id, request.task_id)?;
        check_version(&task, request.expected_version)?;
        crate::drift::require_stagnation_clear(&tx, &task)?;
        if task.status.is_terminal()
            || matches!(
                task.status,
                TaskStatus::Draft
                    | TaskStatus::Paused
                    | TaskStatus::Stopped
                    | TaskStatus::Reconciling
            )
        {
            return Err(invalid_transition(&task, "waiting"));
        }
        let now = clock.now_unix_seconds();
        if let Some(proof) = proof {
            let lease = load_lease_tx(&tx, request.task_id)?.ok_or_else(|| {
                StorageError::LeaseNotFound {
                    task_id: request.task_id.to_string(),
                }
            })?;
            if lease.owner != proof.owner || lease.lease_epoch != proof.lease_epoch {
                return Err(StorageError::StaleLease {
                    task_id: request.task_id.to_string(),
                });
            }
            if now >= lease.expires_at {
                return Err(StorageError::LeaseExpired {
                    task_id: request.task_id.to_string(),
                });
            }
        }
        let new_version = task.version + 1;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![request.task_id],
        )?;
        tx.execute(
            "UPDATE tasks
             SET status = 'waiting', wait_reason = ?1, resume_policy = ?2,
                 next_eligible_at = ?3, version = ?4, updated_at = ?5
             WHERE task_id = ?6",
            params![
                request.reason.as_str(),
                request.resume_policy.as_str(),
                request.next_eligible_at,
                i64::from(new_version),
                now,
                request.task_id
            ],
        )?;
        insert_event_tx(
            &tx,
            request.project_id,
            request.task_id,
            EventType::TaskStatusChanged,
            json!({
                "from": task.status.as_str(),
                "to": "waiting",
                "reason": request.reason.as_str(),
                "resume_policy": request.resume_policy.as_str()
            }),
            new_version,
            now,
            redactor,
        )?;
        crate::eta::recompute_eta_tx(&tx, request.project_id, request.task_id, redactor, now)?;
        tx.commit()?;
        Ok(Task {
            status: TaskStatus::Waiting,
            version: new_version,
            wait_reason: Some(request.reason.as_str().to_string()),
            resume_policy: request.resume_policy,
            next_eligible_at: request.next_eligible_at,
            updated_at: now,
            ..task
        })
    }

    /// Persists a recovery block with a fixed reason so the task cannot be
    /// claimed until an explicit resume or retry.
    pub fn block_task(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        reason: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        validate_label("block_reason", reason)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        if task.status.is_terminal() {
            return Err(invalid_transition(&task, "blocked"));
        }
        Self::commit_block(tx, task, reason, clock.now_unix_seconds(), redactor)
    }

    /// Like [`Self::block_task`], only while the claim of `lease_epoch` still
    /// holds the task; `None` leaves a released task as its control left it.
    /// No emergency fence applies: the emergency stop itself blocks this way.
    #[allow(clippy::too_many_arguments)]
    pub fn block_claimed_task(
        &mut self,
        project_id: &str,
        task_id: &str,
        lease_epoch: u32,
        reason: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Option<Task>, StorageError> {
        validate_label("block_reason", reason)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, project_id, task_id)?;
        if load_lease_tx(&tx, task_id)?.is_none_or(|lease| lease.lease_epoch != lease_epoch) {
            return Ok(None);
        }
        Self::commit_block(tx, task, reason, clock.now_unix_seconds(), redactor).map(Some)
    }

    /// Check the dispatch owner's fence inside the write transaction.
    pub fn block_delegation_parent(
        &mut self,
        fence: crate::DelegationFence<'_>,
        reason: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        validate_label("block_reason", reason)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = clock.now_unix_seconds();
        let task = crate::delegation::require_fence(&tx, fence, now)?;
        Self::commit_block(tx, task, reason, now, redactor)
    }

    fn commit_block(
        tx: rusqlite::Transaction<'_>,
        task: Task,
        reason: &str,
        now: i64,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        let project_id = &task.project_id;
        let task_id = &task.task_id;
        let new_version = task.version + 1;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![task_id],
        )?;
        tx.execute(
            "UPDATE tasks
             SET status = 'blocked', wait_reason = ?1, next_eligible_at = NULL,
                 version = ?2, updated_at = ?3
             WHERE task_id = ?4",
            params![reason, i64::from(new_version), now, task_id],
        )?;
        insert_event_tx(
            &tx,
            project_id,
            task_id,
            EventType::TaskStatusChanged,
            json!({"from": task.status.as_str(), "to": "blocked", "reason": reason}),
            new_version,
            now,
            redactor,
        )?;
        crate::eta::recompute_eta_tx(&tx, project_id, task_id, redactor, now)?;
        tx.commit()?;
        Ok(Task {
            status: TaskStatus::Blocked,
            version: new_version,
            wait_reason: Some(reason.to_string()),
            next_eligible_at: None,
            updated_at: now,
            ..task
        })
    }

    /// Records versioned steering and invalidates only the listed steps and
    /// approval references; unaffected checkpoints and evidence stay intact.
    pub fn steer_task(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        update: &SteerUpdate,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(SteeringRecord, Task), StorageError> {
        validate_steer(update)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        if task.status.is_terminal()
            || matches!(task.status, TaskStatus::Draft | TaskStatus::Reconciling)
        {
            return Err(invalid_transition(&task, "steered"));
        }
        let now = clock.now_unix_seconds();
        let new_version = task.version + 1;
        let new_steering_version = task.steering_version + 1;
        let redacted_note = if let Some(note) = &update.note {
            let redacted = redactor.redact(&Value::String(note.clone()))?;
            Some(
                redacted
                    .as_str()
                    .map(str::to_string)
                    .ok_or(StorageError::InvalidSteer("note"))?,
            )
        } else {
            None
        };
        let steps_json = serde_json::to_string(&update.invalidated_steps)?;
        let approvals_json = serde_json::to_string(&update.invalidated_approvals)?;
        tx.execute(
            "INSERT INTO task_steering
                (project_id, task_id, version, from_step, invalidated_steps_json,
                 invalidated_approvals_json, note, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                project_id,
                task_id,
                i64::from(new_steering_version),
                update.from_step,
                steps_json,
                approvals_json,
                redacted_note,
                now
            ],
        )?;
        tx.execute(
            "UPDATE tasks
             SET steering_version = ?1, version = ?2, updated_at = ?3
             WHERE task_id = ?4",
            params![
                i64::from(new_steering_version),
                i64::from(new_version),
                now,
                task_id
            ],
        )?;
        insert_event_tx(
            &tx,
            project_id,
            task_id,
            EventType::TaskSteered,
            json!({
                "steering_version": new_steering_version,
                "from_step": update.from_step,
                "invalidated_steps": update.invalidated_steps,
                "invalidated_approvals": update.invalidated_approvals,
                "note": redacted_note
            }),
            new_version,
            now,
            redactor,
        )?;
        crate::eta::recompute_eta_tx(&tx, project_id, task_id, redactor, now)?;
        tx.commit()?;
        let record = SteeringRecord {
            project_id: project_id.to_string(),
            task_id: task_id.to_string(),
            version: new_steering_version,
            from_step: update.from_step,
            invalidated_steps: update.invalidated_steps.clone(),
            invalidated_approvals: update.invalidated_approvals.clone(),
            note: redacted_note,
            created_at: now,
        };
        Ok((
            record,
            Task {
                steering_version: new_steering_version,
                version: new_version,
                updated_at: now,
                ..task
            },
        ))
    }

    pub fn list_steering(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<SteeringRecord>, StorageError> {
        let _task = load_task(&self.conn, project_id, task_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT project_id, task_id, version, from_step, invalidated_steps_json,
                    invalidated_approvals_json, note, created_at
             FROM task_steering
             WHERE project_id = ?1 AND task_id = ?2
             ORDER BY version ASC",
        )?;
        let rows = stmt.query_map(params![project_id, task_id], map_steering_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn latest_steering(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Option<SteeringRecord>, StorageError> {
        let _task = load_task(&self.conn, project_id, task_id)?;
        self.conn
            .query_row(
                "SELECT project_id, task_id, version, from_step, invalidated_steps_json,
                        invalidated_approvals_json, note, created_at
                 FROM task_steering
                 WHERE project_id = ?1 AND task_id = ?2
                 ORDER BY version DESC LIMIT 1",
                params![project_id, task_id],
                map_steering_row,
            )
            .optional()
            .map_err(StorageError::from)
    }

    /// Order-preserving union of approval ids invalidated by steering.
    pub fn invalidated_approvals(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<String>, StorageError> {
        let mut unique = Vec::new();
        for record in self.list_steering(project_id, task_id)? {
            for id in record.invalidated_approvals {
                if !unique.contains(&id) {
                    unique.push(id);
                }
            }
        }
        Ok(unique)
    }

    /// Auto-revalidation resume for a due waiting task: requires a retained
    /// checkpoint, clears wait metadata and moves the task to queued.
    pub fn requeue_waiting(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let task = load_task(&tx, project_id, task_id)?;
        crate::emergency_stop::require_task_emergency_clear(&tx, project_id, task_id)?;
        check_version(&task, expected_version)?;
        crate::drift::require_stagnation_clear(&tx, &task)?;
        if task.status != TaskStatus::Waiting {
            return Err(invalid_transition(&task, "queued"));
        }
        let has_checkpoint: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM checkpoints WHERE project_id = ?1 AND task_id = ?2",
                params![project_id, task_id],
                |row| row.get(0),
            )
            .optional()?;
        if has_checkpoint.is_none() {
            return Err(StorageError::MissingCheckpoint {
                task_id: task_id.to_string(),
            });
        }
        let now = clock.now_unix_seconds();
        let new_version = task.version + 1;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![task_id],
        )?;
        tx.execute(
            "UPDATE tasks
             SET status = 'queued', wait_reason = NULL, next_eligible_at = NULL,
                 resume_policy = 'auto', version = ?1, updated_at = ?2
             WHERE task_id = ?3",
            params![i64::from(new_version), now, task_id],
        )?;
        insert_event_tx(
            &tx,
            project_id,
            task_id,
            EventType::TaskStatusChanged,
            json!({"from": "waiting", "to": "queued", "reason": "waiting_resumed"}),
            new_version,
            now,
            redactor,
        )?;
        crate::eta::recompute_eta_tx(&tx, project_id, task_id, redactor, now)?;
        tx.commit()?;
        Ok(Task {
            status: TaskStatus::Queued,
            version: new_version,
            wait_reason: None,
            next_eligible_at: None,
            resume_policy: ResumePolicy::Auto,
            updated_at: now,
            ..task
        })
    }

    pub fn list_tasks(&self, project_id: &str) -> Result<Vec<Task>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT task_id FROM tasks WHERE project_id = ?1 ORDER BY rowid ASC")?;
        let ids: Vec<String> = stmt
            .query_map(params![project_id], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut tasks = Vec::with_capacity(ids.len());
        for task_id in ids {
            tasks.push(load_task(&self.conn, project_id, &task_id)?);
        }
        Ok(tasks)
    }

    /// Bounded task listing ordered by `task_id` ascending. Returns at most
    /// `limit + 1` rows so a caller can compute a truncation flag without
    /// loading a whole project into memory.
    pub fn list_tasks_bounded(
        &self,
        project_id: &str,
        limit: usize,
    ) -> Result<Vec<Task>, StorageError> {
        let probe = i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX);
        let mut stmt = self.conn.prepare(
            "SELECT task_id FROM tasks WHERE project_id = ?1 ORDER BY task_id ASC LIMIT ?2",
        )?;
        let ids: Vec<String> = stmt
            .query_map(params![project_id, probe], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut tasks = Vec::with_capacity(ids.len());
        for task_id in ids {
            tasks.push(load_task(&self.conn, project_id, &task_id)?);
        }
        Ok(tasks)
    }

    /// True when the task has any journal entry whose outcome is still
    /// `uncertain`; such a task must never be claimed or auto-resumed.
    pub fn has_uncertain_journal(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<bool, StorageError> {
        let _task = load_task(&self.conn, project_id, task_id)?;
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM journal
                 WHERE project_id = ?1 AND task_id = ?2 AND state = 'uncertain'
                 LIMIT 1",
                params![project_id, task_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// True while any journal effect of the task is still unresolved
    /// (`prepared`, `dispatched` or `uncertain`). Confirmed, rejected,
    /// reconciled and compensated effects are resolved. Used as a
    /// fail-closed failover gate so no replacement attempt starts while an
    /// effect awaits read-back reconciliation.
    pub fn has_unreconciled_journal(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<bool, StorageError> {
        crate::quota::require_quota_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM journal
                 WHERE project_id = ?1 AND task_id = ?2
                   AND state IN ('prepared', 'dispatched', 'uncertain')
                 LIMIT 1",
                params![project_id, task_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }
}

pub(crate) fn table_exists(conn: &rusqlite::Connection, table: &str) -> Result<bool, StorageError> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        params![table],
        |row| row.get(0),
    )?)
}

pub(crate) fn column_exists(
    conn: &rusqlite::Connection,
    table: &str,
    column: &str,
) -> Result<bool, StorageError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn map_checkpoint_version(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<CheckpointVersion> {
    let state_json: String = row.get(4)?;
    let state: Value = serde_json::from_str(&state_json).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(err))
    })?;
    Ok(CheckpointVersion {
        project_id: row.get(0)?,
        task_id: row.get(1)?,
        version: row.get::<_, i64>(2)? as u32,
        step: row.get(3)?,
        state,
        event_seq: row.get(5)?,
        created_at: row.get(6)?,
    })
}

fn validate_steer(update: &SteerUpdate) -> Result<(), StorageError> {
    if update.from_step < 0 {
        return Err(StorageError::InvalidSteer("from_step"));
    }
    if update.invalidated_steps.len() > 16 {
        return Err(StorageError::InvalidSteer("invalidated_steps"));
    }
    let mut seen = Vec::with_capacity(update.invalidated_steps.len());
    for step in &update.invalidated_steps {
        if *step < update.from_step {
            return Err(StorageError::InvalidSteer("step_before_from_step"));
        }
        if seen.contains(step) {
            return Err(StorageError::InvalidSteer("duplicate_step"));
        }
        seen.push(*step);
    }
    if update.invalidated_approvals.len() > 16 {
        return Err(StorageError::InvalidSteer("invalidated_approvals"));
    }
    for id in &update.invalidated_approvals {
        validate_token("approval_id", id)
            .map_err(|_| StorageError::InvalidSteer("invalid_approval_id"))?;
    }
    if let Some(note) = &update.note
        && (note.is_empty() || note.chars().count() > 256 || note.chars().any(char::is_control))
    {
        return Err(StorageError::InvalidSteer("note"));
    }
    if update.invalidated_steps.is_empty()
        && update.invalidated_approvals.is_empty()
        && update.note.is_none()
    {
        return Err(StorageError::InvalidSteer("empty_steer"));
    }
    Ok(())
}

fn map_steering_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SteeringRecord> {
    let steps_json: String = row.get(4)?;
    let approvals_json: String = row.get(5)?;
    let steps: Vec<i64> = serde_json::from_str(&steps_json).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let approvals: Vec<String> = serde_json::from_str(&approvals_json).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(err))
    })?;
    Ok(SteeringRecord {
        project_id: row.get(0)?,
        task_id: row.get(1)?,
        version: u32::try_from(row.get::<_, i64>(2)?).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(
                2,
                rusqlite::types::Type::Integer,
                Box::new(err),
            )
        })?,
        from_step: row.get(3)?,
        invalidated_steps: steps,
        invalidated_approvals: approvals,
        note: row.get(6)?,
        created_at: row.get(7)?,
    })
}

#[allow(clippy::too_many_arguments)]
fn schedule_attempt_tx(
    tx: &rusqlite::Transaction<'_>,
    task: &Task,
    new_attempt: u32,
    mode: AttemptMode,
    settings_json: &str,
    reason: &str,
    new_version: u32,
    now: i64,
    redactor: &dyn PayloadRedactor,
) -> Result<(), StorageError> {
    tx.execute(
        "UPDATE task_attempts SET ended_at = ?1
         WHERE project_id = ?2 AND task_id = ?3 AND ended_at IS NULL",
        params![now, task.project_id, task.task_id],
    )?;
    let has_handover = column_exists(tx, "task_attempts", "handover_seq")?;
    if has_handover {
        tx.execute(
            "INSERT INTO task_attempts
                (attempt_id, project_id, task_id, attempt_number, mode,
                 settings_json, created_at, ended_at, handover_seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, NULL)",
            params![
                attempt_key(&task.task_id, new_attempt),
                task.project_id,
                task.task_id,
                i64::from(new_attempt),
                mode.as_str(),
                settings_json,
                now
            ],
        )?;
    } else {
        tx.execute(
            "INSERT INTO task_attempts
                (attempt_id, project_id, task_id, attempt_number, mode,
                 settings_json, created_at, ended_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)",
            params![
                attempt_key(&task.task_id, new_attempt),
                task.project_id,
                task.task_id,
                i64::from(new_attempt),
                mode.as_str(),
                settings_json,
                now
            ],
        )?;
    }
    tx.execute(
        "DELETE FROM task_leases WHERE task_id = ?1",
        params![task.task_id],
    )?;
    tx.execute(
        "UPDATE tasks
         SET status = 'queued', wait_reason = NULL, next_eligible_at = NULL,
             attempt = ?1, version = ?2, updated_at = ?3
         WHERE task_id = ?4",
        params![
            i64::from(new_attempt),
            i64::from(new_version),
            now,
            task.task_id
        ],
    )?;
    insert_event_tx(
        tx,
        &task.project_id,
        &task.task_id,
        EventType::TaskStatusChanged,
        json!({
            "from": task.status.as_str(),
            "to": "queued",
            "reason": reason,
            "attempt": new_attempt
        }),
        new_version,
        now,
        redactor,
    )?;
    crate::eta::recompute_eta_tx(tx, &task.project_id, &task.task_id, redactor, now)?;
    Ok(())
}
