//! Scoped readback and explicit checkpoint attachment for retained evidence.

use std::collections::HashSet;
use std::num::NonZeroU32;

use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde_json::Value;
use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;

use crate::StorageError;
use crate::db::{Database, load_task, save_checkpoint_tx};
use crate::delegation::validate_slot;
use crate::orchestrator::{CheckpointVersion, map_checkpoint_version, table_exists};

pub const MAX_CHECKPOINT_DELEGATION_LINKS: usize = 16;
const EVIDENCE_SCHEMA_REASON: &str = "delegation_evidence_schema";

pub(crate) fn require_evidence_schema(conn: &rusqlite::Connection) -> Result<(), StorageError> {
    if table_exists(conn, "delegation_receipts")?
        && table_exists(conn, "checkpoint_delegation_links")?
    {
        Ok(())
    } else {
        Err(StorageError::InvalidInput(EVIDENCE_SCHEMA_REASON.into()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationReceipt {
    pub attempt: u32,
    pub criterion_index: u32,
    pub evidence_id: NonZeroU32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointDelegationLink {
    pub slot: String,
    pub attempt: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinkedCheckpoint {
    pub checkpoint: CheckpointVersion,
    pub links: Vec<CheckpointDelegationLink>,
}

pub struct CheckpointEvidenceRequest<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_task_version: u32,
    pub step: i64,
    pub state: &'a Value,
    pub slots: &'a [&'a str],
}

impl Database {
    /// A valid existing slot with no retained evidence returns an empty list.
    /// Attempt provenance comes from the immutable delegation reservation.
    pub fn list_delegation_receipts(
        &self,
        project_id: &str,
        task_id: &str,
        slot: &str,
    ) -> Result<Vec<DelegationReceipt>, StorageError> {
        require_evidence_schema(&self.conn)?;
        load_task(&self.conn, project_id, task_id)?;
        self.get_delegation(project_id, task_id, slot)?
            .ok_or(StorageError::DelegationNotFound)?;
        let mut stmt = self.conn.prepare(
            "SELECT d.attempt, r.criterion_index, r.evidence_id
             FROM delegation_receipts r
             JOIN task_delegations d USING (project_id, task_id, slot)
             WHERE r.project_id = ?1 AND r.task_id = ?2 AND r.slot = ?3 AND d.state = 'verified'
             ORDER BY r.criterion_index",
        )?;
        let rows = stmt
            .query_map(params![project_id, task_id, slot], |row| {
                Ok(DelegationReceipt {
                    attempt: row.get(0)?,
                    criterion_index: row.get(1)?,
                    evidence_id: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Attach only already retained verified evidence, in the same commit as
    /// the checkpoint history, task version and checkpoint event.
    pub fn save_checkpoint_with_evidence(
        &mut self,
        request: CheckpointEvidenceRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CheckpointVersion, StorageError> {
        let CheckpointEvidenceRequest {
            project_id,
            task_id,
            expected_task_version,
            step,
            state,
            slots,
        } = request;
        require_evidence_schema(&self.conn)?;
        if slots.is_empty() || slots.len() > MAX_CHECKPOINT_DELEGATION_LINKS {
            return Err(StorageError::InvalidInput("checkpoint_link_count".into()));
        }
        let mut seen = HashSet::with_capacity(slots.len());
        for &slot in slots {
            validate_slot(slot)?;
            if !seen.insert(slot) {
                return Err(StorageError::InvalidInput(
                    "checkpoint_link_duplicate".into(),
                ));
            }
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, project_id, task_id)?;
        if task.version != expected_task_version {
            return Err(StorageError::VersionConflict {
                task_id: task_id.into(),
                expected: expected_task_version,
                found: task.version,
            });
        }
        {
            let mut verified = tx.prepare(
                "SELECT EXISTS (
                     SELECT 1 FROM task_delegations d
                     JOIN delegation_receipts r USING (project_id, task_id, slot)
                     WHERE d.project_id = ?1 AND d.task_id = ?2 AND d.slot = ?3
                       AND d.state = 'verified'
                 )",
            )?;
            for &slot in slots {
                if !verified.query_row(params![project_id, task_id, slot], |row| {
                    row.get::<_, bool>(0)
                })? {
                    return Err(StorageError::InvalidInput(
                        "checkpoint_link_unverified".into(),
                    ));
                }
            }
        }
        let (checkpoint, _, version) = save_checkpoint_tx(
            &tx, project_id, task_id, &task, step, state, clock, redactor,
        )?;
        for &slot in slots {
            let count = tx.execute(
                "INSERT INTO checkpoint_delegation_links
                    (project_id, task_id, checkpoint_version, slot) VALUES (?1, ?2, ?3, ?4)",
                params![project_id, task_id, version, slot],
            )?;
            if count != 1 {
                return Err(StorageError::InvalidInput(
                    "checkpoint_link_not_persisted".into(),
                ));
            }
        }
        let version = u32::try_from(version)
            .map_err(|_| StorageError::InvalidStoredValue("checkpoint_version".into()))?;
        tx.commit()?;
        Ok(CheckpointVersion {
            project_id: checkpoint.project_id,
            task_id: checkpoint.task_id,
            version,
            step: checkpoint.step,
            state: checkpoint.state,
            event_seq: checkpoint.event_seq,
            created_at: checkpoint.updated_at,
        })
    }

    /// Read one exact historical version; an ordinary checkpoint has no links.
    /// This path only reads SQLite and neither verifies nor dispatches work.
    pub fn checkpoint_with_evidence(
        &self,
        project_id: &str,
        task_id: &str,
        version: u32,
    ) -> Result<Option<LinkedCheckpoint>, StorageError> {
        require_evidence_schema(&self.conn)?;
        let tx = self.conn.unchecked_transaction()?;
        load_task(&tx, project_id, task_id)?;
        let checkpoint = tx
            .query_row(
                "SELECT project_id, task_id, version, step, state_json, event_seq, created_at
             FROM checkpoint_history WHERE project_id = ?1 AND task_id = ?2 AND version = ?3",
                params![project_id, task_id, version],
                map_checkpoint_version,
            )
            .optional()?;
        let Some(checkpoint) = checkpoint else {
            return Ok(None);
        };
        let links = {
            let mut stmt = tx.prepare(
                "SELECT l.slot, d.attempt FROM checkpoint_delegation_links l
                 JOIN task_delegations d USING (project_id, task_id, slot)
                 WHERE l.project_id = ?1 AND l.task_id = ?2 AND l.checkpoint_version = ?3
                 ORDER BY l.slot",
            )?;
            stmt.query_map(params![project_id, task_id, version], |row| {
                Ok(CheckpointDelegationLink {
                    slot: row.get(0)?,
                    attempt: row.get(1)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?
        };
        tx.commit()?;
        Ok(Some(LinkedCheckpoint { checkpoint, links }))
    }
}
