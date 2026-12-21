//! Durable loop detection: bounded host-recorded step outcomes, deterministic
//! repetition/oscillation rules, bounded stop evidence and explicit
//! strategy-change records.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use synapbench_core::clock::Clock;
use synapbench_core::event::EventType;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_core::task::TaskStatus;

use crate::db::{Database, Task, insert_event_tx, load_task};
use crate::delegation::{DelegationFence, require_fence};
use crate::error::StorageError;
use crate::orchestrator::table_exists;

pub const MAX_STEP_OUTCOMES_PER_ATTEMPT: usize = 64;
pub const MAX_LOOP_EVIDENCE: usize = 8;
pub const LOOP_STOP_REASON: &str = "loop_detected";
pub const LOOP_ESCALATION_STOPS: i64 = 2;
const LOOP_SCHEMA_REASON: &str = "loop_detection_schema";
const MAX_FINGERPRINT_CHARS: usize = 128;
const MAX_STRATEGY_CHARS: usize = 128;
const MAX_NOTE_CHARS: usize = 256;

pub(crate) fn require_loop_schema(conn: &Connection) -> Result<(), StorageError> {
    for table in [
        "step_outcomes",
        "loop_stops",
        "loop_evidence",
        "loop_strategy_changes",
    ] {
        if !table_exists(conn, table)? {
            return Err(StorageError::InvalidInput(LOOP_SCHEMA_REASON.into()));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Failure,
    ToolCall,
    Rewrite,
    Read,
    Delegation,
    Narration,
    Compression,
    Spend,
}

impl StepKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Failure => "failure",
            Self::ToolCall => "tool_call",
            Self::Rewrite => "rewrite",
            Self::Read => "read",
            Self::Delegation => "delegation",
            Self::Narration => "narration",
            Self::Compression => "compression",
            Self::Spend => "spend",
        }
    }

    fn parse(value: &str) -> Result<Self, StorageError> {
        match value {
            "failure" => Ok(Self::Failure),
            "tool_call" => Ok(Self::ToolCall),
            "rewrite" => Ok(Self::Rewrite),
            "read" => Ok(Self::Read),
            "delegation" => Ok(Self::Delegation),
            "narration" => Ok(Self::Narration),
            "compression" => Ok(Self::Compression),
            "spend" => Ok(Self::Spend),
            _ => Err(StorageError::InvalidStoredValue("step outcome kind".into())),
        }
    }
}

/// Fixed repetition threshold per outcome kind. Two identical failures stop
/// the attempt by default (Round 5 Q72); other kinds need at least three
/// identical outcomes, and a fourth compression stays above the threshold.
pub const fn loop_threshold(kind: StepKind) -> usize {
    match kind {
        StepKind::Failure => 2,
        StepKind::Compression => 4,
        StepKind::ToolCall
        | StepKind::Rewrite
        | StepKind::Read
        | StepKind::Delegation
        | StepKind::Narration
        | StepKind::Spend => 3,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopTrigger {
    RepeatedFailure,
    Oscillation,
    RepeatedOutcome,
}

impl LoopTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RepeatedFailure => "repeated_failure",
            Self::Oscillation => "oscillation",
            Self::RepeatedOutcome => "repeated_outcome",
        }
    }

    fn parse(value: &str) -> Result<Self, StorageError> {
        match value {
            "repeated_failure" => Ok(Self::RepeatedFailure),
            "oscillation" => Ok(Self::Oscillation),
            "repeated_outcome" => Ok(Self::RepeatedOutcome),
            _ => Err(StorageError::InvalidStoredValue("loop trigger".into())),
        }
    }
}

