//! Checkpoint drift and stagnation detection: append-only versioned goal
//! contracts, one host-recorded progress report per checkpoint version,
//! deterministic drift findings and a bounded stagnation escalation ladder
//! (strategy change, then pause).

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use synapbench_core::clock::Clock;
use synapbench_core::event::EventType;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_core::task::TaskStatus;

use crate::db::{Database, Task, insert_event_tx, load_task};
use crate::delegation::{DelegationFence, require_fence};
use crate::error::StorageError;
use crate::orchestrator::table_exists;

pub const DRIFT_SCHEMA_REASON: &str = "drift_schema";
pub const DRIFT_STOP_REASON: &str = "drift_detected";
pub const STAGNATION_STOP_REASON: &str = "stagnation_detected";
pub const STAGNATION_ESCALATED_REASON: &str = "stagnation_escalated";
pub const MAX_GOAL_CRITERIA: usize = 32;
pub const MAX_GOAL_NON_GOALS: usize = 32;
pub const MAX_GOAL_SCOPE: usize = 32;
pub const MAX_PROGRESS_LIST: usize = 32;
pub const MAX_PROGRESS_REPORTS_PER_ATTEMPT: usize = 64;
pub const MAX_DRIFT_FINDINGS: usize = 8;
pub const MAX_DRIFT_TOKEN_CHARS: usize = 128;
pub const MAX_SCOPE_PATH_BYTES: usize = 256;
pub const DEFAULT_STAGNATION_WINDOW: u32 = 3;
pub const MIN_STAGNATION_WINDOW: u32 = 2;
pub const MAX_STAGNATION_WINDOW: u32 = 16;
pub const STAGNATION_ESCALATION_STOPS: i64 = 2;
/// Bound on every drift read API; listings return the most recent rows in
/// ascending version/sequence/ordinal order.
pub const MAX_DRIFT_LIST: usize = 128;

pub const DRIFT_TABLES: [&str; 5] = [
    "task_goal_contracts",
    "checkpoint_attempts",
    "progress_reports",
    "drift_findings",
    "stagnation_stops",
];

pub(crate) fn has_drift_schema(conn: &Connection) -> Result<bool, StorageError> {
    for table in DRIFT_TABLES {
        if !table_exists(conn, table)? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn require_drift_schema(conn: &Connection) -> Result<(), StorageError> {
    if !has_drift_schema(conn)? {
        return Err(StorageError::InvalidInput(DRIFT_SCHEMA_REASON.into()));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriftKind {
    WriteScope,
    NonGoal,
    TokenBudget,
    CostBudget,
    Deadline,
}

impl DriftKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WriteScope => "write_scope",
            Self::NonGoal => "non_goal",
            Self::TokenBudget => "token_budget",
            Self::CostBudget => "cost_budget",
            Self::Deadline => "deadline",
        }
    }

    fn parse(value: &str) -> Result<Self, StorageError> {
        match value {
            "write_scope" => Ok(Self::WriteScope),
            "non_goal" => Ok(Self::NonGoal),
            "token_budget" => Ok(Self::TokenBudget),
            "cost_budget" => Ok(Self::CostBudget),
            "deadline" => Ok(Self::Deadline),
            _ => Err(StorageError::InvalidStoredValue(
                "drift finding kind".into(),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressOutcome {
    None,
    DriftDetected,
    StagnationDetected,
    StagnationEscalated,
}

impl ProgressOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::DriftDetected => DRIFT_STOP_REASON,
            Self::StagnationDetected => STAGNATION_STOP_REASON,
            Self::StagnationEscalated => STAGNATION_ESCALATED_REASON,
        }
    }

    fn parse(value: &str) -> Result<Self, StorageError> {
        match value {
            "none" => Ok(Self::None),
            DRIFT_STOP_REASON => Ok(Self::DriftDetected),
            STAGNATION_STOP_REASON => Ok(Self::StagnationDetected),
            STAGNATION_ESCALATED_REASON => Ok(Self::StagnationEscalated),
            _ => Err(StorageError::InvalidStoredValue("progress outcome".into())),
        }
    }
}

/// Trusted-host goal contract draft. Every list entry is a bounded token or
/// relative path prefix; there is no free text.
#[derive(Debug, Clone, Copy)]
pub struct GoalContractDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_task_version: u32,
    pub criteria: &'a [&'a str],
    pub non_goals: &'a [&'a str],
    pub write_scope: &'a [&'a str],
    pub token_budget: Option<u64>,
    pub cost_budget_micros: Option<u64>,
    pub deadline_at: Option<i64>,
    /// `None` selects the default window of 3 reports.
    pub stagnation_window: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalContract {
    pub project_id: String,
    pub task_id: String,
    pub goal_version: u32,
    pub criteria: Vec<String>,
    pub non_goals: Vec<String>,
    pub write_scope: Vec<String>,
    pub token_budget: Option<u64>,
    pub cost_budget_micros: Option<u64>,
    pub deadline_at: Option<i64>,
    pub stagnation_window: u32,
    pub recorded_at: i64,
}

