//! Durable competing-write candidate ledger, open conflict blocking and the
//! effect-journal boundary for explicit single-candidate promotion.

use std::num::NonZeroU32;

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::db::{Database, JournalEntry, JournalState, insert_event_tx, load_task};
use crate::delegation::{DelegationFence, require_fence};
use crate::error::StorageError;
use crate::orchestrator::table_exists;

/// Maximum retained candidates in one open conflict group.
pub const MAX_CONFLICT_CANDIDATES: usize = 16;
const CONFLICT_SCHEMA_REASON: &str = "competing_writes_schema";

pub(crate) fn require_conflict_schema(conn: &Connection) -> Result<(), StorageError> {
    if table_exists(conn, "write_candidates")? && table_exists(conn, "write_conflicts")? {
        Ok(())
    } else {
        Err(StorageError::InvalidInput(CONFLICT_SCHEMA_REASON.into()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteConflictState {
    Open,
    Resolved,
    Discarded,
}

impl WriteConflictState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Resolved => "resolved",
            Self::Discarded => "discarded",
        }
    }

    fn parse(value: &str) -> Result<Self, StorageError> {
        match value {
            "open" => Ok(Self::Open),
            "resolved" => Ok(Self::Resolved),
            "discarded" => Ok(Self::Discarded),
            _ => Err(StorageError::InvalidStoredValue(
                "write conflict state".into(),
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteCandidate {
    pub project_id: String,
    pub task_id: String,
    pub attempt: u32,
    pub candidate: String,
    pub write_target: String,
    pub base_revision: String,
    pub writer_id: String,
    pub intended_scope: String,
    pub artifact_reference: String,
    pub integrity: String,
    pub evidence_id: NonZeroU32,
    pub verified: bool,
    pub merge_ready: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteConflict {
    pub project_id: String,
    pub task_id: String,
    pub attempt: u32,
    pub write_target: String,
    pub base_revision: String,
    pub state: WriteConflictState,
    pub created_at: i64,
    pub resolved_at: Option<i64>,
    pub resolved_by: Option<String>,
    pub promoted_candidate: Option<String>,
    pub candidates: Vec<WriteCandidate>,
}

pub struct WriteCandidateInput<'a> {
    pub fence: DelegationFence<'a>,
    pub candidate: &'a str,
    pub write_target: &'a str,
    pub base_revision: &'a str,
    pub writer_id: &'a str,
    pub intended_scope: &'a str,
    pub artifact_reference: &'a str,
    pub integrity: &'a str,
    pub evidence_id: NonZeroU32,
    pub verified: bool,
    pub merge_ready: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct ConflictPromotionDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_task_version: u32,
    pub attempt: u32,
    pub write_target: &'a str,
    pub base_revision: &'a str,
    pub candidate: &'a str,
    pub actor: &'a str,
}

#[derive(Debug, Clone, Copy)]
pub struct DiscardConflictRequest<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_task_version: u32,
    pub attempt: u32,
    pub write_target: &'a str,
    pub base_revision: &'a str,
    pub actor: &'a str,
}

/// Deterministic idempotency key for one explicit candidate promotion.
pub fn conflict_promotion_idem_key(
    project_id: &str,
    task_id: &str,
    attempt: u32,
    write_target: &str,
    base_revision: &str,
    candidate: &str,
) -> String {
    format!(
        "conflict-promotion:{}:{}:a{}:{}:{}:{}",
        key_part(project_id),
        key_part(task_id),
        attempt,
        key_part(write_target),
        key_part(base_revision),
        key_part(candidate)
    )
}

/// Deterministic, project/task-scoped effect identifier for one promotion.
pub fn conflict_promotion_effect_id(
    attempt: u32,
    write_target: &str,
    base_revision: &str,
    candidate: &str,
) -> String {
    format!(
        "conflict_promotion:a{}:{}:{}:{}",
        attempt,
        key_part(write_target),
        key_part(base_revision),
        key_part(candidate)
    )
}

fn key_part(value: &str) -> String {
    format!("{}={value}", value.len())
}

/// Read-only guard used by claim/finish/admission paths, covering write and
/// non-write result conflicts; false before schema 9.
pub(crate) fn open_conflict_exists(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<bool, StorageError> {
    if crate::arbitration::open_result_conflict_exists(conn, project_id, task_id)? {
        return Ok(true);
    }
    if !table_exists(conn, "write_conflicts")? {
        return Ok(false);
    }
    Ok(conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM write_conflicts
            WHERE project_id = ?1 AND task_id = ?2 AND state = 'open'
        )",
        params![project_id, task_id],
        |row| row.get(0),
    )?)
}

/// True when one dispatched promotion journal row exists for the task and no
/// non-promotion dispatched effect is pending. Recovery uses this narrow gate
/// to reconcile an in-flight promotion without replaying unrelated effects.
pub(crate) fn pending_promotion_only(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<bool, StorageError> {
    if !table_exists(conn, "write_conflicts")? {
        return Ok(false);
    }
    let mut stmt = conn.prepare(
        "SELECT idem_key, effect_id, project_id, task_id, payload_json FROM journal
         WHERE project_id = ?1 AND task_id = ?2 AND state = 'dispatched'",
    )?;
    let rows = stmt
        .query_map(params![project_id, task_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut promotion = false;
    for (idem_key, effect_id, row_project, row_task, payload_json) in rows {
        let Ok(payload) = serde_json::from_str::<Value>(&payload_json) else {
            return Ok(false);
        };
        if is_promotion_payload(&payload) {
            let Ok(Some(fields)) =
                promotion_fields(&row_project, &row_task, &idem_key, &effect_id, &payload)
            else {
                return Ok(false);
            };
            if candidate_for_promotion(conn, &row_project, &row_task, &fields, &payload)?.is_none()
            {
                return Ok(false);
            }
            promotion = true;
        } else {
            return Ok(false);
        }
    }
    Ok(promotion)
}

fn is_promotion_payload(payload: &Value) -> bool {
    payload.get("kind").and_then(Value::as_str) == Some("conflict_promotion")
}

struct PromotionFields<'a> {
    attempt: u32,
    write_target: &'a str,
    base_revision: &'a str,
    candidate: &'a str,
    actor: &'a str,
}

fn promotion_fields<'a>(
    project_id: &str,
    task_id: &str,
    idem_key: &str,
    effect_id: &str,
    payload: &'a Value,
) -> Result<Option<PromotionFields<'a>>, StorageError> {
    if !is_promotion_payload(payload) {
        return Ok(None);
    }
    let mismatch = || StorageError::JournalConflict {
        idem_key: idem_key.to_string(),
    };
    if payload_str(payload, "project_id")? != project_id
        || payload_str(payload, "task_id")? != task_id
    {
        return Err(mismatch());
    }
    let attempt = payload
        .get("attempt")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| StorageError::InvalidStoredValue("conflict attempt".into()))?;
    let write_target = payload_str(payload, "write_target")?;
    let base_revision = payload_str(payload, "base_revision")?;
    let candidate = payload_str(payload, "candidate")?;
    let actor = payload_str(payload, "actor")?;
    validate_path_value(write_target, 160, "conflict_target")?;
    validate_token_value(base_revision, "conflict_base_revision")?;
    validate_token_value(candidate, "conflict_candidate")?;
    validate_token_value(actor, "conflict_actor")?;
    if conflict_promotion_idem_key(
        project_id,
        task_id,
        attempt,
        write_target,
        base_revision,
        candidate,
    ) != idem_key
        || conflict_promotion_effect_id(attempt, write_target, base_revision, candidate)
            != effect_id
    {
        return Err(mismatch());
    }
    Ok(Some(PromotionFields {
        attempt,
        write_target,
        base_revision,
        candidate,
        actor,
    }))
}

pub(crate) fn resolve_promotion_tx(
    tx: &Transaction<'_>,
    project_id: &str,
    task_id: &str,
    idem_key: &str,
    effect_id: &str,
    payload: &Value,
    now: i64,
) -> Result<(), StorageError> {
    let Some(fields) = promotion_fields(project_id, task_id, idem_key, effect_id, payload)? else {
        return Ok(());
    };
    let Some(candidate) = candidate_for_promotion(tx, project_id, task_id, &fields, payload)?
    else {
        return Err(StorageError::Conflict("conflict_candidate_missing"));
    };
    let changed = tx.execute(
        "UPDATE write_conflicts
         SET state = 'resolved', resolved_at = ?1, resolved_by = ?2, promoted_candidate = ?3
         WHERE project_id = ?4 AND task_id = ?5 AND attempt = ?6
           AND write_target = ?7 AND base_revision = ?8 AND state = 'open'",
        params![
            now,
            fields.actor,
            candidate.candidate,
            project_id,
            task_id,
            i64::from(fields.attempt),
            fields.write_target,
            fields.base_revision
        ],
    )?;
    if changed == 1 {
        return Ok(());
    }
    let existing: Option<(String, Option<String>)> = tx
        .query_row(
            "SELECT state, promoted_candidate FROM write_conflicts
             WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3
               AND write_target = ?4 AND base_revision = ?5",
            params![
                project_id,
                task_id,
                i64::from(fields.attempt),
                fields.write_target,
                fields.base_revision
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    match existing {
        Some((state, Some(promoted))) if state == "resolved" && promoted == fields.candidate => {
            Ok(())
        }
        _ => Err(StorageError::Conflict("conflict_closed")),
    }
}

fn candidate_for_promotion(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    fields: &PromotionFields<'_>,
    payload: &Value,
) -> Result<Option<WriteCandidate>, StorageError> {
    let candidate = load_candidate(conn, project_id, task_id, fields.candidate)?;
    Ok(candidate.filter(|candidate| {
        candidate.attempt == fields.attempt
            && candidate.write_target == fields.write_target
            && candidate.base_revision == fields.base_revision
            && candidate.verified
            && candidate.merge_ready
            && payload.get("writer_id").and_then(Value::as_str)
                == Some(candidate.writer_id.as_str())
            && payload.get("intended_scope").and_then(Value::as_str)
                == Some(candidate.intended_scope.as_str())
            && payload.get("artifact_reference").and_then(Value::as_str)
                == Some(candidate.artifact_reference.as_str())
            && payload.get("integrity").and_then(Value::as_str)
                == Some(candidate.integrity.as_str())
            && payload.get("evidence_id").and_then(Value::as_u64)
                == Some(u64::from(candidate.evidence_id.get()))
    }))
}

fn payload_str<'a>(payload: &'a Value, field: &str) -> Result<&'a str, StorageError> {
    payload
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| StorageError::InvalidStoredValue(format!("conflict {field}")))
}

impl Database {
    pub fn register_write_candidate(
        &mut self,
        input: WriteCandidateInput<'_>,
        clock: &dyn Clock,
    ) -> Result<WriteCandidate, StorageError> {
        require_conflict_schema(&self.conn)?;
        validate_token_value(input.candidate, "conflict_candidate")?;
        validate_path_value(input.write_target, 160, "conflict_target")?;
        validate_token_value(input.base_revision, "conflict_base_revision")?;
        validate_token_value(input.writer_id, "conflict_writer")?;
        validate_path_value(input.intended_scope, 160, "conflict_intended_scope")?;
        validate_path_value(input.artifact_reference, 256, "conflict_artifact_reference")?;
        validate_token_value(input.integrity, "conflict_integrity")?;
        if !input.verified {
            return Err(StorageError::Conflict("conflict_unverified"));
        }
        if !input.merge_ready {
            return Err(StorageError::Conflict("conflict_not_merge_ready"));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = clock.now_unix_seconds();
        let task = require_fence(&tx, input.fence, now)?;
        let attempt = i64::from(task.attempt);
        let duplicate: bool = tx.query_row(
            "SELECT EXISTS (
                SELECT 1 FROM write_candidates
                WHERE project_id = ?1 AND task_id = ?2 AND candidate = ?3
            )",
            params![
                input.fence.project_id(),
                input.fence.task_id(),
                input.candidate
            ],
            |row| row.get(0),
        )?;
        if duplicate {
            return Err(StorageError::Conflict("conflict_duplicate_candidate"));
        }
        let bases: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT DISTINCT base_revision FROM write_candidates
                 WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3
                   AND write_target = ?4",
            )?;
            stmt.query_map(
                params![
                    input.fence.project_id(),
                    input.fence.task_id(),
                    attempt,
                    input.write_target
                ],
                |row| row.get(0),
            )?
            .collect::<Result<Vec<_>, _>>()?
        };
        if bases.iter().any(|base| base != input.base_revision) {
            return Err(StorageError::Conflict("conflict_base_mismatch"));
        }
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM write_candidates
             WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3
               AND write_target = ?4 AND base_revision = ?5",
            params![
                input.fence.project_id(),
                input.fence.task_id(),
                attempt,
                input.write_target,
                input.base_revision
            ],
            |row| row.get(0),
        )?;
        if usize::try_from(count).unwrap_or(usize::MAX) >= MAX_CONFLICT_CANDIDATES {
            return Err(StorageError::Conflict("conflict_candidate_count"));
        }
        let existing_state: Option<String> = tx
            .query_row(
                "SELECT state FROM write_conflicts
                 WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3
                   AND write_target = ?4 AND base_revision = ?5",
                params![
                    input.fence.project_id(),
                    input.fence.task_id(),
                    attempt,
                    input.write_target,
                    input.base_revision
                ],
                |row| row.get(0),
            )
            .optional()?;
        if existing_state.is_some_and(|state| state != "open") {
            return Err(StorageError::Conflict("conflict_closed"));
        }
        let evidence_valid: bool = tx.query_row(
            "SELECT EXISTS (
                SELECT 1 FROM delegation_receipts r
                JOIN task_delegations d
                  ON d.project_id = r.project_id AND d.task_id = r.task_id AND d.slot = r.slot
                WHERE r.project_id = ?1 AND r.task_id = ?2 AND r.evidence_id = ?3
                  AND d.state = 'verified'
            )",
            params![
                input.fence.project_id(),
                input.fence.task_id(),
                input.evidence_id.get()
            ],
            |row| row.get(0),
        )?;
        if !evidence_valid {
            return Err(StorageError::Conflict("conflict_evidence_missing"));
        }
        tx.execute(
            "INSERT INTO write_candidates
                (project_id, task_id, attempt, candidate, write_target, base_revision,
                 writer_id, intended_scope, artifact_reference, integrity, evidence_id,
                 verified, merge_ready, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 1, 1, ?12)",
            params![
                input.fence.project_id(),
                input.fence.task_id(),
                attempt,
                input.candidate,
                input.write_target,
                input.base_revision,
                input.writer_id,
                input.intended_scope,
                input.artifact_reference,
                input.integrity,
                input.evidence_id.get(),
                now
            ],
        )?;
        if count >= 1 {
            tx.execute(
                "INSERT INTO write_conflicts
                    (project_id, task_id, attempt, write_target, base_revision, state, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'open', ?6)
                 ON CONFLICT (project_id, task_id, attempt, write_target, base_revision) DO NOTHING",
                params![
                    input.fence.project_id(),
                    input.fence.task_id(),
                    attempt,
                    input.write_target,
                    input.base_revision,
                    now
                ],
            )?;
        }
        let candidate = load_candidate(
            &tx,
            input.fence.project_id(),
            input.fence.task_id(),
            input.candidate,
        )?
        .ok_or_else(|| StorageError::InvalidStoredValue("write candidate".into()))?;
        tx.commit()?;
        Ok(candidate)
    }

    pub fn list_write_candidates(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<WriteCandidate>, StorageError> {
        require_conflict_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        list_candidates(&self.conn, project_id, task_id)
    }

    pub fn list_write_conflicts(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<WriteConflict>, StorageError> {
        require_conflict_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        let keys: Vec<(i64, String, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT attempt, write_target, base_revision FROM write_conflicts
                 WHERE project_id = ?1 AND task_id = ?2
                 ORDER BY attempt ASC, write_target ASC, base_revision ASC",
            )?;
            stmt.query_map(params![project_id, task_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
        };
        let mut conflicts = Vec::with_capacity(keys.len());
        for (attempt, write_target, base_revision) in keys {
            let conflict = load_conflict(
                &self.conn,
                project_id,
                task_id,
                attempt as u32,
                &write_target,
                &base_revision,
            )?
            .ok_or_else(|| StorageError::InvalidStoredValue("write conflict".into()))?;
            conflicts.push(conflict);
        }
        Ok(conflicts)
    }

    pub fn has_open_conflict(&self, project_id: &str, task_id: &str) -> Result<bool, StorageError> {
        require_conflict_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        open_conflict_exists(&self.conn, project_id, task_id)
    }

    /// True when the task has a dispatched promotion journal row and no other
    /// dispatched effect; recovery uses it to reconcile the promotion first.
    pub fn pending_conflict_promotion(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<bool, StorageError> {
        require_conflict_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        pending_promotion_only(&self.conn, project_id, task_id)
    }

    /// Persist promotion intent in the WP01 effect journal. This validates the
    /// current task version, open conflict, candidate membership and base; it
    /// never chooses a winner beyond the single requested candidate.
    pub fn begin_conflict_promotion(
        &mut self,
        draft: ConflictPromotionDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<JournalEntry, StorageError> {
        require_conflict_schema(&self.conn)?;
        validate_path_value(draft.write_target, 160, "conflict_target")?;
        validate_token_value(draft.base_revision, "conflict_base_revision")?;
        validate_token_value(draft.candidate, "conflict_candidate")?;
        validate_token_value(draft.actor, "conflict_actor")?;
        if draft.attempt == 0 {
            return Err(StorageError::Conflict("conflict_not_found"));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        crate::emergency_stop::require_task_emergency_clear(&tx, draft.project_id, draft.task_id)?;
        let task = load_task(&tx, draft.project_id, draft.task_id)?;
        if task.version != draft.expected_task_version {
            return Err(StorageError::VersionConflict {
                task_id: draft.task_id.to_string(),
                expected: draft.expected_task_version,
                found: task.version,
            });
        }
        if task.status.is_terminal()
            || matches!(
                task.status,
                impkeeper_core::task::TaskStatus::Draft
                    | impkeeper_core::task::TaskStatus::Reconciling
            )
        {
            return Err(StorageError::Conflict("conflict_task_state"));
        }
        let group: Option<(String, String)> = tx
            .query_row(
                "SELECT base_revision, state FROM write_conflicts
                 WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3
                   AND write_target = ?4",
                params![
                    draft.project_id,
                    draft.task_id,
                    i64::from(draft.attempt),
                    draft.write_target
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((stored_base, state)) = group else {
            return Err(StorageError::Conflict("conflict_not_found"));
        };
        if stored_base != draft.base_revision {
            return Err(StorageError::Conflict("conflict_base_mismatch"));
        }
        if state != "open" {
            return Err(StorageError::Conflict("conflict_closed"));
        }
        let candidate = load_candidate(&tx, draft.project_id, draft.task_id, draft.candidate)?
            .ok_or_else(|| StorageError::Conflict("conflict_candidate_missing"))?;
        if candidate.attempt != draft.attempt
            || candidate.write_target != draft.write_target
            || candidate.base_revision != draft.base_revision
        {
            return Err(StorageError::Conflict("conflict_candidate_missing"));
        }
        let idem_key = conflict_promotion_idem_key(
            draft.project_id,
            draft.task_id,
            draft.attempt,
            draft.write_target,
            draft.base_revision,
            draft.candidate,
        );
        let effect_id = conflict_promotion_effect_id(
            draft.attempt,
            draft.write_target,
            draft.base_revision,
            draft.candidate,
        );
        if let Some(existing) = load_journal_tx(&tx, &idem_key)? {
            if existing.project_id != draft.project_id
                || existing.task_id != draft.task_id
                || existing.effect_id != effect_id
            {
                return Err(StorageError::JournalConflict { idem_key });
            }
            let existing_fields = promotion_fields(
                &existing.project_id,
                &existing.task_id,
                &existing.idem_key,
                &existing.effect_id,
                &existing.payload,
            )?
            .ok_or_else(|| StorageError::JournalConflict {
                idem_key: idem_key.clone(),
            })?;
            if existing_fields.attempt != draft.attempt
                || existing_fields.write_target != draft.write_target
                || existing_fields.base_revision != draft.base_revision
                || existing_fields.candidate != draft.candidate
                || existing_fields.actor != draft.actor
            {
                return Err(StorageError::JournalConflict { idem_key });
            }
            if candidate_for_promotion(
                &tx,
                draft.project_id,
                draft.task_id,
                &existing_fields,
                &existing.payload,
            )?
            .is_none()
            {
                return Err(StorageError::JournalConflict { idem_key });
            }
            return match existing.state {
                JournalState::Prepared | JournalState::Dispatched => {
                    tx.commit()?;
                    Ok(existing)
                }
                _ => Err(StorageError::Conflict("conflict_closed")),
            };
        }
        let pending: bool = {
            let mut stmt = tx.prepare(
                "SELECT idem_key, effect_id, project_id, task_id, payload_json FROM journal
                 WHERE project_id = ?1 AND task_id = ?2
                   AND state IN ('prepared', 'dispatched', 'uncertain')",
            )?;
            let rows = stmt
                .query_map(params![draft.project_id, draft.task_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut found = false;
            for (row_idem, row_effect, row_project, row_task, payload_json) in rows {
                let payload: Value = serde_json::from_str(&payload_json)?;
                let Ok(Some(fields)) =
                    promotion_fields(&row_project, &row_task, &row_idem, &row_effect, &payload)
                else {
                    continue;
                };
                if fields.attempt == draft.attempt
                    && fields.write_target == draft.write_target
                    && fields.base_revision == draft.base_revision
                {
                    found = true;
                    break;
                }
            }
            found
        };
        if pending {
            return Err(StorageError::Conflict("conflict_promotion_pending"));
        }
        let existing_effect: Option<String> = tx
            .query_row(
                "SELECT idem_key FROM journal
                 WHERE project_id = ?1 AND task_id = ?2 AND effect_id = ?3",
                params![draft.project_id, draft.task_id, effect_id],
                |row| row.get(0),
            )
            .optional()?;
        if existing_effect.is_some_and(|existing| existing != idem_key) {
            return Err(StorageError::JournalConflict { idem_key });
        }
        let payload = json!({
            "kind": "conflict_promotion",
            "project_id": draft.project_id,
            "task_id": draft.task_id,
            "attempt": draft.attempt,
            "write_target": draft.write_target,
            "base_revision": draft.base_revision,
            "candidate": draft.candidate,
            "actor": draft.actor,
            "writer_id": candidate.writer_id,
            "intended_scope": candidate.intended_scope,
            "artifact_reference": candidate.artifact_reference,
            "integrity": candidate.integrity,
            "evidence_id": candidate.evidence_id.get(),
        });
        let redacted = redactor.redact(&payload)?;
        if redacted != payload {
            return Err(StorageError::Conflict("conflict_redaction"));
        }
        crate::fork::require_effect_not_executed(&tx, draft.project_id, draft.task_id, &redacted)?;
        let payload_json = serde_json::to_string(&redacted)?;
        let now = clock.now_unix_seconds();
        tx.execute(
            "INSERT INTO journal
                (idem_key, task_id, project_id, effect_id, state, payload_json,
                 receipt_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'prepared', ?5, NULL, ?6)",
            params![
                idem_key,
                draft.task_id,
                draft.project_id,
                effect_id,
                payload_json,
                now
            ],
        )?;
        insert_event_tx(
            &tx,
            draft.project_id,
            draft.task_id,
            impkeeper_core::event::EventType::EffectPrepared,
            json!({"idem_key": idem_key, "effect_id": effect_id}),
            task.version,
            now,
            redactor,
        )?;
        tx.commit()?;
        Ok(JournalEntry {
            idem_key,
            task_id: draft.task_id.to_string(),
            project_id: draft.project_id.to_string(),
            effect_id,
            state: JournalState::Prepared,
            payload: redacted,
            receipt: None,
            updated_at: now,
        })
    }

    /// Explicit trusted-host rejection of a conflict without deleting any
    /// candidate. Requires the current task version and no pending promotion.
    pub fn discard_write_conflict(
        &mut self,
        request: DiscardConflictRequest<'_>,
        clock: &dyn Clock,
    ) -> Result<WriteConflict, StorageError> {
        require_conflict_schema(&self.conn)?;
        validate_path_value(request.write_target, 160, "conflict_target")?;
        validate_token_value(request.base_revision, "conflict_base_revision")?;
        validate_token_value(request.actor, "conflict_actor")?;
        if request.attempt == 0 {
            return Err(StorageError::Conflict("conflict_not_found"));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, request.project_id, request.task_id)?;
        if task.version != request.expected_task_version {
            return Err(StorageError::VersionConflict {
                task_id: request.task_id.to_string(),
                expected: request.expected_task_version,
                found: task.version,
            });
        }
        let group: Option<(String, String)> = tx
            .query_row(
                "SELECT base_revision, state FROM write_conflicts
                 WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3
                   AND write_target = ?4",
                params![
                    request.project_id,
                    request.task_id,
                    i64::from(request.attempt),
                    request.write_target
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((stored_base, state)) = group else {
            return Err(StorageError::Conflict("conflict_not_found"));
        };
        if stored_base != request.base_revision {
            return Err(StorageError::Conflict("conflict_base_mismatch"));
        }
        if state != "open" {
            return Err(StorageError::Conflict("conflict_closed"));
        }
        let pending: bool = {
            let mut stmt = tx.prepare(
                "SELECT idem_key, effect_id, project_id, task_id, payload_json FROM journal
                 WHERE project_id = ?1 AND task_id = ?2
                   AND state IN ('prepared', 'dispatched', 'uncertain')",
            )?;
            let rows = stmt
                .query_map(params![request.project_id, request.task_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut found = false;
            for (row_idem, row_effect, row_project, row_task, payload_json) in rows {
                let Ok(payload) = serde_json::from_str::<Value>(&payload_json) else {
                    continue;
                };
                let Ok(Some(fields)) =
                    promotion_fields(&row_project, &row_task, &row_idem, &row_effect, &payload)
                else {
                    continue;
                };
                if fields.attempt == request.attempt
                    && fields.write_target == request.write_target
                    && fields.base_revision == request.base_revision
                {
                    found = true;
                    break;
                }
            }
            found
        };
        if pending {
            return Err(StorageError::Conflict("conflict_promotion_pending"));
        }
        let now = clock.now_unix_seconds();
        let changed = tx.execute(
            "UPDATE write_conflicts
             SET state = 'discarded', resolved_at = ?1, resolved_by = ?2,
                 promoted_candidate = NULL
             WHERE project_id = ?3 AND task_id = ?4 AND attempt = ?5
               AND write_target = ?6 AND base_revision = ?7 AND state = 'open'",
            params![
                now,
                request.actor,
                request.project_id,
                request.task_id,
                i64::from(request.attempt),
                request.write_target,
                request.base_revision
            ],
        )?;
        if changed != 1 {
            return Err(StorageError::Conflict("conflict_closed"));
        }
        let conflict = load_conflict(
            &tx,
            request.project_id,
            request.task_id,
            request.attempt,
            request.write_target,
            request.base_revision,
        )?
        .ok_or_else(|| StorageError::InvalidStoredValue("write conflict".into()))?;
        tx.commit()?;
        Ok(conflict)
    }
}

pub(crate) fn validate_token_value(value: &str, reason: &'static str) -> Result<(), StorageError> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':'))
    {
        return Err(StorageError::Conflict(reason));
    }
    Ok(())
}

pub(crate) fn validate_path_value(
    value: &str,
    max: usize,
    reason: &'static str,
) -> Result<(), StorageError> {
    if value.is_empty()
        || value.len() > max
        || value.starts_with('/')
        || value.chars().any(char::is_control)
        || !value.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
        })
    {
        return Err(StorageError::Conflict(reason));
    }
    Ok(())
}

fn map_candidate_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WriteCandidate> {
    let attempt: i64 = row.get(2)?;
    let evidence_id: i64 = row.get(10)?;
    let verified: bool = row.get(11)?;
    let merge_ready: bool = row.get(12)?;
    Ok(WriteCandidate {
        project_id: row.get(0)?,
        task_id: row.get(1)?,
        attempt: attempt as u32,
        candidate: row.get(3)?,
        write_target: row.get(4)?,
        base_revision: row.get(5)?,
        writer_id: row.get(6)?,
        intended_scope: row.get(7)?,
        artifact_reference: row.get(8)?,
        integrity: row.get(9)?,
        evidence_id: u32::try_from(evidence_id)
            .ok()
            .and_then(NonZeroU32::new)
            .ok_or_else(|| rusqlite::Error::IntegralValueOutOfRange(10, evidence_id))?,
        verified,
        merge_ready,
        created_at: row.get(13)?,
    })
}

const CANDIDATE_COLUMNS: &str = "project_id, task_id, attempt, candidate, write_target,
    base_revision, writer_id, intended_scope, artifact_reference, integrity, evidence_id,
    verified, merge_ready, created_at";

fn load_candidate(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    candidate: &str,
) -> Result<Option<WriteCandidate>, StorageError> {
    let sql = format!(
        "SELECT {CANDIDATE_COLUMNS} FROM write_candidates
         WHERE project_id = ?1 AND task_id = ?2 AND candidate = ?3"
    );
    Ok(conn
        .query_row(
            &sql,
            params![project_id, task_id, candidate],
            map_candidate_row,
        )
        .optional()?)
}

fn list_candidates(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Vec<WriteCandidate>, StorageError> {
    let sql = format!(
        "SELECT {CANDIDATE_COLUMNS} FROM write_candidates
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY attempt ASC, write_target ASC, base_revision ASC, created_at ASC, candidate ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(params![project_id, task_id], map_candidate_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn load_conflict(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    attempt: u32,
    write_target: &str,
    base_revision: &str,
) -> Result<Option<WriteConflict>, StorageError> {
    type ConflictRow = (
        i64,
        String,
        i64,
        Option<i64>,
        Option<String>,
        Option<String>,
    );
    let row: Option<ConflictRow> = conn
        .query_row(
            "SELECT attempt, state, created_at, resolved_at, resolved_by, promoted_candidate
             FROM write_conflicts
             WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3
               AND write_target = ?4 AND base_revision = ?5",
            params![
                project_id,
                task_id,
                i64::from(attempt),
                write_target,
                base_revision
            ],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .optional()?;
    let Some((stored_attempt, state, created_at, resolved_at, resolved_by, promoted_candidate)) =
        row
    else {
        return Ok(None);
    };
    let candidates = {
        let sql = format!(
            "SELECT {CANDIDATE_COLUMNS} FROM write_candidates
             WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3
               AND write_target = ?4 AND base_revision = ?5
             ORDER BY created_at ASC, candidate ASC"
        );
        let mut stmt = conn.prepare(&sql)?;
        stmt.query_map(
            params![
                project_id,
                task_id,
                stored_attempt,
                write_target,
                base_revision
            ],
            map_candidate_row,
        )?
        .collect::<Result<Vec<_>, _>>()?
    };
    Ok(Some(WriteConflict {
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        attempt: stored_attempt as u32,
        write_target: write_target.to_string(),
        base_revision: base_revision.to_string(),
        state: WriteConflictState::parse(&state)?,
        created_at,
        resolved_at,
        resolved_by,
        promoted_candidate,
        candidates,
    }))
}

fn load_journal_tx(
    conn: &Connection,
    idem_key: &str,
) -> Result<Option<JournalEntry>, StorageError> {
    let row = conn
        .query_row(
            "SELECT idem_key, task_id, project_id, effect_id, state,
                    payload_json, receipt_json, updated_at
             FROM journal WHERE idem_key = ?1",
            params![idem_key],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, i64>(7)?,
                ))
            },
        )
        .optional()?;
    let Some((
        idem_key,
        task_id,
        project_id,
        effect_id,
        state,
        payload_json,
        receipt_json,
        updated_at,
    )) = row
    else {
        return Ok(None);
    };
    Ok(Some(JournalEntry {
        idem_key,
        task_id,
        project_id,
        effect_id,
        state: parse_journal_state(&state)?,
        payload: serde_json::from_str(&payload_json)?,
        receipt: receipt_json
            .map(|json| serde_json::from_str(&json))
            .transpose()?,
        updated_at,
    }))
}

fn parse_journal_state(state: &str) -> Result<JournalState, StorageError> {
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
