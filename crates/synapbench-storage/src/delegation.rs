//! Durable slot reservations for trusted root delegation fixtures.

use std::num::NonZeroU32;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use synapbench_core::MAX_DELEGATION_RECEIPTS;
use synapbench_core::clock::Clock;

use crate::StorageError;
use crate::db::{Database, Task, load_task};
use crate::evidence::require_evidence_schema;
use crate::orchestrator::{ClaimedTask, LeaseProof, column_exists, load_lease_tx};

const MAX_NESTING_DEPTH: u8 = 2;

#[derive(Debug, Clone, Copy)]
pub struct DelegationFence<'a> {
    project_id: &'a str,
    task_id: &'a str,
    task_version: u32,
    attempt: u32,
    proof: LeaseProof<'a>,
}

impl<'a> DelegationFence<'a> {
    pub fn project_id(&self) -> &str {
        self.project_id
    }

    pub fn task_id(&self) -> &str {
        self.task_id
    }

    /// Keep a lease paired with the task and attempt returned by the claim API.
    pub fn from_claim(claim: &'a ClaimedTask) -> Result<Self, StorageError> {
        let ClaimedTask {
            task,
            lease,
            attempt,
        } = claim;
        if lease.project_id != task.project_id
            || lease.task_id != task.task_id
            || attempt.project_id != task.project_id
            || attempt.task_id != task.task_id
            || attempt.attempt_number != task.attempt
            || lease.lease_epoch != task.lease_epoch
        {
            return Err(StorageError::DelegationFence);
        }
        Ok(Self {
            project_id: &task.project_id,
            task_id: &task.task_id,
            task_version: task.version,
            attempt: task.attempt,
            proof: LeaseProof {
                owner: &lease.owner,
                lease_epoch: lease.lease_epoch,
            },
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelegationState {
    Started,
    Verified,
    RequiredFailed,
    OptionalFailed,
}

impl DelegationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Verified => "verified",
            Self::RequiredFailed => "required_failed",
            Self::OptionalFailed => "optional_failed",
        }
    }

    fn parse(value: &str) -> Result<Self, StorageError> {
        match value {
            "started" => Ok(Self::Started),
            "verified" => Ok(Self::Verified),
            "required_failed" => Ok(Self::RequiredFailed),
            "optional_failed" => Ok(Self::OptionalFailed),
            _ => Err(StorageError::InvalidStoredValue("delegation state".into())),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct DelegationRecord {
    pub attempt: u32,
    pub task_version: u32,
    pub lease_epoch: u32,
    pub parent_slot: Option<String>,
    pub depth: u8,
    pub required: bool,
    pub state: DelegationState,
    pub started_at: i64,
    pub finished_at: Option<i64>,
}

/// Task-level join state derived from the durable slots of one task. Optional
/// failures and interrupted optional slots do not block the parent; required
/// failures take precedence over an interrupted required slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelegationJoin {
    Clear,
    InterruptedRequired,
    RequiredFailed,
}

impl DelegationJoin {
    pub fn block_reason(self) -> Option<&'static str> {
        match self {
            Self::Clear => None,
            Self::InterruptedRequired => Some("delegation_interrupted_required"),
            Self::RequiredFailed => Some("delegation_required_failed"),
        }
    }
}

/// Read-only view of one durable slot. `interrupted` is derived from the
/// current task/attempt/lease claim and injected clock; it is not stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationSlot {
    pub project_id: String,
    pub task_id: String,
    pub slot: String,
    pub attempt: u32,
    pub task_version: u32,
    pub lease_epoch: u32,
    pub lease_owner: String,
    pub parent_slot: Option<String>,
    pub depth: u8,
    pub required: bool,
    pub state: DelegationState,
    pub interrupted: bool,
    pub started_at: i64,
    pub finished_at: Option<i64>,
}

#[derive(Debug, Clone)]
struct SlotRow {
    project_id: String,
    task_id: String,
    slot: String,
    attempt: u32,
    task_version: u32,
    lease_epoch: u32,
    lease_owner: String,
    parent_slot: Option<String>,
    depth: u8,
    required: bool,
    state: String,
    started_at: i64,
    finished_at: Option<i64>,
}

impl Database {
    /// Check the parent fence from one read snapshot immediately before dispatch.
    /// The caller must not treat a successful snapshot as a lock on later work.
    pub fn check_delegation_fence(
        &mut self,
        fence: DelegationFence<'_>,
        clock: &dyn Clock,
    ) -> Result<(), StorageError> {
        let tx = self.conn.transaction()?;
        require_fence(&tx, fence, clock.now_unix_seconds())?;
        tx.commit()?;
        Ok(())
    }