/// One host-recorded progress report bound to a checkpoint version of the
/// current attempt under the claim fence.
#[derive(Debug, Clone, Copy)]
pub struct ProgressReportInput<'a> {
    pub fence: DelegationFence<'a>,
    pub checkpoint_version: u32,
    pub touched_paths: &'a [&'a str],
    pub step_tags: &'a [&'a str],
    pub tokens_spent: u64,
    pub cost_spent_micros: u64,
    pub criteria: &'a [&'a str],
    pub evidence: &'a [&'a str],
    pub artifacts: &'a [&'a str],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriftFinding {
    pub position: u8,
    pub kind: DriftKind,
    pub subject: Option<String>,
    pub observed: Option<i64>,
    /// A budget total exceeded the SQLite signed-integer range; `observed`
    /// is absent rather than displaying a capped value as the actual total.
    pub observed_overflow: bool,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressReport {
    pub project_id: String,
    pub task_id: String,
    pub seq: u32,
    pub attempt: u32,
    pub goal_version: u32,
    pub checkpoint_version: u32,
    pub touched_paths: Vec<String>,
    pub step_tags: Vec<String>,
    pub tokens_spent: u64,
    pub cost_spent_micros: u64,
    pub criteria: Vec<String>,
    pub evidence: Vec<String>,
    pub artifacts: Vec<String>,
    pub made_progress: bool,
    pub spending: bool,
    /// True number of drift findings; at most `MAX_DRIFT_FINDINGS` are stored.
    pub finding_count: u32,
    pub findings: Vec<DriftFinding>,
    pub outcome: ProgressOutcome,
    pub recorded_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagnationStop {
    pub project_id: String,
    pub task_id: String,
    pub ordinal: u32,
    pub attempt: u32,
    pub goal_version: u32,
    pub report_seq: u32,
    pub window: u32,
    pub outcome: ProgressOutcome,
    /// Highest strategy-change version of the attempt when the stop was
    /// recorded; a resume needs a later strategy change.
    pub strategy_version_at_stop: u32,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressReportResult {
    pub report: ProgressReport,
    pub stagnation_stop: Option<StagnationStop>,
}

fn is_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_DRIFT_TOKEN_CHARS
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

/// Normalised relative path prefix: `/`-separated components, no empty,
/// `.`/`..` or absolute component, token characters only, max 256 bytes.
fn is_scope_path(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_SCOPE_PATH_BYTES
        && value.split('/').all(|component| {
            !component.is_empty()
                && component != "."
                && component != ".."
                && component
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
        })
}

fn distinct(values: &[&str]) -> bool {
    let set: BTreeSet<&str> = values.iter().copied().collect();
    set.len() == values.len()
}

fn validate_list(
    values: &[&str],
    min: usize,
    max: usize,
    check: fn(&str) -> bool,
    label: &'static str,
) -> Result<(), StorageError> {
    if values.len() < min
        || values.len() > max
        || !values.iter().all(|value| check(value))
        || !distinct(values)
    {
        return Err(StorageError::Drift(label));
    }
    Ok(())
}

fn budget_value(value: Option<u64>) -> Result<Option<i64>, StorageError> {
    match value {
        None => Ok(None),
        Some(0) => Err(StorageError::Drift("goal_contract_budget")),
        Some(v) => i64::try_from(v)
            .map(Some)
            .map_err(|_| StorageError::Drift("goal_contract_budget")),
    }
}

fn path_under_scope(path: &str, scope: &[String]) -> bool {
    scope.iter().any(|prefix| {
        path == prefix
            || (path.len() > prefix.len()
                && path.starts_with(prefix.as_str())
                && path.as_bytes()[prefix.len()] == b'/')
    })
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn parse_list(json_text: &str) -> Result<Vec<String>, StorageError> {
    Ok(serde_json::from_str(json_text)?)
}

fn to_u64(value: Option<i64>) -> Option<u64> {
    value.and_then(|v| u64::try_from(v).ok())
}

fn budget_observation_overflow(kind: DriftKind, observed: Option<i64>) -> bool {
    observed.is_none() && matches!(kind, DriftKind::TokenBudget | DriftKind::CostBudget)
}

/// `(kind, subject, observed, limit)` of one drift finding before storage.
/// SQL NULL for a budget observation encodes a total greater than i64::MAX.
type FindingDraft = (DriftKind, Option<String>, Option<i64>, Option<i64>);

type GoalRow = (
    i64,
    String,
    String,
    String,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    i64,
    i64,
);

fn goal_from_row(
    project_id: &str,
    task_id: &str,
    row: GoalRow,
) -> Result<GoalContract, StorageError> {
    let (version, criteria, non_goals, scope, tokens, cost, deadline, window, recorded_at) = row;
    Ok(GoalContract {
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        goal_version: version as u32,
        criteria: parse_list(&criteria)?,
        non_goals: parse_list(&non_goals)?,
        write_scope: parse_list(&scope)?,
        token_budget: to_u64(tokens),
        cost_budget_micros: to_u64(cost),
        deadline_at: deadline,
        stagnation_window: window as u32,
        recorded_at,
    })
}

const GOAL_COLUMNS: &str = "goal_version, criteria_json, non_goals_json, write_scope_json,
     token_budget, cost_budget_micros, deadline_at, stagnation_window, recorded_at";

fn read_goal_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<GoalRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
    ))
}

fn latest_goal(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Option<GoalContract>, StorageError> {
    let row: Option<GoalRow> = conn
        .query_row(
            &format!(
                "SELECT {GOAL_COLUMNS} FROM task_goal_contracts
                 WHERE project_id = ?1 AND task_id = ?2
                 ORDER BY goal_version DESC LIMIT 1"
            ),
            params![project_id, task_id],
            read_goal_row,
        )
        .optional()?;
    row.map(|row| goal_from_row(project_id, task_id, row))
        .transpose()
}

/// Minimal per-report facts used for deduplication, cumulative spend and the
/// stagnation window. Always loaded completely per task, never bounded.
struct ReportFacts {
    seq: i64,
    attempt: i64,
    goal_version: i64,
    tokens_spent: i64,
    cost_spent_micros: i64,
    criteria: Vec<String>,
    evidence: Vec<String>,
    artifacts: Vec<String>,
    made_progress: bool,
    spending: bool,
}

fn load_all_report_facts(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Vec<ReportFacts>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT seq, attempt, goal_version, tokens_spent, cost_spent_micros,
                criteria_json, evidence_json, artifacts_json, made_progress, spending
         FROM progress_reports
         WHERE project_id = ?1 AND task_id = ?2
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, String>(7)?,
            row.get::<_, i64>(8)?,
            row.get::<_, i64>(9)?,
        ))
    })?;
    let mut facts = Vec::new();
    for row in rows {
        let (
            seq,
            attempt,
            goal_version,
            tokens,
            cost,
            criteria,
            evidence,
            artifacts,
            progress,
            spending,
        ) = row?;
        facts.push(ReportFacts {
            seq,
            attempt,
            goal_version,
            tokens_spent: tokens,
            cost_spent_micros: cost,
            criteria: parse_list(&criteria)?,
            evidence: parse_list(&evidence)?,
            artifacts: parse_list(&artifacts)?,
            made_progress: progress != 0,
            spending: spending != 0,
        });
    }
    Ok(facts)
}

