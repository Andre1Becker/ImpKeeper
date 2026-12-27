//! Durable non-write result candidates and explicit conflict selection
//! (Round 22 Q277, ADR 0180). Candidates are never counted as votes.

use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::ops::RangeInclusive;

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::conflicts::{MAX_CONFLICT_CANDIDATES, validate_path_value, validate_token_value};
use crate::db::{Database, load_task};
use crate::delegation::{DelegationFence, require_fence};
use crate::error::StorageError;
use crate::orchestrator::table_exists;

const SCHEMA_REASON: &str = "result_arbitration_schema";

/// Host-declared strength of a candidate's verified evidence, weakest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultEvidenceClass {
    Claim,
    Source,
    Check,
}

impl ResultEvidenceClass {
    fn as_str(self) -> &'static str {
        match self {
            Self::Claim => "claim",
            Self::Source => "source",
            Self::Check => "check",
        }
    }

    fn parse(value: &str) -> Result<Self, StorageError> {
        match value {
            "claim" => Ok(Self::Claim),
            "source" => Ok(Self::Source),
            "check" => Ok(Self::Check),
            _ => Err(StorageError::InvalidStoredValue(
                "result evidence class".into(),
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultCandidate {
    pub candidate: String,
    pub producer_id: String,
    pub result_digest: String,
    pub artifact_reference: String,
    pub evidence_id: NonZeroU32,
    pub evidence_class: ResultEvidenceClass,
    pub created_at: i64,
}

/// One group of differing results. `method` is `None` while the conflict is open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultConflict {
    pub project_id: String,
    pub task_id: String,
    pub attempt: u32,
    pub subject: String,
    pub created_at: i64,
    pub resolved_at: Option<i64>,
    pub method: Option<String>,
    pub resolved_by: Option<String>,
    pub selected_candidate: Option<String>,
    pub review_evidence_id: Option<NonZeroU32>,
    /// A differing candidate did not fit the limit: only the owner may decide.
    pub overflowed: bool,
    pub candidates: Vec<ResultCandidate>,
}

impl ResultConflict {
    pub fn is_open(&self) -> bool {
        self.method.is_none()
    }
}

pub struct ResultCandidateInput<'a> {
    pub fence: DelegationFence<'a>,
    pub subject: &'a str,
    pub candidate: &'a str,
    pub producer_id: &'a str,
    pub result_digest: &'a str,
    pub artifact_reference: &'a str,
    pub evidence_id: NonZeroU32,
    pub evidence_class: ResultEvidenceClass,
}

/// Binds a decision to the task version and candidate set the decider saw.
#[derive(Debug, Clone, Copy)]
pub struct ResultSelectionRequest<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_task_version: u32,
    pub attempt: u32,
    pub subject: &'a str,
    pub expected_candidates: u32,
}

/// Explicit selection path. `Owner` must be authorized by the caller; use the
/// orchestrator boundary, which checks the exact-scope approval.
#[derive(Debug, Clone, Copy)]
pub enum ResultSelection<'a> {
    Evidence {
        actor: &'a str,
    },
    Review {
        reviewer_id: &'a str,
        candidate: &'a str,
        evidence_id: NonZeroU32,
    },
    Owner {
        actor: &'a str,
        candidate: &'a str,
    },
}

fn require_schema(conn: &Connection) -> Result<(), StorageError> {
    if table_exists(conn, "result_candidates")? && table_exists(conn, "result_conflicts")? {
        Ok(())
    } else {
        Err(StorageError::InvalidInput(SCHEMA_REASON.into()))
    }
}

pub(crate) fn open_result_conflict_exists(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<bool, StorageError> {
    if !table_exists(conn, "result_conflicts")? {
        return Ok(false);
    }
    Ok(conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM result_conflicts
            WHERE project_id = ?1 AND task_id = ?2 AND state = 'open'
        )",
        params![project_id, task_id],
        |row| row.get(0),
    )?)
}

/// The verified delegation slots of the given attempts that hold this receipt
/// number. Numbers are not unique across slots, so independence is decided on
/// slots. An unknown receipt is refused.
fn receipt_slots(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    evidence_id: NonZeroU32,
    attempts: RangeInclusive<u32>,
) -> Result<BTreeSet<String>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT r.slot FROM delegation_receipts r
         JOIN task_delegations d
           ON d.project_id = r.project_id AND d.task_id = r.task_id AND d.slot = r.slot
         WHERE r.project_id = ?1 AND r.task_id = ?2 AND r.evidence_id = ?3
           AND d.state = 'verified' AND d.attempt BETWEEN ?4 AND ?5",
    )?;
    let slots = stmt
        .query_map(
            params![
                project_id,
                task_id,
                evidence_id.get(),
                attempts.start(),
                attempts.end()
            ],
            |row| row.get::<_, String>(0),
        )?
        .collect::<Result<BTreeSet<_>, _>>()?;
    if slots.is_empty() {
        Err(StorageError::Conflict("result_evidence_missing"))
    } else {
        Ok(slots)
    }
}