    pub fn start_delegation(
        &mut self,
        fence: DelegationFence<'_>,
        slot: &str,
        required: bool,
        clock: &dyn Clock,
    ) -> Result<(), StorageError> {
        validate_slot(slot)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let now = clock.now_unix_seconds();
        require_fence(&tx, fence, now)?;
        let count = tx.execute(
            "INSERT INTO task_delegations
             (task_id, slot, project_id, attempt, task_version, lease_epoch, lease_owner, required, state, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'started', ?9)
             ON CONFLICT (task_id, slot) DO NOTHING",
            params![fence.task_id, slot, fence.project_id, fence.attempt, fence.task_version,
                fence.proof.lease_epoch, fence.proof.owner, required, now],
        )?;
        if count != 1 {
            return Err(StorageError::DelegationConflict);
        }
        tx.commit()?;
        Ok(())
    }

    /// Reserve a nested slot under one `started` parent slot of the same fence.
    /// The parent must belong to the current task version, attempt and lease;
    /// depth beyond two levels is rejected before any row is written.
    pub fn start_nested_delegation(
        &mut self,
        fence: DelegationFence<'_>,
        parent_slot: &str,
        slot: &str,
        required: bool,
        clock: &dyn Clock,
    ) -> Result<(), StorageError> {
        validate_slot(parent_slot)?;
        validate_slot(slot)?;
        if parent_slot == slot {
            return Err(StorageError::DelegationConflict);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        if !column_exists(&tx, "task_delegations", "parent_slot")? {
            return Err(StorageError::InvalidInput(
                "nested_delegation_schema".into(),
            ));
        }
        let now = clock.now_unix_seconds();
        require_fence(&tx, fence, now)?;
        let parent = tx
            .query_row(
                "SELECT project_id, task_id, slot, attempt, task_version, lease_epoch,
                        lease_owner, required, state, started_at, finished_at, parent_slot, depth
                 FROM task_delegations
                 WHERE project_id = ?1 AND task_id = ?2 AND slot = ?3",
                params![fence.project_id, fence.task_id, parent_slot],
                read_slot_row,
            )
            .optional()?
            .ok_or(StorageError::DelegationNotFound)?;
        if DelegationState::parse(&parent.state)? != DelegationState::Started
            || parent.attempt != fence.attempt
            || parent.task_version != fence.task_version
            || parent.lease_epoch != fence.proof.lease_epoch
            || parent.lease_owner != fence.proof.owner
        {
            return Err(StorageError::DelegationConflict);
        }
        if parent.depth >= MAX_NESTING_DEPTH {
            return Err(StorageError::DelegationDepth);
        }
        let depth = parent.depth + 1;
        let count = tx.execute(
            "INSERT INTO task_delegations
             (task_id, slot, project_id, attempt, task_version, lease_epoch, lease_owner,
              required, state, started_at, parent_slot, depth)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'started', ?9, ?10, ?11)
             ON CONFLICT (task_id, slot) DO NOTHING",
            params![
                fence.task_id,
                slot,
                fence.project_id,
                fence.attempt,
                fence.task_version,
                fence.proof.lease_epoch,
                fence.proof.owner,
                required,
                now,
                parent_slot,
                i64::from(depth)
            ],
        )?;
        if count != 1 {
            return Err(StorageError::DelegationConflict);
        }
        tx.commit()?;
        Ok(())
    }