fn count_strategy_changes(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    attempt: u32,
) -> Result<i64, StorageError> {
    if !table_exists(conn, "loop_strategy_changes")? {
        return Ok(0);
    }
    Ok(conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM loop_strategy_changes
         WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3",
        params![project_id, task_id, i64::from(attempt)],
        |row| row.get(0),
    )?)
}

/// Record the attempt that saved a checkpoint version when the drift schema is
/// present; older schemas skip cleanly.
pub(crate) fn record_checkpoint_attempt_tx(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    checkpoint_version: i64,
    attempt: u32,
) -> Result<(), StorageError> {
    if !table_exists(conn, "checkpoint_attempts")? {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO checkpoint_attempts (project_id, task_id, checkpoint_version, attempt)
         VALUES (?1, ?2, ?3, ?4)",
        params![project_id, task_id, checkpoint_version, i64::from(attempt)],
    )?;
    Ok(())
}

impl Database {
    /// Record the next append-only goal contract version for a non-terminal
    /// task. Increments the task version and appends `task_goal_recorded` in
    /// one immediate transaction; the latest version is active.
    pub fn record_goal_contract(
        &mut self,
        draft: GoalContractDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<GoalContract, StorageError> {
        require_drift_schema(&self.conn)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, draft.project_id, draft.task_id)?;
        if task.version != draft.expected_task_version {
            return Err(StorageError::VersionConflict {
                task_id: task.task_id.clone(),
                expected: draft.expected_task_version,
                found: task.version,
            });
        }
        if task.status.is_terminal() {
            return Err(StorageError::InvalidTaskTransition {
                task_id: task.task_id.clone(),
                from: task.status.as_str().to_string(),
                to: "goal_recorded".to_string(),
            });
        }
        validate_list(
            draft.criteria,
            1,
            MAX_GOAL_CRITERIA,
            is_token,
            "goal_contract_criteria",
        )?;
        validate_list(
            draft.non_goals,
            0,
            MAX_GOAL_NON_GOALS,
            is_token,
            "goal_contract_non_goals",
        )?;
        validate_list(
            draft.write_scope,
            1,
            MAX_GOAL_SCOPE,
            is_scope_path,
            "goal_contract_scope",
        )?;
        let token_budget = budget_value(draft.token_budget)?;
        let cost_budget = budget_value(draft.cost_budget_micros)?;
        if draft.deadline_at.is_some_and(|deadline| deadline <= 0) {
            return Err(StorageError::Drift("goal_contract_budget"));
        }
        let window = draft.stagnation_window.unwrap_or(DEFAULT_STAGNATION_WINDOW);
        if !(MIN_STAGNATION_WINDOW..=MAX_STAGNATION_WINDOW).contains(&window) {
            return Err(StorageError::Drift("goal_contract_window"));
        }
        let original = json!({
            "criteria": draft.criteria,
            "non_goals": draft.non_goals,
            "write_scope": draft.write_scope,
        });
        if redactor.redact(&original)? != original {
            return Err(StorageError::Drift("goal_contract_redaction"));
        }
        let now = clock.now_unix_seconds();
        let goal_version: i64 = tx.query_row(
            "SELECT COALESCE(MAX(goal_version), 0) + 1 FROM task_goal_contracts
             WHERE project_id = ?1 AND task_id = ?2",
            params![task.project_id, task.task_id],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO task_goal_contracts
                (project_id, task_id, goal_version, criteria_json, non_goals_json,
                 write_scope_json, token_budget, cost_budget_micros, deadline_at,
                 stagnation_window, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                task.project_id,
                task.task_id,
                goal_version,
                serde_json::to_string(draft.criteria)?,
                serde_json::to_string(draft.non_goals)?,
                serde_json::to_string(draft.write_scope)?,
                token_budget,
                cost_budget,
                draft.deadline_at,
                i64::from(window),
                now
            ],
        )?;
        let new_version = task.version + 1;
        tx.execute(
            "UPDATE tasks SET version = ?1, updated_at = ?2 WHERE task_id = ?3",
            params![i64::from(new_version), now, task.task_id],
        )?;
        insert_event_tx(
            &tx,
            &task.project_id,
            &task.task_id,
            EventType::TaskGoalRecorded,
            json!({
                "goal_version": goal_version,
                "criteria_count": draft.criteria.len(),
                "non_goal_count": draft.non_goals.len(),
                "write_scope_count": draft.write_scope.len(),
                "token_budget": token_budget.is_some(),
                "cost_budget": cost_budget.is_some(),
                "deadline": draft.deadline_at.is_some(),
                "stagnation_window": window
            }),
            new_version,
            now,
            redactor,
        )?;
        tx.commit()?;
        Ok(GoalContract {
            project_id: task.project_id,
            task_id: task.task_id,
            goal_version: goal_version as u32,
            criteria: strings(draft.criteria),
            non_goals: strings(draft.non_goals),
            write_scope: strings(draft.write_scope),
            token_budget: draft.token_budget,
            cost_budget_micros: draft.cost_budget_micros,
            deadline_at: draft.deadline_at,
            stagnation_window: window,
            recorded_at: now,
        })
    }