pub struct StepOutcomeInput<'a> {
    pub fence: DelegationFence<'a>,
    pub kind: StepKind,
    pub fingerprint: &'a str,
    pub step: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepOutcome {
    pub project_id: String,
    pub task_id: String,
    pub attempt: u32,
    pub seq: u32,
    pub kind: StepKind,
    pub fingerprint: String,
    pub step: i64,
    pub recorded_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopEvidence {
    pub position: u8,
    pub kind: StepKind,
    pub fingerprint: String,
    pub occurrences: u32,
    pub first_seq: u32,
    pub last_seq: u32,
    pub first_step: i64,
    pub last_step: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopStop {
    pub project_id: String,
    pub task_id: String,
    pub attempt: u32,
    pub ordinal: u32,
    pub trigger: LoopTrigger,
    pub created_at: i64,
    pub evidence: Vec<LoopEvidence>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepOutcomeResult {
    pub outcome: StepOutcome,
    pub stop: Option<LoopStop>,
}

#[derive(Debug, Clone, Copy)]
pub struct StrategyChangeRequest<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_task_version: u32,
    pub attempt: u32,
    pub strategy: &'a str,
    pub note: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrategyChange {
    pub project_id: String,
    pub task_id: String,
    pub attempt: u32,
    pub version: u32,
    pub strategy: String,
    pub note: String,
    pub recorded_at: i64,
}

#[derive(Debug, Clone)]
struct OutcomeRow {
    seq: u32,
    kind: StepKind,
    fingerprint: String,
    step: i64,
}

fn validate_fingerprint(value: &str) -> Result<(), StorageError> {
    if value.is_empty()
        || value.len() > MAX_FINGERPRINT_CHARS
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
    {
        return Err(StorageError::Loop("loop_fingerprint"));
    }
    Ok(())
}

fn validate_strategy(value: &str) -> Result<(), StorageError> {
    if value.is_empty()
        || value.len() > MAX_STRATEGY_CHARS
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
    {
        return Err(StorageError::Loop("loop_strategy"));
    }
    Ok(())
}

fn validate_note(value: &str) -> Result<(), StorageError> {
    if value.is_empty()
        || value.chars().count() > MAX_NOTE_CHARS
        || value.chars().any(char::is_control)
    {
        return Err(StorageError::Loop("loop_note"));
    }
    Ok(())
}

fn evidence_for_group(
    outcomes: &[OutcomeRow],
    position: u8,
    kind: StepKind,
    fingerprint: &str,
) -> Option<LoopEvidence> {
    let mut matches = outcomes
        .iter()
        .filter(|row| row.kind == kind && row.fingerprint == fingerprint);
    let first = matches.next()?;
    let mut last = first;
    let mut occurrences = 1u32;
    for row in matches {
        last = row;
        occurrences += 1;
    }
    if occurrences < 2 {
        return None;
    }
    Some(LoopEvidence {
        position,
        kind,
        fingerprint: fingerprint.to_string(),
        occurrences,
        first_seq: first.seq,
        last_seq: last.seq,
        first_step: first.step,
        last_step: last.step,
    })
}

fn detect_stop(outcomes: &[OutcomeRow]) -> Option<(LoopTrigger, Vec<LoopEvidence>)> {
    let current = outcomes.last()?;
    if current.kind == StepKind::Failure
        && let Some(evidence) = evidence_for_group(outcomes, 0, current.kind, &current.fingerprint)
        && evidence.occurrences >= u32::try_from(loop_threshold(StepKind::Failure)).unwrap_or(2)
    {
        return Some((LoopTrigger::RepeatedFailure, vec![evidence]));
    }
    if outcomes.len() >= 4 {
        let window = &outcomes[outcomes.len() - 4..];
        let same_pair = |left: &OutcomeRow, right: &OutcomeRow| {
            left.kind == right.kind && left.fingerprint == right.fingerprint
        };
        if same_pair(&window[0], &window[2])
            && same_pair(&window[1], &window[3])
            && !same_pair(&window[0], &window[1])
        {
            let first = evidence_for_group(outcomes, 0, window[0].kind, &window[0].fingerprint)?;
            let second = evidence_for_group(outcomes, 1, window[1].kind, &window[1].fingerprint)?;
            return Some((LoopTrigger::Oscillation, vec![first, second]));
        }
    }
    if current.kind != StepKind::Failure
        && let Some(evidence) = evidence_for_group(outcomes, 0, current.kind, &current.fingerprint)
        && evidence.occurrences >= u32::try_from(loop_threshold(current.kind)).unwrap_or(u32::MAX)
    {
        return Some((LoopTrigger::RepeatedOutcome, vec![evidence]));
    }
    None
}

impl Database {
    /// Record one trusted host step outcome under the current claim fence.
    /// Detection writes bounded evidence, the fixed wait reason and the event,
    /// then blocks the task in the same transaction; it never retries or
    /// dispatches work on its own.
    pub fn record_step_outcome(
        &mut self,
        input: StepOutcomeInput<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<StepOutcomeResult, StorageError> {
        require_loop_schema(&self.conn)?;
        validate_fingerprint(input.fingerprint)?;
        if input.step < 0 {
            return Err(StorageError::Loop("loop_step"));
        }
        let redacted_fingerprint = redactor.redact(&json!(input.fingerprint))?;
        if redacted_fingerprint.as_str() != Some(input.fingerprint) {
            return Err(StorageError::Loop("loop_redaction"));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = clock.now_unix_seconds();
        let task = require_fence(&tx, input.fence, now)?;
        let attempt = task.attempt;
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM step_outcomes
             WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3",
            params![task.project_id, task.task_id, i64::from(attempt)],
            |row| row.get(0),
        )?;
        if usize::try_from(count).unwrap_or(usize::MAX) >= MAX_STEP_OUTCOMES_PER_ATTEMPT {
            return Err(StorageError::Loop("loop_record_limit"));
        }
        let seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM step_outcomes
             WHERE project_id = ?1 AND task_id = ?2",
            params![task.project_id, task.task_id],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO step_outcomes
                (project_id, task_id, attempt, seq, kind, fingerprint, step, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                task.project_id,
                task.task_id,
                i64::from(attempt),
                seq,
                input.kind.as_str(),
                input.fingerprint,
                input.step,
                now
            ],
        )?;
        let outcomes = load_attempt_outcomes(&tx, &task.project_id, &task.task_id, attempt)?;
        let detection = detect_stop(&outcomes);
        let outcome = StepOutcome {
            project_id: task.project_id.clone(),
            task_id: task.task_id.clone(),
            attempt,
            seq: seq as u32,
            kind: input.kind,
            fingerprint: input.fingerprint.to_string(),
            step: input.step,
            recorded_at: now,
        };
        let Some((trigger, evidence)) = detection else {
            tx.commit()?;
            return Ok(StepOutcomeResult {
                outcome,
                stop: None,
            });
        };
        debug_assert!(evidence.len() <= MAX_LOOP_EVIDENCE);
        let existing: i64 = tx.query_row(
            "SELECT count(*) FROM loop_stops WHERE project_id = ?1 AND task_id = ?2",
            params![task.project_id, task.task_id],
            |row| row.get(0),
        )?;
        let ordinal = existing + 1;
        tx.execute(
            "INSERT INTO loop_stops (project_id, task_id, attempt, ordinal, trigger, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                task.project_id,
                task.task_id,
                i64::from(attempt),
                ordinal,
                trigger.as_str(),
                now
            ],
        )?;
        for item in &evidence {
            tx.execute(
                "INSERT INTO loop_evidence
                    (project_id, task_id, ordinal, position, attempt, kind, fingerprint,
                     occurrences, first_seq, last_seq, first_step, last_step)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    task.project_id,
                    task.task_id,
                    ordinal,
                    i64::from(item.position),
                    i64::from(attempt),
                    item.kind.as_str(),
                    item.fingerprint,
                    i64::from(item.occurrences),
                    i64::from(item.first_seq),
                    i64::from(item.last_seq),
                    item.first_step,
                    item.last_step
                ],
            )?;
        }
        let new_version = task.version + 1;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![task.task_id],
        )?;
        tx.execute(
            "UPDATE tasks
             SET status = 'blocked', wait_reason = ?1, next_eligible_at = NULL,
                 version = ?2, updated_at = ?3
             WHERE task_id = ?4",
            params![LOOP_STOP_REASON, i64::from(new_version), now, task.task_id],
        )?;
        insert_event_tx(
            &tx,
            &task.project_id,
            &task.task_id,
            EventType::TaskStatusChanged,
            json!({
                "from": task.status.as_str(),
                "to": "blocked",
                "reason": LOOP_STOP_REASON,
                "loop_trigger": trigger.as_str(),
                "loop_ordinal": ordinal,
                "loop_evidence_count": evidence.len()
            }),
            new_version,
            now,
            redactor,
        )?;
        crate::eta::recompute_eta_tx(&tx, &task.project_id, &task.task_id, redactor, now)?;
        tx.commit()?;
        let stop = LoopStop {
            project_id: task.project_id,
            task_id: task.task_id,
            attempt,
            ordinal: ordinal as u32,
            trigger,
            created_at: now,
            evidence,
        };
        Ok(StepOutcomeResult {
            outcome,
            stop: Some(stop),
        })
    }

    pub fn list_step_outcomes(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<StepOutcome>, StorageError> {
        require_loop_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT project_id, task_id, attempt, seq, kind, fingerprint, step, recorded_at
             FROM step_outcomes
             WHERE project_id = ?1 AND task_id = ?2
             ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map(params![project_id, task_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, i64>(7)?,
            ))
        })?;
        let mut outcomes = Vec::new();
        for row in rows {
            let (project_id, task_id, attempt, seq, kind, fingerprint, step, recorded_at) = row?;
            outcomes.push(StepOutcome {
                project_id,
                task_id,
                attempt: attempt as u32,
                seq: seq as u32,
                kind: StepKind::parse(&kind)?,
                fingerprint,
                step,
                recorded_at,
            });
        }
        Ok(outcomes)
    }

    pub fn list_loop_stops(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<LoopStop>, StorageError> {
        require_loop_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        let stops: Vec<(i64, i64, String, i64)> = {
            let mut stmt = self.conn.prepare(
                "SELECT attempt, ordinal, trigger, created_at FROM loop_stops
                 WHERE project_id = ?1 AND task_id = ?2
                 ORDER BY ordinal ASC",
            )?;
            stmt.query_map(params![project_id, task_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
        };
        let mut result = Vec::with_capacity(stops.len());
        for (attempt, ordinal, trigger, created_at) in stops {
            let evidence = {
                let mut stmt = self.conn.prepare(
                    "SELECT position, kind, fingerprint, occurrences, first_seq, last_seq,
                            first_step, last_step
                     FROM loop_evidence
                     WHERE project_id = ?1 AND task_id = ?2 AND ordinal = ?3
                     ORDER BY position ASC",
                )?;
                let rows = stmt.query_map(params![project_id, task_id, ordinal], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, i64>(6)?,
                        row.get::<_, i64>(7)?,
                    ))
                })?;
                let mut evidence = Vec::new();
                for row in rows {
                    let (
                        position,
                        kind,
                        fingerprint,
                        occurrences,
                        first_seq,
                        last_seq,
                        first_step,
                        last_step,
                    ) = row?;
                    evidence.push(LoopEvidence {
                        position: position as u8,
                        kind: StepKind::parse(&kind)?,
                        fingerprint,
                        occurrences: occurrences as u32,
                        first_seq: first_seq as u32,
                        last_seq: last_seq as u32,
                        first_step,
                        last_step,
                    });
                }
                evidence
            };
            result.push(LoopStop {
                project_id: project_id.to_string(),
                task_id: task_id.to_string(),
                attempt: attempt as u32,
                ordinal: ordinal as u32,
                trigger: LoopTrigger::parse(&trigger)?,
                created_at,
                evidence,
            });
        }
        Ok(result)
    }

    /// Record an explicit trusted-host strategy change for a loop- or
    /// stagnation-blocked task of the current attempt. The task stays blocked; the version increments
    /// and a `task_strategy_changed` event is appended in one transaction.
    pub fn record_strategy_change(
        &mut self,
        request: StrategyChangeRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<StrategyChange, StorageError> {
        require_loop_schema(&self.conn)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, request.project_id, request.task_id)?;
        if task.version != request.expected_task_version {
            return Err(StorageError::VersionConflict {
                task_id: task.task_id.clone(),
                expected: request.expected_task_version,
                found: task.version,
            });
        }
        // Loop stops and first stagnation stops both require an explicit
        // strategy change; any other status or wait reason is refused.
        if task.status != TaskStatus::Blocked
            || !matches!(
                task.wait_reason.as_deref(),
                Some(LOOP_STOP_REASON | crate::drift::STAGNATION_STOP_REASON)
            )
        {
            return Err(StorageError::Loop("loop_not_blocked"));
        }
        if request.attempt != task.attempt {
            return Err(StorageError::Loop("loop_attempt_mismatch"));
        }
        validate_strategy(request.strategy)?;
        validate_note(request.note)?;
        let redacted = redactor.redact(&json!({
            "strategy": request.strategy,
            "note": request.note
        }))?;
        let strategy = redacted
            .get("strategy")
            .and_then(Value::as_str)
            .ok_or(StorageError::Loop("loop_strategy"))?;
        if strategy != request.strategy {
            return Err(StorageError::Loop("loop_strategy"));
        }
        let note = redacted
            .get("note")
            .and_then(Value::as_str)
            .ok_or(StorageError::Loop("loop_note"))?;
        validate_note(note)?;
        let now = clock.now_unix_seconds();
        let existing: i64 = tx.query_row(
            "SELECT count(*) FROM loop_strategy_changes
             WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3",
            params![
                request.project_id,
                request.task_id,
                i64::from(request.attempt)
            ],
            |row| row.get(0),
        )?;
        let version = existing + 1;
        tx.execute(
            "INSERT INTO loop_strategy_changes
                (project_id, task_id, attempt, version, strategy, note, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                request.project_id,
                request.task_id,
                i64::from(request.attempt),
                version,
                strategy,
                note,
                now
            ],
        )?;
        let new_task_version = task.version + 1;
        tx.execute(
            "UPDATE tasks SET version = ?1, updated_at = ?2 WHERE task_id = ?3",
            params![i64::from(new_task_version), now, request.task_id],
        )?;
        insert_event_tx(
            &tx,
            request.project_id,
            request.task_id,
            EventType::TaskStrategyChanged,
            json!({
                "attempt": request.attempt,
                "strategy_version": version,
                "strategy": strategy,
                "note": note
            }),
            new_task_version,
            now,
            redactor,
        )?;
        tx.commit()?;
        Ok(StrategyChange {
            project_id: request.project_id.to_string(),
            task_id: request.task_id.to_string(),
            attempt: request.attempt,
            version: version as u32,
            strategy: strategy.to_string(),
            note: note.to_string(),
            recorded_at: now,
        })
    }
}