    /// Persist the outcome of trusted host verification, never a worker's raw claim.
    pub fn settle_delegation(
        &mut self,
        fence: DelegationFence<'_>,
        slot: &str,
        state: DelegationState,
        clock: &dyn Clock,
    ) -> Result<(), StorageError> {
        self.settle_delegation_inner(fence, slot, state, &[], clock)
    }

    /// Atomically settle under the original fence and retain the ordered IDs
    /// from the host verifier. The IDs are not supplied by the worker.
    pub fn settle_verified_delegation(
        &mut self,
        fence: DelegationFence<'_>,
        slot: &str,
        evidence: &[NonZeroU32],
        clock: &dyn Clock,
    ) -> Result<(), StorageError> {
        require_evidence_schema(&self.conn)?;
        if evidence.is_empty() || evidence.len() > MAX_DELEGATION_RECEIPTS {
            return Err(StorageError::InvalidInput(
                "delegation_evidence_count".into(),
            ));
        }
        self.settle_delegation_inner(fence, slot, DelegationState::Verified, evidence, clock)
    }

    fn settle_delegation_inner(
        &mut self,
        fence: DelegationFence<'_>,
        slot: &str,
        state: DelegationState,
        evidence: &[NonZeroU32],
        clock: &dyn Clock,
    ) -> Result<(), StorageError> {
        validate_slot(slot)?;
        if state == DelegationState::Started {
            return Err(StorageError::DelegationConflict);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = clock.now_unix_seconds();
        require_fence(&tx, fence, now)?;
        if children_blocked(&tx, fence.project_id, fence.task_id, slot, state)? {
            return Err(StorageError::DelegationConflict);
        }
        let count = tx.execute(
            "UPDATE task_delegations SET state = ?1, finished_at = ?2
             WHERE task_id = ?3 AND slot = ?4 AND project_id = ?5 AND attempt = ?6 AND task_version = ?7
               AND lease_epoch = ?8 AND lease_owner = ?9 AND state = 'started'
               AND (?1 = 'verified' OR (?1 = 'required_failed' AND required = 1)
                    OR (?1 = 'optional_failed' AND required = 0))",
            params![state.as_str(), now, fence.task_id, slot, fence.project_id, fence.attempt,
                fence.task_version, fence.proof.lease_epoch, fence.proof.owner],
        )?;
        if count != 1 {
            return Err(StorageError::DelegationConflict);
        }
        for (index, id) in evidence.iter().enumerate() {
            let inserted = tx.execute(
                "INSERT INTO delegation_receipts
                    (project_id, task_id, slot, criterion_index, evidence_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    fence.project_id,
                    fence.task_id,
                    slot,
                    index as u32,
                    id.get()
                ],
            )?;
            if inserted != 1 {
                return Err(StorageError::DelegationConflict);
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// List every durable slot for one task in start-time then slot order. The
    /// interrupted flag is derived read-only from the current fence and clock.
    pub fn list_delegations(
        &self,
        project_id: &str,
        task_id: &str,
        clock: &dyn Clock,
    ) -> Result<Vec<DelegationSlot>, StorageError> {
        let _task = load_task(&self.conn, project_id, task_id)?;
        let now = clock.now_unix_seconds();
        let parent_cols = parent_columns(&self.conn)?;
        let sql = format!(
            "SELECT project_id, task_id, slot, attempt, task_version, lease_epoch,
                    lease_owner, required, state, started_at, finished_at, {parent_cols}
             FROM task_delegations
             WHERE project_id = ?1 AND task_id = ?2
             ORDER BY started_at ASC, slot ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![project_id, task_id], read_slot_row)?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|row| materialize_slot(&self.conn, row, now))
            .collect()
    }

    /// List every interrupted (`started` with a non-current fence) slot in one
    /// project, ordered by task insertion order then slot time/name.
    pub fn list_interrupted_delegations(
        &self,
        project_id: &str,
        clock: &dyn Clock,
    ) -> Result<Vec<DelegationSlot>, StorageError> {
        let now = clock.now_unix_seconds();
        let parent_cols = parent_columns(&self.conn)?;
        let parent_cols = if parent_cols.contains("depth") {
            "d.parent_slot, d.depth"
        } else {
            "NULL, 1"
        };
        let sql = format!(
            "SELECT d.project_id, d.task_id, d.slot, d.attempt, d.task_version,
                    d.lease_epoch, d.lease_owner, d.required, d.state,
                    d.started_at, d.finished_at, {parent_cols}
             FROM task_delegations d
             JOIN tasks t ON t.project_id = d.project_id AND t.task_id = d.task_id
             WHERE d.project_id = ?1 AND d.state = 'started'
             ORDER BY t.rowid ASC, d.started_at ASC, d.slot ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![project_id], read_slot_row)?
            .collect::<Result<Vec<_>, _>>()?;
        let mut interrupted = Vec::new();
        for row in rows {
            let slot = materialize_slot(&self.conn, row, now)?;
            if slot.interrupted {
                interrupted.push(slot);
            }
        }
        Ok(interrupted)
    }

    /// Derive the parent task's required/optional join state from the existing
    /// listing. It never settles or replays a slot; only an explicit host
    /// reconciliation can resolve an interrupted or failed required slot.
    pub fn delegation_join(
        &self,
        project_id: &str,
        task_id: &str,
        clock: &dyn Clock,
    ) -> Result<DelegationJoin, StorageError> {
        let slots = self.list_delegations(project_id, task_id, clock)?;
        let roots: Vec<&DelegationSlot> = slots
            .iter()
            .filter(|slot| slot.parent_slot.is_none())
            .collect();
        if roots
            .iter()
            .any(|slot| slot.required && slot.state == DelegationState::RequiredFailed)
        {
            return Ok(DelegationJoin::RequiredFailed);
        }
        if roots
            .iter()
            .any(|slot| slot.required && slot.state == DelegationState::Started && slot.interrupted)
        {
            return Ok(DelegationJoin::InterruptedRequired);
        }
        Ok(DelegationJoin::Clear)
    }

    /// Whether every child slot of one slot is settled and every required child
    /// is verified. A success claim cannot settle its parent while this is false.
    pub fn delegation_children_ready(
        &self,
        project_id: &str,
        task_id: &str,
        slot: &str,
    ) -> Result<bool, StorageError> {
        validate_slot(slot)?;
        Ok(!children_blocked(
            &self.conn,
            project_id,
            task_id,
            slot,
            DelegationState::Verified,
        )?)
    }

    /// Trusted host reconciliation for an interrupted slot. A slot whose
    /// original fence is still current must be settled by the original worker;
    /// a started slot is never replayed or settled automatically here.
    pub fn reconcile_delegation(
        &mut self,
        project_id: &str,
        task_id: &str,
        slot: &str,
        state: DelegationState,
        clock: &dyn Clock,
    ) -> Result<DelegationSlot, StorageError> {
        validate_slot(slot)?;
        if state == DelegationState::Started {
            return Err(StorageError::DelegationConflict);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        crate::emergency_stop::require_task_emergency_clear(&tx, project_id, task_id)?;
        let _task = load_task(&tx, project_id, task_id)?;
        let now = clock.now_unix_seconds();
        let parent_cols = parent_columns(&tx)?;
        let sql = format!(
            "SELECT project_id, task_id, slot, attempt, task_version, lease_epoch,
                    lease_owner, required, state, started_at, finished_at, {parent_cols}
             FROM task_delegations
             WHERE project_id = ?1 AND task_id = ?2 AND slot = ?3"
        );
        let row = tx
            .query_row(&sql, params![project_id, task_id, slot], read_slot_row)
            .optional()?
            .ok_or(StorageError::DelegationNotFound)?;
        if DelegationState::parse(&row.state)? != DelegationState::Started {
            return Err(StorageError::DelegationConflict);
        }
        match state {
            DelegationState::RequiredFailed if !row.required => {
                return Err(StorageError::DelegationConflict);
            }
            DelegationState::OptionalFailed if row.required => {
                return Err(StorageError::DelegationConflict);
            }
            _ => {}
        }
        if recorded_fence_current(&tx, &row, now)? {
            return Err(StorageError::DelegationConflict);
        }
        if children_blocked(&tx, project_id, task_id, slot, state)? {
            return Err(StorageError::DelegationConflict);
        }
        let count = tx.execute(
            "UPDATE task_delegations SET state = ?1, finished_at = ?2
             WHERE project_id = ?3 AND task_id = ?4 AND slot = ?5 AND state = 'started'",
            params![state.as_str(), now, project_id, task_id, slot],
        )?;
        if count != 1 {
            return Err(StorageError::DelegationConflict);
        }
        tx.commit()?;
        Ok(DelegationSlot {
            project_id: row.project_id,
            task_id: row.task_id,
            slot: row.slot,
            attempt: row.attempt,
            task_version: row.task_version,
            lease_epoch: row.lease_epoch,
            lease_owner: row.lease_owner,
            parent_slot: row.parent_slot,
            depth: row.depth,
            required: row.required,
            state,
            interrupted: false,
            started_at: row.started_at,
            finished_at: Some(now),
        })
    }

    pub fn get_delegation(
        &self,
        project_id: &str,
        task_id: &str,
        slot: &str,
    ) -> Result<Option<DelegationRecord>, StorageError> {
        validate_slot(slot)?;
        let parent_cols = parent_columns(&self.conn)?;
        let sql = "SELECT attempt, task_version, lease_epoch, parent_slot, depth, required, state, started_at, finished_at
             FROM task_delegations WHERE project_id = ?1 AND task_id = ?2 AND slot = ?3"
            .replace("parent_slot, depth", parent_cols);
        let row = self
            .conn
            .query_row(&sql, params![project_id, task_id, slot], |row| {
                Ok((
                    row.get::<_, i64>(0)? as u32,
                    row.get::<_, i64>(1)? as u32,
                    row.get::<_, i64>(2)? as u32,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, i64>(4)? as u8,
                    row.get(5)?,
                    row.get::<_, String>(6)?,
                    row.get(7)?,
                    row.get(8)?,
                ))
            })
            .optional()?;
        row.map(
            |(
                attempt,
                task_version,
                lease_epoch,
                parent_slot,
                depth,
                required,
                state,
                started_at,
                finished_at,
            )| {
                Ok(DelegationRecord {
                    attempt,
                    task_version,
                    lease_epoch,
                    parent_slot,
                    depth,
                    required,
                    state: DelegationState::parse(&state)?,
                    started_at,
                    finished_at,
                })
            },
        )
        .transpose()
    }
}

fn parent_columns(conn: &Connection) -> Result<&'static str, StorageError> {
    if column_exists(conn, "task_delegations", "parent_slot")? {
        Ok("parent_slot, depth")
    } else {
        Ok("NULL, 1")
    }
}

fn children_blocked(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    slot: &str,
    outcome: DelegationState,
) -> Result<bool, StorageError> {
    if !column_exists(conn, "task_delegations", "parent_slot")? {
        return Ok(false);
    }
    let (child_started, required_child_unverified): (bool, bool) = conn.query_row(
        "SELECT
             EXISTS (SELECT 1 FROM task_delegations
                     WHERE project_id = ?1 AND task_id = ?2 AND parent_slot = ?3
                       AND state = 'started'),
             EXISTS (SELECT 1 FROM task_delegations
                     WHERE project_id = ?1 AND task_id = ?2 AND parent_slot = ?3
                       AND required = 1 AND state <> 'verified')",
        params![project_id, task_id, slot],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(child_started || (outcome == DelegationState::Verified && required_child_unverified))
}

pub(crate) fn validate_slot(slot: &str) -> Result<(), StorageError> {
    if slot.is_empty()
        || slot.len() > 128
        || !slot
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
    {
        return Err(StorageError::InvalidInput("delegation_slot".into()));
    }
    Ok(())
}

pub(crate) fn require_fence(
    conn: &Connection,
    fence: DelegationFence<'_>,
    now: i64,
) -> Result<Task, StorageError> {
    crate::emergency_stop::require_task_emergency_clear(conn, fence.project_id, fence.task_id)?;
    let task = load_task(conn, fence.project_id, fence.task_id)?;
    if task.version != fence.task_version {
        return Err(StorageError::VersionConflict {
            task_id: task.task_id,
            expected: fence.task_version,
            found: task.version,
        });
    }
    if !task.status.requires_lease() || task.attempt != fence.attempt {
        return Err(StorageError::DelegationFence);
    }
    let lease = load_lease_tx(conn, fence.task_id)?.ok_or_else(|| StorageError::LeaseNotFound {
        task_id: fence.task_id.into(),
    })?;
    if lease.owner != fence.proof.owner
        || lease.lease_epoch != fence.proof.lease_epoch
        || lease.project_id != fence.project_id
        || lease.lease_epoch != task.lease_epoch
    {
        return Err(StorageError::StaleLease {
            task_id: fence.task_id.into(),
        });
    }
    if now >= lease.expires_at {
        return Err(StorageError::LeaseExpired {
            task_id: fence.task_id.into(),
        });
    }
    let open = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM task_attempts WHERE task_id = ?1 AND project_id = ?2 AND attempt_number = ?3 AND ended_at IS NULL)",
        params![fence.task_id, fence.project_id, fence.attempt],
        |row| row.get::<_, bool>(0),
    )?;
    if !open {
        return Err(StorageError::DelegationFence);
    }
    Ok(task)
}

fn read_slot_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SlotRow> {
    Ok(SlotRow {
        project_id: row.get(0)?,
        task_id: row.get(1)?,
        slot: row.get(2)?,
        attempt: row.get::<_, i64>(3)? as u32,
        task_version: row.get::<_, i64>(4)? as u32,
        lease_epoch: row.get::<_, i64>(5)? as u32,
        lease_owner: row.get(6)?,
        required: row.get(7)?,
        state: row.get(8)?,
        started_at: row.get(9)?,
        finished_at: row.get(10)?,
        parent_slot: row.get(11)?,
        depth: row.get::<_, i64>(12)? as u8,
    })
}

fn materialize_slot(
    conn: &Connection,
    row: SlotRow,
    now: i64,
) -> Result<DelegationSlot, StorageError> {
    let state = DelegationState::parse(&row.state)?;
    let interrupted =
        state == DelegationState::Started && !recorded_fence_current(conn, &row, now)?;
    Ok(DelegationSlot {
        project_id: row.project_id,
        task_id: row.task_id,
        slot: row.slot,
        attempt: row.attempt,
        task_version: row.task_version,
        lease_epoch: row.lease_epoch,
        lease_owner: row.lease_owner,
        parent_slot: row.parent_slot.clone(),
        depth: row.depth,
        required: row.required,
        state,
        interrupted,
        started_at: row.started_at,
        finished_at: row.finished_at,
    })
}

fn recorded_fence_current(
    conn: &Connection,
    row: &SlotRow,
    now: i64,
) -> Result<bool, StorageError> {
    let task = match load_task(conn, &row.project_id, &row.task_id) {
        Ok(task) => task,
        Err(StorageError::TaskNotFound { .. }) => return Ok(false),
        Err(error) => return Err(error),
    };
    if task.version != row.task_version
        || task.attempt != row.attempt
        || !task.status.requires_lease()
    {
        return Ok(false);
    }
    let Some(lease) = load_lease_tx(conn, &row.task_id)? else {
        return Ok(false);
    };
    if lease.project_id != row.project_id
        || lease.owner != row.lease_owner
        || lease.lease_epoch != row.lease_epoch
        || lease.lease_epoch != task.lease_epoch
        || now >= lease.expires_at
    {
        return Ok(false);
    }
    let open = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM task_attempts
                        WHERE task_id = ?1 AND project_id = ?2
                          AND attempt_number = ?3 AND ended_at IS NULL)",
        params![&row.task_id, &row.project_id, row.attempt],
        |row| row.get::<_, bool>(0),
    )?;
    Ok(open)
}