    /// Record one trusted host progress report for a checkpoint version of the
    /// current attempt under the claim fence. Drift blocks the task; otherwise
    /// a full stagnation window of spending reports without progress blocks
    /// (first stop) or pauses (second stop) it. A non-stopping report changes
    /// no status, lease, version or event.
    pub fn record_checkpoint_progress(
        &mut self,
        input: ProgressReportInput<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ProgressReportResult, StorageError> {
        require_drift_schema(&self.conn)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = clock.now_unix_seconds();
        let task = require_fence(&tx, input.fence, now)?;
        let project_id = task.project_id.clone();
        let task_id = task.task_id.clone();
        let attempt = task.attempt;
        let goal = latest_goal(&tx, &project_id, &task_id)?
            .ok_or(StorageError::Drift("goal_contract_missing"))?;
        let checkpoint_version = i64::from(input.checkpoint_version);
        let bound: Option<i64> = tx
            .query_row(
                "SELECT ca.attempt FROM checkpoint_attempts ca
                 JOIN checkpoint_history ch
                   ON ch.project_id = ca.project_id AND ch.task_id = ca.task_id
                  AND ch.version = ca.checkpoint_version
                 WHERE ca.project_id = ?1 AND ca.task_id = ?2 AND ca.checkpoint_version = ?3",
                params![project_id, task_id, checkpoint_version],
                |row| row.get(0),
            )
            .optional()?;
        if bound != Some(i64::from(attempt)) {
            return Err(StorageError::Drift("progress_checkpoint"));
        }
        let existing: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM progress_reports
                 WHERE project_id = ?1 AND task_id = ?2 AND checkpoint_version = ?3",
                params![project_id, task_id, checkpoint_version],
                |row| row.get(0),
            )
            .optional()?;
        if existing.is_some() {
            return Err(StorageError::Drift("progress_report_exists"));
        }
        let attempt_count: i64 = tx.query_row(
            "SELECT count(*) FROM progress_reports
             WHERE project_id = ?1 AND task_id = ?2 AND attempt = ?3",
            params![project_id, task_id, i64::from(attempt)],
            |row| row.get(0),
        )?;
        if usize::try_from(attempt_count).unwrap_or(usize::MAX) >= MAX_PROGRESS_REPORTS_PER_ATTEMPT
        {
            return Err(StorageError::Drift("progress_record_limit"));
        }
        validate_list(
            input.touched_paths,
            0,
            MAX_PROGRESS_LIST,
            is_scope_path,
            "progress_input",
        )?;
        validate_list(
            input.step_tags,
            0,
            MAX_PROGRESS_LIST,
            is_token,
            "progress_input",
        )?;
        validate_list(
            input.criteria,
            0,
            MAX_PROGRESS_LIST,
            is_token,
            "progress_input",
        )?;
        validate_list(
            input.evidence,
            0,
            MAX_PROGRESS_LIST,
            is_token,
            "progress_input",
        )?;
        validate_list(
            input.artifacts,
            0,
            MAX_PROGRESS_LIST,
            is_token,
            "progress_input",
        )?;
        let tokens_spent =
            i64::try_from(input.tokens_spent).map_err(|_| StorageError::Drift("progress_input"))?;
        let cost_spent = i64::try_from(input.cost_spent_micros)
            .map_err(|_| StorageError::Drift("progress_input"))?;
        if !input
            .criteria
            .iter()
            .all(|criterion| goal.criteria.iter().any(|known| known == criterion))
        {
            return Err(StorageError::Drift("progress_criterion_unknown"));
        }
        let original = json!({
            "touched_paths": input.touched_paths,
            "step_tags": input.step_tags,
            "criteria": input.criteria,
            "evidence": input.evidence,
            "artifacts": input.artifacts,
        });
        if redactor.redact(&original)? != original {
            return Err(StorageError::Drift("drift_redaction"));
        }

        // Complete per-task reads for deduplication and cumulative spend.
        let prior = load_all_report_facts(&tx, &project_id, &task_id)?;
        let mut seen_criteria = BTreeSet::new();
        let mut seen_evidence = BTreeSet::new();
        let mut seen_artifacts = BTreeSet::new();
        let mut cumulative_tokens: i128 = i128::from(tokens_spent);
        let mut cumulative_cost: i128 = i128::from(cost_spent);
        for report in &prior {
            seen_criteria.extend(report.criteria.iter().cloned());
            seen_evidence.extend(report.evidence.iter().cloned());
            seen_artifacts.extend(report.artifacts.iter().cloned());
            cumulative_tokens += i128::from(report.tokens_spent);
            cumulative_cost += i128::from(report.cost_spent_micros);
        }
        let made_progress = input
            .criteria
            .iter()
            .any(|value| !seen_criteria.contains(*value))
            || input
                .evidence
                .iter()
                .any(|value| !seen_evidence.contains(*value))
            || input
                .artifacts
                .iter()
                .any(|value| !seen_artifacts.contains(*value));
        let spending = tokens_spent > 0 || cost_spent > 0;

        // Drift findings in fixed order.
        let mut findings: Vec<FindingDraft> = Vec::new();
        for path in input.touched_paths {
            if !path_under_scope(path, &goal.write_scope) {
                findings.push((DriftKind::WriteScope, Some((*path).to_string()), None, None));
            }
        }
        for tag in input.step_tags {
            if goal.non_goals.iter().any(|non_goal| non_goal == tag) {
                findings.push((DriftKind::NonGoal, Some((*tag).to_string()), None, None));
            }
        }
        if let Some(budget) = goal.token_budget
            && cumulative_tokens > i128::from(budget)
        {
            findings.push((
                DriftKind::TokenBudget,
                None,
                i64::try_from(cumulative_tokens).ok(),
                i64::try_from(budget).ok(),
            ));
        }
        if let Some(budget) = goal.cost_budget_micros
            && cumulative_cost > i128::from(budget)
        {
            findings.push((
                DriftKind::CostBudget,
                None,
                i64::try_from(cumulative_cost).ok(),
                i64::try_from(budget).ok(),
            ));
        }
        if let Some(deadline) = goal.deadline_at
            && now >= deadline
        {
            findings.push((DriftKind::Deadline, None, Some(now), Some(deadline)));
        }
        let finding_count = findings.len();
        findings.truncate(MAX_DRIFT_FINDINGS);

        let seq: i64 = prior.last().map_or(1, |report| report.seq + 1);
        let goal_version = i64::from(goal.goal_version);

        // Stagnation evaluation (only without drift).
        let mut stagnation: Option<(i64, ProgressOutcome)> = None;
        if finding_count == 0 {
            let last_stop_seq: i64 = tx.query_row(
                "SELECT COALESCE(MAX(report_seq), 0) FROM stagnation_stops
                 WHERE project_id = ?1 AND task_id = ?2",
                params![project_id, task_id],
                |row| row.get(0),
            )?;
            let mut window: Vec<(bool, bool)> = prior
                .iter()
                .filter(|report| {
                    report.attempt == i64::from(attempt)
                        && report.goal_version == goal_version
                        && report.seq > last_stop_seq
                })
                .map(|report| (report.spending, report.made_progress))
                .collect();
            window.push((spending, made_progress));
            let size = goal.stagnation_window as usize;
            if window.len() >= size
                && window[window.len() - size..]
                    .iter()
                    .all(|(spends, progressed)| *spends && !*progressed)
            {
                let stops: i64 = tx.query_row(
                    "SELECT count(*) FROM stagnation_stops WHERE project_id = ?1 AND task_id = ?2",
                    params![project_id, task_id],
                    |row| row.get(0),
                )?;
                let ordinal = stops + 1;
                let outcome = if ordinal >= STAGNATION_ESCALATION_STOPS {
                    ProgressOutcome::StagnationEscalated
                } else {
                    ProgressOutcome::StagnationDetected
                };
                stagnation = Some((ordinal, outcome));
            }
        }
        let outcome = if finding_count > 0 {
            ProgressOutcome::DriftDetected
        } else {
            stagnation.map_or(ProgressOutcome::None, |(_, outcome)| outcome)
        };

        tx.execute(
            "INSERT INTO progress_reports
                (project_id, task_id, seq, attempt, goal_version, checkpoint_version,
                 touched_paths_json, step_tags_json, tokens_spent, cost_spent_micros,
                 criteria_json, evidence_json, artifacts_json, made_progress, spending,
                 finding_count, outcome, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                     ?17, ?18)",
            params![
                project_id,
                task_id,
                seq,
                i64::from(attempt),
                goal_version,
                checkpoint_version,
                serde_json::to_string(input.touched_paths)?,
                serde_json::to_string(input.step_tags)?,
                tokens_spent,
                cost_spent,
                serde_json::to_string(input.criteria)?,
                serde_json::to_string(input.evidence)?,
                serde_json::to_string(input.artifacts)?,
                i64::from(made_progress),
                i64::from(spending),
                finding_count as i64,
                outcome.as_str(),
                now
            ],
        )?;
        let mut stored_findings = Vec::with_capacity(findings.len());
        for (position, (kind, subject, observed, limit)) in findings.into_iter().enumerate() {
            tx.execute(
                "INSERT INTO drift_findings
                    (project_id, task_id, seq, position, kind, subject, observed, limit_value)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    project_id,
                    task_id,
                    seq,
                    position as i64,
                    kind.as_str(),
                    subject,
                    observed,
                    limit
                ],
            )?;
            stored_findings.push(DriftFinding {
                position: position as u8,
                kind,
                subject,
                observed,
                observed_overflow: budget_observation_overflow(kind, observed),
                limit,
            });
        }
        let report = ProgressReport {
            project_id: project_id.clone(),
            task_id: task_id.clone(),
            seq: seq as u32,
            attempt,
            goal_version: goal.goal_version,
            checkpoint_version: input.checkpoint_version,
            touched_paths: strings(input.touched_paths),
            step_tags: strings(input.step_tags),
            tokens_spent: input.tokens_spent,
            cost_spent_micros: input.cost_spent_micros,
            criteria: strings(input.criteria),
            evidence: strings(input.evidence),
            artifacts: strings(input.artifacts),
            made_progress,
            spending,
            finding_count: finding_count as u32,
            findings: stored_findings,
            outcome,
            recorded_at: now,
        };
        if outcome == ProgressOutcome::None {
            tx.commit()?;
            return Ok(ProgressReportResult {
                report,
                stagnation_stop: None,
            });
        }