fn load_attempt_outcomes(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    attempt: u32,
) -> Result<Vec<OutcomeRow>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT seq, kind, fingerprint, step FROM step_outcomes
         WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id, i64::from(attempt)], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
        ))
    })?;
    let mut outcomes = Vec::new();
    for row in rows {
        let (seq, kind, fingerprint, step) = row?;
        outcomes.push(OutcomeRow {
            seq: seq as u32,
            kind: StepKind::parse(&kind)?,
            fingerprint,
            step,
        });
    }
    Ok(outcomes)
}

fn count_loop_stops(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<i64, StorageError> {
    Ok(conn.query_row(
        "SELECT count(*) FROM loop_stops WHERE project_id = ?1 AND task_id = ?2",
        params![project_id, task_id],
        |row| row.get(0),
    )?)
}

/// Resume guard for a task blocked by loop detection. A second loop stop
/// requires escalation (explicit restart, not resume/retry); the first stop
/// requires a recorded strategy change for the current attempt. Tasks blocked
/// for other reasons and schema-9 databases keep their previous behavior.
pub(crate) fn loop_resume_guard(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    task: &Task,
) -> Result<(), StorageError> {
    if task.status != TaskStatus::Blocked || task.wait_reason.as_deref() != Some(LOOP_STOP_REASON) {
        return Ok(());
    }
    if !table_exists(conn, "loop_stops")? || !table_exists(conn, "loop_strategy_changes")? {
        return Ok(());
    }
    if count_loop_stops(conn, project_id, task_id)? >= LOOP_ESCALATION_STOPS {
        return Err(StorageError::Loop("loop_escalation_required"));
    }
    let changed: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM loop_strategy_changes
             WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3
             LIMIT 1",
            params![project_id, task_id, i64::from(task.attempt)],
            |row| row.get(0),
        )
        .optional()?;
    if changed.is_none() {
        return Err(StorageError::Loop("loop_strategy_required"));
    }
    Ok(())
}

/// Retry guard for a task blocked by loop detection: a retry creates a new
/// attempt, so it is allowed after the first stop but refused after the second.
pub(crate) fn loop_retry_guard(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    task: &Task,
) -> Result<(), StorageError> {
    if task.status != TaskStatus::Blocked || task.wait_reason.as_deref() != Some(LOOP_STOP_REASON) {
        return Ok(());
    }
    if !table_exists(conn, "loop_stops")? {
        return Ok(());
    }
    if count_loop_stops(conn, project_id, task_id)? >= LOOP_ESCALATION_STOPS {
        return Err(StorageError::Loop("loop_escalation_required"));
    }
    Ok(())
}