/// A reviewer must have produced none of the task's candidates, and the review
/// receipt must come from a slot that backs none of them.
fn require_independent_review(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    conflict_attempt: u32,
    reviewer_id: &str,
    evidence_id: NonZeroU32,
) -> Result<(), StorageError> {
    let mut stmt = conn.prepare(
        "SELECT attempt, producer_id, evidence_id FROM result_candidates
         WHERE project_id = ?1 AND task_id = ?2",
    )?;
    let produced = stmt
        .query_map(params![project_id, task_id], |row| {
            Ok((
                row.get::<_, u32>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u32>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if produced
        .iter()
        .any(|(_, producer, _)| producer == reviewer_id)
    {
        return Err(StorageError::Conflict("result_review_not_independent"));
    }
    let review = receipt_slots(
        conn,
        project_id,
        task_id,
        evidence_id,
        conflict_attempt..=u32::MAX,
    )?;
    for (attempt, _, used) in produced {
        let used = NonZeroU32::new(used)
            .ok_or_else(|| StorageError::InvalidStoredValue("result evidence".into()))?;
        let slots = receipt_slots(conn, project_id, task_id, used, attempt..=attempt)?;
        if used == evidence_id || !slots.is_disjoint(&review) {
            return Err(StorageError::Conflict("result_review_evidence_reused"));
        }
    }
    Ok(())
}

fn load_candidates(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    attempt: u32,
    subject: &str,
) -> Result<Vec<ResultCandidate>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT candidate, producer_id, result_digest, artifact_reference, evidence_id,
                evidence_class, created_at
         FROM result_candidates
         WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3 AND subject = ?4
         ORDER BY candidate ASC",
    )?;
    let rows = stmt
        .query_map(params![project_id, task_id, attempt, subject], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, u32>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|row| {
            Ok(ResultCandidate {
                candidate: row.0,
                producer_id: row.1,
                result_digest: row.2,
                artifact_reference: row.3,
                evidence_id: NonZeroU32::new(row.4)
                    .ok_or_else(|| StorageError::InvalidStoredValue("result evidence".into()))?,
                evidence_class: ResultEvidenceClass::parse(&row.5)?,
                created_at: row.6,
            })
        })
        .collect()
}

fn load_conflict(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    attempt: u32,
    subject: &str,
) -> Result<Option<ResultConflict>, StorageError> {
    let conflict = conn
        .query_row(
            "SELECT created_at, resolved_at, method, resolved_by, selected_candidate,
                    review_evidence_id, overflowed
             FROM result_conflicts
             WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3 AND subject = ?4",
            params![project_id, task_id, attempt, subject],
            |row| {
                Ok(ResultConflict {
                    project_id: project_id.to_string(),
                    task_id: task_id.to_string(),
                    attempt,
                    subject: subject.to_string(),
                    created_at: row.get(0)?,
                    resolved_at: row.get(1)?,
                    method: row.get(2)?,
                    resolved_by: row.get(3)?,
                    selected_candidate: row.get(4)?,
                    review_evidence_id: row.get::<_, Option<u32>>(5)?.and_then(NonZeroU32::new),
                    overflowed: row.get(6)?,
                    candidates: Vec::new(),
                })
            },
        )
        .optional()?;
    conflict
        .map(|mut conflict| {
            conflict.candidates = load_candidates(conn, project_id, task_id, attempt, subject)?;
            Ok(conflict)
        })
        .transpose()
}

/// The single digest holding a strictly higher evidence class than every rival,
/// backed by a delegation slot no rival uses. Candidate counts are never
/// consulted. `slots` is parallel to `candidates`.
fn select_by_evidence<'a>(
    candidates: &'a [ResultCandidate],
    slots: &[BTreeSet<String>],
) -> Result<&'a ResultCandidate, StorageError> {
    let top = candidates
        .iter()
        .map(|candidate| candidate.evidence_class)
        .max()
        .ok_or_else(|| StorageError::Conflict("result_candidate_missing"))?;
    let mut strongest = candidates
        .iter()
        .filter(|candidate| candidate.evidence_class == top);
    let digest = strongest
        .clone()
        .next()
        .map(|candidate| candidate.result_digest.as_str());
    if strongest.any(|candidate| Some(candidate.result_digest.as_str()) != digest) {
        return Err(StorageError::Conflict("result_evidence_tied"));
    }
    candidates
        .iter()
        .zip(slots)
        .filter(|(candidate, _)| candidate.evidence_class == top)
        .find(|(winner, own)| {
            !candidates.iter().zip(slots).any(|(rival, theirs)| {
                rival.result_digest != winner.result_digest && !own.is_disjoint(theirs)
            })
        })
        .map(|(winner, _)| winner)
        .ok_or_else(|| StorageError::Conflict("result_evidence_shared"))
}