        let mut stop = None;
        if let Some((ordinal, stop_outcome)) = stagnation {
            let strategy_version = count_strategy_changes(&tx, &project_id, &task_id, attempt)?;
            tx.execute(
                "INSERT INTO stagnation_stops
                    (project_id, task_id, ordinal, attempt, goal_version, report_seq,
                     window_size, outcome, strategy_version_at_stop, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    project_id,
                    task_id,
                    ordinal,
                    i64::from(attempt),
                    goal_version,
                    seq,
                    i64::from(goal.stagnation_window),
                    stop_outcome.as_str(),
                    strategy_version,
                    now
                ],
            )?;
            stop = Some(StagnationStop {
                project_id: project_id.clone(),
                task_id: task_id.clone(),
                ordinal: ordinal as u32,
                attempt,
                goal_version: goal.goal_version,
                report_seq: seq as u32,
                window: goal.stagnation_window,
                outcome: stop_outcome,
                strategy_version_at_stop: strategy_version as u32,
                created_at: now,
            });
        }
        let (status, reason) = match outcome {
            ProgressOutcome::StagnationEscalated => {
                (TaskStatus::Paused, STAGNATION_ESCALATED_REASON)
            }
            ProgressOutcome::StagnationDetected => (TaskStatus::Blocked, STAGNATION_STOP_REASON),
            _ => (TaskStatus::Blocked, DRIFT_STOP_REASON),
        };
        let new_version = task.version + 1;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![task_id],
        )?;
        tx.execute(
            "UPDATE tasks
             SET status = ?1, wait_reason = ?2, next_eligible_at = NULL,
                 version = ?3, updated_at = ?4
             WHERE task_id = ?5",
            params![
                status.as_str(),
                reason,
                i64::from(new_version),
                now,
                task_id
            ],
        )?;
        let payload = if outcome == ProgressOutcome::DriftDetected {
            json!({
                "from": task.status.as_str(),
                "to": status.as_str(),
                "reason": reason,
                "trigger": "drift",
                "progress_seq": seq,
                "drift_finding_count": finding_count,
            })
        } else {
            json!({
                "from": task.status.as_str(),
                "to": status.as_str(),
                "reason": reason,
                "trigger": "stagnation",
                "progress_seq": seq,
                "stagnation_ordinal": stop.as_ref().map_or(0, |stop| stop.ordinal),
                "stagnation_window": goal.stagnation_window,
            })
        };
        insert_event_tx(
            &tx,
            &project_id,
            &task_id,
            EventType::TaskStatusChanged,
            payload,
            new_version,
            now,
            redactor,
        )?;
        crate::eta::recompute_eta_tx(&tx, &project_id, &task_id, redactor, now)?;
        tx.commit()?;
        Ok(ProgressReportResult {
            report,
            stagnation_stop: stop,
        })
    }

    /// Goal contract versions of one task, most recent `MAX_DRIFT_LIST`
    /// ordered by ascending version.
    pub fn list_goal_contracts(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<GoalContract>, StorageError> {
        require_drift_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        let rows: Vec<GoalRow> = {
            let mut stmt = self.conn.prepare(&format!(
                "SELECT {GOAL_COLUMNS} FROM task_goal_contracts
                 WHERE project_id = ?1 AND task_id = ?2
                 ORDER BY goal_version DESC LIMIT ?3"
            ))?;
            stmt.query_map(
                params![project_id, task_id, MAX_DRIFT_LIST as i64],
                read_goal_row,
            )?
            .collect::<Result<Vec<_>, _>>()?
        };
        let mut result = rows
            .into_iter()
            .map(|row| goal_from_row(project_id, task_id, row))
            .collect::<Result<Vec<_>, _>>()?;
        result.reverse();
        Ok(result)
    }

    /// Progress reports with their stored findings, most recent
    /// `MAX_DRIFT_LIST` ordered by ascending sequence.
    pub fn list_progress_reports(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<ProgressReport>, StorageError> {
        require_drift_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        type Row = (
            i64,
            i64,
            i64,
            i64,
            String,
            String,
            i64,
            i64,
            String,
            String,
            String,
            i64,
            i64,
            i64,
            String,
            i64,
        );
        let rows: Vec<Row> = {
            let mut stmt = self.conn.prepare(
                "SELECT seq, attempt, goal_version, checkpoint_version, touched_paths_json,
                        step_tags_json, tokens_spent, cost_spent_micros, criteria_json,
                        evidence_json, artifacts_json, made_progress, spending, finding_count,
                        outcome, recorded_at
                 FROM progress_reports
                 WHERE project_id = ?1 AND task_id = ?2
                 ORDER BY seq DESC LIMIT ?3",
            )?;
            stmt.query_map(params![project_id, task_id, MAX_DRIFT_LIST as i64], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(9)?,
                    row.get(10)?,
                    row.get(11)?,
                    row.get(12)?,
                    row.get(13)?,
                    row.get(14)?,
                    row.get(15)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?
        };
        let mut result = Vec::with_capacity(rows.len());
        for row in rows.into_iter().rev() {
            let (
                seq,
                attempt,
                goal_version,
                checkpoint_version,
                touched,
                tags,
                tokens,
                cost,
                criteria,
                evidence,
                artifacts,
                progress,
                spending,
                finding_count,
                outcome,
                recorded_at,
            ) = row;
            let findings = {
                let mut stmt = self.conn.prepare(
                    "SELECT position, kind, subject, observed, limit_value FROM drift_findings
                     WHERE project_id = ?1 AND task_id = ?2 AND seq = ?3
                     ORDER BY position ASC",
                )?;
                let rows = stmt.query_map(params![project_id, task_id, seq], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                        row.get::<_, Option<i64>>(4)?,
                    ))
                })?;
                let mut findings = Vec::new();
                for row in rows {
                    let (position, kind, subject, observed, limit) = row?;
                    let kind = DriftKind::parse(&kind)?;
                    findings.push(DriftFinding {
                        position: position as u8,
                        kind,
                        subject,
                        observed,
                        observed_overflow: budget_observation_overflow(kind, observed),
                        limit,
                    });
                }
                findings
            };
            result.push(ProgressReport {
                project_id: project_id.to_string(),
                task_id: task_id.to_string(),
                seq: seq as u32,
                attempt: attempt as u32,
                goal_version: goal_version as u32,
                checkpoint_version: checkpoint_version as u32,
                touched_paths: parse_list(&touched)?,
                step_tags: parse_list(&tags)?,
                tokens_spent: tokens as u64,
                cost_spent_micros: cost as u64,
                criteria: parse_list(&criteria)?,
                evidence: parse_list(&evidence)?,
                artifacts: parse_list(&artifacts)?,
                made_progress: progress != 0,
                spending: spending != 0,
                finding_count: finding_count as u32,
                findings,
                outcome: ProgressOutcome::parse(&outcome)?,
                recorded_at,
            });
        }
        Ok(result)
    }

    /// Stagnation stops of one task, most recent `MAX_DRIFT_LIST` ordered by
    /// ascending ordinal.
    pub fn list_stagnation_stops(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<StagnationStop>, StorageError> {
        require_drift_schema(&self.conn)?;
        let _task = load_task(&self.conn, project_id, task_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT ordinal, attempt, goal_version, report_seq, window_size, outcome,
                    strategy_version_at_stop, created_at
             FROM stagnation_stops
             WHERE project_id = ?1 AND task_id = ?2
             ORDER BY ordinal DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![project_id, task_id, MAX_DRIFT_LIST as i64], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, i64>(7)?,
            ))
        })?;
        let mut result = Vec::new();
        for row in rows {
            let (ordinal, attempt, goal_version, report_seq, window, outcome, strategy, created_at) =
                row?;
            result.push(StagnationStop {
                project_id: project_id.to_string(),
                task_id: task_id.to_string(),
                ordinal: ordinal as u32,
                attempt: attempt as u32,
                goal_version: goal_version as u32,
                report_seq: report_seq as u32,
                window: window as u32,
                outcome: ProgressOutcome::parse(&outcome)?,
                strategy_version_at_stop: strategy as u32,
                created_at,
            });
        }
        result.reverse();
        Ok(result)
    }
}

