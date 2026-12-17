//! Durable slot reservations for trusted root delegation fixtures.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use synapbench_core::clock::Clock;

use crate::StorageError;
use crate::db::{Database, load_task};
use crate::orchestrator::{ClaimedTask, LeaseProof, load_lease_tx};

#[derive(Debug, Clone, Copy)]
pub struct DelegationFence<'a> {
    project_id: &'a str,
    task_id: &'a str,
    task_version: u32,
    attempt: u32,
    proof: LeaseProof<'a>,
}

impl<'a> DelegationFence<'a> {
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
    fn as_str(self) -> &'static str {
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
    pub required: bool,
    pub state: DelegationState,
    pub started_at: i64,
    pub finished_at: Option<i64>,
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

    /// Persist the outcome of trusted host verification, never a worker's raw claim.
    pub fn settle_delegation(
        &mut self,
        fence: DelegationFence<'_>,
        slot: &str,
        state: DelegationState,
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
        tx.commit()?;
        Ok(())
    }

    pub fn get_delegation(
        &self,
        project_id: &str,
        task_id: &str,
        slot: &str,
    ) -> Result<Option<DelegationRecord>, StorageError> {
        validate_slot(slot)?;
        let row = self.conn.query_row(
            "SELECT attempt, task_version, lease_epoch, required, state, started_at, finished_at
             FROM task_delegations WHERE project_id = ?1 AND task_id = ?2 AND slot = ?3",
            params![project_id, task_id, slot],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get::<_, String>(4)?, row.get(5)?, row.get(6)?)),
        ).optional()?;
        row.map(
            |(attempt, task_version, lease_epoch, required, state, started_at, finished_at)| {
                Ok(DelegationRecord {
                    attempt,
                    task_version,
                    lease_epoch,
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

fn validate_slot(slot: &str) -> Result<(), StorageError> {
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

fn require_fence(
    conn: &Connection,
    fence: DelegationFence<'_>,
    now: i64,
) -> Result<(), StorageError> {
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
    Ok(())
}