impl Database {
    /// Records one verified non-write result under the worker's live lease. Two
    /// different digests for the same attempt and subject open a conflict. A
    /// differing result beyond the candidate limit is refused, but still opens
    /// the conflict, which then only the owner may decide.
    pub fn register_result_candidate(
        &mut self,
        input: ResultCandidateInput<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(), StorageError> {
        require_schema(&self.conn)?;
        validate_path_value(input.subject, 160, "result_subject")?;
        validate_token_value(input.candidate, "result_candidate")?;
        validate_token_value(input.producer_id, "result_producer")?;
        validate_token_value(input.result_digest, "result_digest")?;
        validate_path_value(input.artifact_reference, 256, "result_artifact_reference")?;
        let identity = json!({
            "subject": input.subject,
            "candidate": input.candidate,
            "producer_id": input.producer_id,
            "result_digest": input.result_digest,
            "artifact_reference": input.artifact_reference,
        });
        if redactor.redact(&identity)? != identity {
            return Err(StorageError::Conflict("result_redaction"));
        }
        let project_id = input.fence.project_id();
        let task_id = input.fence.task_id();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = clock.now_unix_seconds();
        let attempt = require_fence(&tx, input.fence, now)?.attempt;
        let duplicate: bool = tx.query_row(
            "SELECT EXISTS (
                SELECT 1 FROM result_candidates
                WHERE project_id = ?1 AND task_id = ?2 AND candidate = ?3
            )",
            params![project_id, task_id, input.candidate],
            |row| row.get(0),
        )?;
        if duplicate {
            return Err(StorageError::Conflict("result_duplicate_candidate"));
        }
        if load_conflict(&tx, project_id, task_id, attempt, input.subject)?
            .is_some_and(|conflict| !conflict.is_open())
        {
            return Err(StorageError::Conflict("result_conflict_closed"));
        }
        receipt_slots(
            &tx,
            project_id,
            task_id,
            input.evidence_id,
            attempt..=attempt,
        )?;
        let existing = load_candidates(&tx, project_id, task_id, attempt, input.subject)?;
        let differs = existing
            .iter()
            .any(|candidate| candidate.result_digest != input.result_digest);
        if existing.len() >= MAX_CONFLICT_CANDIDATES {
            if differs {
                tx.execute(
                    "INSERT INTO result_conflicts
                        (project_id, task_id, attempt, subject, state, created_at, overflowed)
                     VALUES (?1, ?2, ?3, ?4, 'open', ?5, 1)
                     ON CONFLICT (project_id, task_id, attempt, subject)
                     DO UPDATE SET overflowed = 1",
                    params![project_id, task_id, attempt, input.subject, now],
                )?;
                tx.commit()?;
            }
            return Err(StorageError::Conflict("result_candidate_limit"));
        }
        tx.execute(
            "INSERT INTO result_candidates
                (project_id, task_id, attempt, subject, candidate, producer_id, result_digest,
                 artifact_reference, evidence_id, evidence_class, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                project_id,
                task_id,
                attempt,
                input.subject,
                input.candidate,
                input.producer_id,
                input.result_digest,
                input.artifact_reference,
                input.evidence_id.get(),
                input.evidence_class.as_str(),
                now
            ],
        )?;
        if differs {
            tx.execute(
                "INSERT INTO result_conflicts
                    (project_id, task_id, attempt, subject, state, created_at)
                 VALUES (?1, ?2, ?3, ?4, 'open', ?5)
                 ON CONFLICT (project_id, task_id, attempt, subject) DO NOTHING",
                params![project_id, task_id, attempt, input.subject, now],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_result_conflicts(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<ResultConflict>, StorageError> {
        require_schema(&self.conn)?;
        load_task(&self.conn, project_id, task_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT attempt, subject FROM result_conflicts
             WHERE project_id = ?1 AND task_id = ?2 ORDER BY attempt ASC, subject ASC",
        )?;
        let keys = stmt
            .query_map(params![project_id, task_id], |row| {
                Ok((row.get::<_, u32>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        keys.into_iter()
            .map(|(attempt, subject)| {
                load_conflict(&self.conn, project_id, task_id, attempt, &subject)?
                    .ok_or_else(|| StorageError::InvalidStoredValue("result conflict".into()))
            })
            .collect()
    }

    /// Resolves one open result conflict exactly once. A decision made against
    /// an older task version or candidate set is refused.
    pub fn resolve_result_conflict(
        &mut self,
        request: ResultSelectionRequest<'_>,
        selection: ResultSelection<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ResultConflict, StorageError> {
        require_schema(&self.conn)?;
        let (method, actor, review_evidence_id) = match selection {
            ResultSelection::Evidence { actor } => ("evidence", actor, None),
            ResultSelection::Review {
                reviewer_id,
                evidence_id,
                ..
            } => ("review", reviewer_id, Some(evidence_id)),
            ResultSelection::Owner { actor, .. } => ("owner", actor, None),
        };
        validate_token_value(actor, "result_actor")?;
        let identity = json!({"actor": actor});
        if redactor.redact(&identity)? != identity {
            return Err(StorageError::Conflict("result_redaction"));
        }
        let ResultSelectionRequest {
            project_id,
            task_id,
            attempt,
            subject,
            ..
        } = request;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        crate::emergency_stop::require_task_emergency_clear(&tx, project_id, task_id)?;
        let task = load_task(&tx, project_id, task_id)?;
        if task.version != request.expected_task_version {
            return Err(StorageError::VersionConflict {
                task_id: task_id.to_string(),
                expected: request.expected_task_version,
                found: task.version,
            });
        }
        if task.status.is_terminal() {
            return Err(StorageError::Conflict("result_task_state"));
        }
        let conflict = load_conflict(&tx, project_id, task_id, attempt, subject)?
            .ok_or_else(|| StorageError::Conflict("result_conflict_not_found"))?;
        if !conflict.is_open() {
            return Err(StorageError::Conflict("result_conflict_closed"));
        }
        let candidates = &conflict.candidates;
        if u32::try_from(candidates.len()).ok() != Some(request.expected_candidates) {
            return Err(StorageError::Conflict("result_candidates_changed"));
        }
        let named = |id: &str| {
            candidates
                .iter()
                .find(|candidate| candidate.candidate == id)
                .ok_or_else(|| StorageError::Conflict("result_candidate_missing"))
        };
        if conflict.overflowed && !matches!(selection, ResultSelection::Owner { .. }) {
            return Err(StorageError::Conflict("result_candidates_overflow"));
        }
        let selected = match selection {
            ResultSelection::Evidence { .. } => {
                let slots = candidates
                    .iter()
                    .map(|c| {
                        receipt_slots(&tx, project_id, task_id, c.evidence_id, attempt..=attempt)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                select_by_evidence(candidates, &slots)?
            }
            ResultSelection::Owner { candidate, .. } => named(candidate)?,
            ResultSelection::Review {
                reviewer_id,
                candidate,
                evidence_id,
            } => {
                require_independent_review(
                    &tx,
                    project_id,
                    task_id,
                    attempt,
                    reviewer_id,
                    evidence_id,
                )?;
                let selected = named(candidate)?;
                if candidates
                    .iter()
                    .any(|c| c.evidence_class > selected.evidence_class)
                {
                    return Err(StorageError::Conflict("result_review_weaker_evidence"));
                }
                selected
            }
        };
        tx.execute(
            "UPDATE result_conflicts
             SET state = 'resolved', resolved_at = ?1, method = ?2, resolved_by = ?3,
                 selected_candidate = ?4, review_evidence_id = ?5
             WHERE project_id = ?6 AND task_id = ?7 AND attempt = ?8 AND subject = ?9
               AND state = 'open'",
            params![
                clock.now_unix_seconds(),
                method,
                actor,
                selected.candidate,
                review_evidence_id.map(NonZeroU32::get),
                project_id,
                task_id,
                attempt,
                subject
            ],
        )?;
        let resolved = load_conflict(&tx, project_id, task_id, attempt, subject)?
            .ok_or_else(|| StorageError::InvalidStoredValue("result conflict".into()))?;
        tx.commit()?;
        Ok(resolved)
    }
}