/// Latest stagnation stop of the task when it belongs to the current attempt:
/// `(ordinal, strategy_version_at_stop)`. Absent tables skip cleanly.
fn current_attempt_stop(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    task: &Task,
) -> Result<Option<(i64, i64)>, StorageError> {
    if !table_exists(conn, "stagnation_stops")? {
        return Ok(None);
    }
    let latest: Option<(i64, i64, i64)> = conn
        .query_row(
            "SELECT ordinal, attempt, strategy_version_at_stop FROM stagnation_stops
             WHERE project_id = ?1 AND task_id = ?2
             ORDER BY ordinal DESC LIMIT 1",
            params![project_id, task_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    Ok(latest.and_then(|(ordinal, attempt, strategy)| {
        (attempt == i64::from(task.attempt)).then_some((ordinal, strategy))
    }))
}

/// Fixed admission reason for an unresolved stop, independent of status and
/// wait reason. A first stop is cleared by a newer strategy for this attempt;
/// an escalated stop can only be cleared by leaving the attempt.
fn stagnation_block_reason(
    conn: &Connection,
    task: &Task,
) -> Result<Option<&'static str>, StorageError> {
    let Some((ordinal, strategy_at_stop)) =
        current_attempt_stop(conn, &task.project_id, &task.task_id, task)?
    else {
        return Ok(None);
    };
    if ordinal >= STAGNATION_ESCALATION_STOPS {
        return Ok(Some(STAGNATION_ESCALATED_REASON));
    }
    let changes = count_strategy_changes(conn, &task.project_id, &task.task_id, task.attempt)?;
    Ok((changes <= strategy_at_stop).then_some(STAGNATION_STOP_REASON))
}

impl Database {
    /// A schema-aware read gate for recovery; this does not change task state.
    pub fn stagnation_recovery_block(
        &self,
        task: &Task,
    ) -> Result<Option<&'static str>, StorageError> {
        stagnation_block_reason(&self.conn, task)
    }
}

pub(crate) fn require_stagnation_clear(conn: &Connection, task: &Task) -> Result<(), StorageError> {
    match stagnation_block_reason(conn, task)? {
        Some(STAGNATION_ESCALATED_REASON) => {
            Err(StorageError::Drift("stagnation_escalation_required"))
        }
        Some(_) => Err(StorageError::Drift("stagnation_strategy_required")),
        None => Ok(()),
    }
}

/// The claim query must filter before FIFO selection, not refuse the first
/// candidate and thereby hide later eligible tasks. Mirror the gate above.
pub(crate) fn stagnation_claim_guard(conn: &Connection) -> Result<String, StorageError> {
    if !table_exists(conn, "stagnation_stops")? {
        return Ok(String::new());
    }
    let strategy_watermark = if table_exists(conn, "loop_strategy_changes")? {
        "(SELECT COALESCE(MAX(version), 0) FROM loop_strategy_changes
          WHERE project_id = stop.project_id AND task_id = stop.task_id
            AND attempt = stop.attempt)"
    } else {
        "0"
    };
    Ok(format!(
        "AND NOT EXISTS (
            SELECT 1 FROM stagnation_stops AS stop
            WHERE stop.project_id = tasks.project_id AND stop.task_id = tasks.task_id
              AND stop.attempt = tasks.attempt
              AND stop.ordinal = (SELECT MAX(ordinal) FROM stagnation_stops
                  WHERE project_id = stop.project_id AND task_id = stop.task_id)
              AND (stop.ordinal >= {STAGNATION_ESCALATION_STOPS}
                   OR stop.strategy_version_at_stop >= {strategy_watermark})
        )"
    ))
}

/// Retry guard: a retry opens a new attempt, so it is allowed after the first
/// stagnation stop and refused after an escalated stop on the current attempt.
pub(crate) fn stagnation_retry_guard(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    task: &Task,
) -> Result<(), StorageError> {
    if let Some((ordinal, _)) = current_attempt_stop(conn, project_id, task_id, task)?
        && ordinal >= STAGNATION_ESCALATION_STOPS
    {
        return Err(StorageError::Drift("stagnation_escalation_required"));
    }
    Ok(())
}
