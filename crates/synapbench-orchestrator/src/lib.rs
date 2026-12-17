//! WP05 orchestrator: durable task lifecycle, queue and lease flow, versioned
//! checkpoints, task controls and restart recovery.
//!
//! All persistence is delegated to `synapbench-storage`; this crate owns the
//! typed checkpoint validation, revalidation rules and the recovery pass. No
//! provider, network or schedule is activated here.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use synapbench_core::DB_SCHEMA_VERSION;
use synapbench_core::clock::Clock;
use synapbench_core::ids::RandomSource;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_core::task::{TaskStatus, WaitReason};
use synapbench_storage::{
    CheckpointVersion, ClaimedTask, Database, EffectReceiver, FinishOutcome, LeaseProof,
    RecoveryOutcome, StorageError, Task, TaskLease, WaitRequest,
};
use thiserror::Error;

pub const CHECKPOINT_SCHEMA_VERSION: u32 = 1;

const MAX_TEXT_CHARS: usize = 512;
const MAX_ITEM_CHARS: usize = 256;
const MAX_LIST_ITEMS: usize = 16;
const MAX_TOKEN_CHARS: usize = 128;

#[derive(Debug, Error)]
pub enum OrchestratorError {
    #[error("storage error: {0}")]
    Storage(#[from] StorageError),
    #[error("invalid checkpoint: {0}")]
    InvalidCheckpoint(&'static str),
    #[error("schema version mismatch: found {found}, expected {expected}")]
    SchemaMismatch { found: i64, expected: u32 },
}

impl OrchestratorError {
    /// Fixed label exported to fixtures and callers; no free-form text leaks
    /// across the boundary.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Storage(StorageError::InvalidTaskTransition { .. }) => "invalid_transition",
            Self::Storage(StorageError::VersionConflict { .. }) => "version_conflict",
            Self::Storage(StorageError::StaleLease { .. }) => "stale_lease",
            Self::Storage(StorageError::LeaseExpired { .. }) => "lease_expired",
            Self::Storage(StorageError::LeaseNotFound { .. }) => "lease_not_found",
            Self::Storage(StorageError::LeaseActive { .. }) => "lease_active",
            Self::Storage(StorageError::MissingCheckpoint { .. }) => "missing_checkpoint",
            Self::Storage(StorageError::SettingsUnchanged { .. }) => "settings_unchanged",
            Self::Storage(StorageError::TaskNotFound { .. }) => "task_not_found",
            Self::Storage(StorageError::ProjectMismatch { .. }) => "project_mismatch",
            Self::Storage(StorageError::InvalidInput(_)) => "invalid_input",
            Self::Storage(StorageError::Redaction(_)) => "redaction_failed",
            Self::Storage(StorageError::JournalConflict { .. }) => "journal_conflict",
            Self::Storage(_) => "storage_error",
            Self::InvalidCheckpoint(_) => "invalid_checkpoint",
            Self::SchemaMismatch { .. } => "schema_mismatch",
        }
    }
}

impl From<serde_json::Error> for OrchestratorError {
    fn from(error: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(error))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointArtifact {
    pub reference: String,
    pub integrity: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointUsage {
    pub estimated_tokens: u64,
    pub estimated_cost_micros_eur: u64,
}

/// Versioned checkpoint evidence. The struct deliberately offers no field for
/// credentials, grants or private reasoning, and unknown fields are rejected
/// at every level; a checkpoint never carries authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointDraft {
    pub step: i64,
    pub goal: String,
    pub progress: Vec<String>,
    pub remaining_work: Vec<String>,
    pub decisions: Vec<String>,
    pub dependencies: Vec<String>,
    pub artifacts: Vec<CheckpointArtifact>,
    pub verification: Vec<String>,
    pub usage: CheckpointUsage,
    pub pending_approvals: Vec<String>,
    pub external_effects: Vec<String>,
    pub next_step: String,
}

impl CheckpointDraft {
    pub fn minimal(step: i64, goal: &str, next_step: &str) -> Self {
        Self {
            step,
            goal: goal.to_string(),
            progress: Vec::new(),
            remaining_work: Vec::new(),
            decisions: Vec::new(),
            dependencies: Vec::new(),
            artifacts: Vec::new(),
            verification: Vec::new(),
            usage: CheckpointUsage::default(),
            pending_approvals: Vec::new(),
            external_effects: Vec::new(),
            next_step: next_step.to_string(),
        }
    }
}

/// Trusted revalidation facts checked on restart before a task may resume.
/// Missing facts fail closed (`revalidation_missing`); a timer never grants
/// authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRevalidation {
    pub deadline_unix: Option<i64>,
    pub budget_remaining: Option<u64>,
    pub grants_valid: bool,
    pub approvals_valid: bool,
    pub credentials_available: bool,
    pub provider_available: bool,
    pub dependencies_met: bool,
}

impl TaskRevalidation {
    pub fn all_clear() -> Self {
        Self {
            deadline_unix: None,
            budget_remaining: None,
            grants_valid: true,
            approvals_valid: true,
            credentials_available: true,
            provider_available: true,
            dependencies_met: true,
        }
    }

    /// Fixed check order: deadline, budget, grant, approval, credential,
    /// provider, dependency. Returns the first failing fixed reason label.
    pub fn block_reason(&self, now: i64) -> Option<&'static str> {
        if matches!(self.deadline_unix, Some(deadline) if now >= deadline) {
            return Some("deadline_expired");
        }
        if self.budget_remaining == Some(0) {
            return Some("budget_exhausted");
        }
        if !self.grants_valid {
            return Some("grant_revoked");
        }
        if !self.approvals_valid {
            return Some("approval_expired");
        }
        if !self.credentials_available {
            return Some("credential_unavailable");
        }
        if !self.provider_available {
            return Some("provider_unavailable");
        }
        if !self.dependencies_met {
            return Some("dependency_unmet");
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FinishRequest<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_version: u32,
    pub proof: LeaseProof<'a>,
    pub outcome: FinishOutcome<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResumedTask {
    pub task_id: String,
    pub status: TaskStatus,
    pub reason: String,
    pub attempt: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockedTask {
    pub task_id: String,
    pub status: TaskStatus,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecoveryReport {
    pub schema_version: i64,
    pub resumed: Vec<ResumedTask>,
    pub blocked: Vec<BlockedTask>,
    pub terminal_skipped: usize,
}

pub struct Orchestrator {
    db: Database,
}

impl Orchestrator {
    pub fn open(
        path: impl AsRef<Path>,
        clock: &dyn Clock,
        random: &mut dyn RandomSource,
    ) -> Result<Self, OrchestratorError> {
        Ok(Self {
            db: Database::open_migrated(path, clock, random)?,
        })
    }

    pub fn from_database(db: Database) -> Self {
        Self { db }
    }

    pub fn database(&self) -> &Database {
        &self.db
    }

    pub fn database_mut(&mut self) -> &mut Database {
        &mut self.db
    }

    pub fn claim_next(
        &mut self,
        project_id: &str,
        owner: &str,
        lease_seconds: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Option<ClaimedTask>, OrchestratorError> {
        Ok(self
            .db
            .claim_next_task(project_id, owner, lease_seconds, clock, redactor)?)
    }

    pub fn heartbeat(
        &mut self,
        project_id: &str,
        task_id: &str,
        proof: LeaseProof<'_>,
        lease_seconds: u32,
        clock: &dyn Clock,
    ) -> Result<TaskLease, OrchestratorError> {
        Ok(self
            .db
            .heartbeat_lease(project_id, task_id, proof, lease_seconds, clock)?)
    }

    pub fn checkpoint(
        &mut self,
        project_id: &str,
        task_id: &str,
        draft: &CheckpointDraft,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CheckpointVersion, OrchestratorError> {
        validate_checkpoint(draft)?;
        let state = checkpoint_state(draft)?;
        self.db
            .save_checkpoint(project_id, task_id, draft.step, &state, clock, redactor)?;
        self.db
            .latest_checkpoint_version(project_id, task_id)?
            .ok_or(OrchestratorError::InvalidCheckpoint("not_persisted"))
    }

    /// Pause checkpoints at a safe point before leaving execution states. The
    /// checkpoint, its event, the status transition and lease release commit
    /// in one transaction.
    pub fn pause(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        draft: &CheckpointDraft,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(CheckpointVersion, Task), OrchestratorError> {
        validate_checkpoint(draft)?;
        let state = checkpoint_state(draft)?;
        Ok(self.db.pause_task_with_checkpoint(
            project_id,
            task_id,
            expected_version,
            draft.step,
            &state,
            clock,
            redactor,
        )?)
    }

    pub fn stop(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        draft: Option<&CheckpointDraft>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        match draft {
            Some(draft) => {
                validate_checkpoint(draft)?;
                let state = checkpoint_state(draft)?;
                let (_checkpoint, task) = self.db.stop_task_with_checkpoint(
                    project_id,
                    task_id,
                    expected_version,
                    draft.step,
                    &state,
                    clock,
                    redactor,
                )?;
                Ok(task)
            }
            None => {
                Ok(self
                    .db
                    .stop_task(project_id, task_id, expected_version, clock, redactor)?)
            }
        }
    }

    pub fn cancel(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self
            .db
            .cancel_task(project_id, task_id, expected_version, clock, redactor)?)
    }

    pub fn resume(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self
            .db
            .resume_task(project_id, task_id, expected_version, clock, redactor)?)
    }

    pub fn retry(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        settings: Option<&Value>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self.db.retry_task(
            project_id,
            task_id,
            expected_version,
            settings,
            clock,
            redactor,
        )?)
    }

    pub fn retry_later(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        next_eligible_at: Option<i64>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self.db.retry_later(
            project_id,
            task_id,
            expected_version,
            next_eligible_at,
            clock,
            redactor,
        )?)
    }

    pub fn restart(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        settings: &Value,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self.db.restart_task(
            project_id,
            task_id,
            expected_version,
            settings,
            clock,
            redactor,
        )?)
    }

    pub fn finish(
        &mut self,
        request: &FinishRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self.db.finish_task(
            request.project_id,
            request.task_id,
            request.expected_version,
            request.proof,
            request.outcome,
            clock,
            redactor,
        )?)
    }

    pub fn wait(
        &mut self,
        request: &WaitRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self.db.mark_waiting(request, clock, redactor)?)
    }

    pub fn block(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        reason: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self.db.block_task(
            project_id,
            task_id,
            expected_version,
            reason,
            clock,
            redactor,
        )?)
    }

    /// Restart recovery pass: validates the schema version, reclaims only
    /// expired or missing leases, reconciles journaled effects before any
    /// replay and resumes only eligible work after trusted revalidation.
    /// Paused, stopped, cancelled, blocked, waiting, reconciling and active
    /// leased tasks are reported blocked and never transition automatically.
    pub fn recover(
        &mut self,
        project_id: &str,
        receiver: &mut dyn EffectReceiver,
        checks: &HashMap<String, TaskRevalidation>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<RecoveryReport, OrchestratorError> {
        let schema_version = self.db.schema_version()?;
        if schema_version != i64::from(DB_SCHEMA_VERSION) {
            return Err(OrchestratorError::SchemaMismatch {
                found: schema_version,
                expected: DB_SCHEMA_VERSION,
            });
        }
        let now = clock.now_unix_seconds();
        let mut report = RecoveryReport {
            schema_version,
            resumed: Vec::new(),
            blocked: Vec::new(),
            terminal_skipped: 0,
        };
        let tasks = self.db.list_tasks(project_id)?;
        for task in tasks {
            if task.status.is_terminal() {
                report.terminal_skipped += 1;
                continue;
            }
            // Fail closed: an uncertain effect blocks every non-terminal
            // status, even ones that would otherwise never be auto-resumed.
            if self.db.has_uncertain_journal(project_id, &task.task_id)?
                && task.status != TaskStatus::Reconciling
            {
                let reconciled = self.db.require_reconciliation(
                    project_id,
                    &task.task_id,
                    task.version,
                    "reconciliation_required",
                    clock,
                    redactor,
                )?;
                report
                    .blocked
                    .push(blocked(&reconciled, "reconciliation_required"));
                continue;
            }
            let candidate = match task.status {
                TaskStatus::Draft => {
                    report.blocked.push(blocked(&task, "draft"));
                    continue;
                }
                TaskStatus::Paused => {
                    report.blocked.push(blocked(&task, "paused"));
                    continue;
                }
                TaskStatus::Stopped => {
                    report.blocked.push(blocked(&task, "stopped"));
                    continue;
                }
                TaskStatus::Blocked => {
                    report.blocked.push(blocked(&task, "blocked"));
                    continue;
                }
                TaskStatus::Reconciling => {
                    report
                        .blocked
                        .push(blocked(&task, "reconciliation_required"));
                    continue;
                }
                TaskStatus::WaitingForApproval => {
                    report.blocked.push(blocked(&task, "waiting_approval"));
                    continue;
                }
                TaskStatus::WaitingForQuota => {
                    report.blocked.push(blocked(&task, "waiting_quota"));
                    continue;
                }
                TaskStatus::Waiting => {
                    let reason = match task.wait_reason.as_deref() {
                        Some(text) if text.parse::<WaitReason>().is_ok() => {
                            format!("waiting_{text}")
                        }
                        _ => "waiting".to_string(),
                    };
                    report.blocked.push(blocked(&task, &reason));
                    continue;
                }
                TaskStatus::Retrying => {
                    if task.next_eligible_at.is_some_and(|eligible| eligible > now) {
                        report.blocked.push(blocked(&task, "retry_not_due"));
                        continue;
                    }
                    ("retry_due".to_string(), task)
                }
                TaskStatus::Queued => ("queued".to_string(), task),
                TaskStatus::Planning | TaskStatus::Running | TaskStatus::Verifying => {
                    let lease = self.db.get_lease(project_id, &task.task_id)?;
                    if lease.as_ref().is_some_and(|lease| lease.expires_at > now) {
                        report.blocked.push(blocked(&task, "lease_active"));
                        continue;
                    }
                    let reclaimed =
                        self.db
                            .reclaim_stale_lease(project_id, &task.task_id, clock, redactor)?;
                    ("stale_lease_reclaimed".to_string(), reclaimed)
                }
                TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled => {
                    unreachable!("terminal states are skipped above")
                }
            };
            let (resume_reason, mut task) = candidate;
            let outcomes =
                self.db
                    .recover_task(project_id, &task.task_id, receiver, clock, redactor)?;
            let uncertain = outcomes.iter().any(|outcome| {
                matches!(
                    outcome,
                    RecoveryOutcome::MarkedUncertain { .. }
                        | RecoveryOutcome::SkippedUncertain { .. }
                )
            });
            task = self.db.get_task(project_id, &task.task_id)?;
            if uncertain || task.status == TaskStatus::Reconciling {
                if task.status != TaskStatus::Reconciling {
                    task = self.db.require_reconciliation(
                        project_id,
                        &task.task_id,
                        task.version,
                        "reconciliation_required",
                        clock,
                        redactor,
                    )?;
                }
                report
                    .blocked
                    .push(blocked(&task, "reconciliation_required"));
                continue;
            }
            let Some(revalidation) = checks.get(&task.task_id) else {
                let blocked_task = self.db.block_task(
                    project_id,
                    &task.task_id,
                    task.version,
                    "revalidation_missing",
                    clock,
                    redactor,
                )?;
                report
                    .blocked
                    .push(blocked(&blocked_task, "revalidation_missing"));
                continue;
            };
            if let Some(reason) = revalidation.block_reason(now) {
                let blocked_task = self.db.block_task(
                    project_id,
                    &task.task_id,
                    task.version,
                    reason,
                    clock,
                    redactor,
                )?;
                report.blocked.push(blocked(&blocked_task, reason));
                continue;
            }
            report.resumed.push(ResumedTask {
                task_id: task.task_id,
                status: task.status,
                reason: resume_reason,
                attempt: task.attempt,
            });
        }
        Ok(report)
    }
}

fn blocked(task: &Task, reason: &str) -> BlockedTask {
    BlockedTask {
        task_id: task.task_id.clone(),
        status: task.status,
        reason: reason.to_string(),
    }
}

fn checkpoint_state(draft: &CheckpointDraft) -> Result<Value, OrchestratorError> {
    let mut value = serde_json::to_value(draft)?;
    if let Value::Object(map) = &mut value {
        map.insert(
            "schema_version".to_string(),
            json!(CHECKPOINT_SCHEMA_VERSION),
        );
    }
    Ok(value)
}

fn validate_checkpoint(draft: &CheckpointDraft) -> Result<(), OrchestratorError> {
    if draft.step < 0 {
        return Err(OrchestratorError::InvalidCheckpoint("step"));
    }
    validate_text("goal", &draft.goal, MAX_TEXT_CHARS)?;
    validate_text("next_step", &draft.next_step, MAX_TEXT_CHARS)?;
    validate_text_list("progress", &draft.progress)?;
    validate_text_list("remaining_work", &draft.remaining_work)?;
    validate_text_list("decisions", &draft.decisions)?;
    validate_text_list("verification", &draft.verification)?;
    validate_token_list("dependencies", &draft.dependencies)?;
    validate_token_list("pending_approvals", &draft.pending_approvals)?;
    validate_token_list("external_effects", &draft.external_effects)?;
    if draft.artifacts.len() > MAX_LIST_ITEMS {
        return Err(OrchestratorError::InvalidCheckpoint("artifacts"));
    }
    for artifact in &draft.artifacts {
        validate_reference(&artifact.reference)?;
        validate_token(&artifact.integrity)?;
    }
    Ok(())
}

fn validate_text(field: &'static str, value: &str, max: usize) -> Result<(), OrchestratorError> {
    if value.is_empty() || value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(OrchestratorError::InvalidCheckpoint(field));
    }
    Ok(())
}

fn validate_text_list(field: &'static str, items: &[String]) -> Result<(), OrchestratorError> {
    if items.len() > MAX_LIST_ITEMS {
        return Err(OrchestratorError::InvalidCheckpoint(field));
    }
    for item in items {
        validate_text(field, item, MAX_ITEM_CHARS)?;
    }
    Ok(())
}

fn validate_token(value: &str) -> Result<(), OrchestratorError> {
    if value.is_empty()
        || value.len() > MAX_TOKEN_CHARS
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
    {
        return Err(OrchestratorError::InvalidCheckpoint("token"));
    }
    Ok(())
}

fn validate_token_list(field: &'static str, items: &[String]) -> Result<(), OrchestratorError> {
    if items.len() > MAX_LIST_ITEMS {
        return Err(OrchestratorError::InvalidCheckpoint(field));
    }
    for item in items {
        validate_token(item).map_err(|_| OrchestratorError::InvalidCheckpoint(field))?;
    }
    Ok(())
}

fn validate_reference(value: &str) -> Result<(), OrchestratorError> {
    if value.is_empty() || value.len() > MAX_ITEM_CHARS {
        return Err(OrchestratorError::InvalidCheckpoint("artifact_reference"));
    }
    if value.starts_with('/') || value.chars().any(char::is_control) {
        return Err(OrchestratorError::InvalidCheckpoint("artifact_reference"));
    }
    for segment in value.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(OrchestratorError::InvalidCheckpoint("artifact_reference"));
        }
        if !segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
        {
            return Err(OrchestratorError::InvalidCheckpoint("artifact_reference"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use synapbench_core::clock::FixedClock;
    use synapbench_core::redaction::Redactor;
    use synapbench_storage::{EffectReceiver, ReadBack};

    struct NoopReceiver;

    impl EffectReceiver for NoopReceiver {
        fn dispatch(
            &mut self,
            _idem_key: &str,
            _effect_id: &str,
            _payload_json: &str,
        ) -> Result<Value, synapbench_storage::ReceiverError> {
            Ok(Value::Null)
        }

        fn read_back(&self, _idem_key: &str) -> ReadBack {
            ReadBack::NotApplied
        }
    }

    #[test]
    fn recovery_rejects_schema_version_mismatch_before_touching_tasks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("legacy.sqlite");
        let conn = rusqlite::Connection::open(&path).expect("raw sqlite");
        conn.execute_batch(
            "CREATE TABLE schema_migrations (
                version INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                applied_at INTEGER NOT NULL
            );",
        )
        .expect("schema table");
        conn.execute_batch(include_str!("../../../migrations/0001_foundation.sql"))
            .expect("v1");
        conn.execute_batch(include_str!("../../../migrations/0002_security.sql"))
            .expect("v2");
        conn.execute_batch(include_str!(
            "../../../migrations/0003_provider_catalog.sql"
        ))
        .expect("v3");
        conn.execute_batch(
            "INSERT INTO schema_migrations (version, name, applied_at)
             VALUES (1, '0001_foundation', 0), (2, '0002_security', 0),
                    (3, '0003_provider_catalog', 0);",
        )
        .expect("versions");
        drop(conn);
        let clock = FixedClock::new(1_767_225_600);
        let db = Database::open(&path).expect("open legacy");
        let mut orchestrator = Orchestrator::from_database(db);
        let error = orchestrator
            .recover(
                "project-a",
                &mut NoopReceiver,
                &HashMap::new(),
                &clock,
                &Redactor::empty(),
            )
            .expect_err("schema mismatch must fail");
        assert_eq!(error.label(), "schema_mismatch");
    }

    fn draft() -> CheckpointDraft {
        let mut draft = CheckpointDraft::minimal(1, "recover fixture task", "run verification");
        draft.progress.push("report read".to_string());
        draft.artifacts.push(CheckpointArtifact {
            reference: "artifacts/report.json".to_string(),
            integrity: "sha256:fixture".to_string(),
        });
        draft.pending_approvals.push("approval-1".to_string());
        draft.external_effects.push("idem-1".to_string());
        draft
    }

    #[test]
    fn valid_checkpoint_serializes_with_schema_version() {
        let draft = draft();
        validate_checkpoint(&draft).expect("valid");
        let state = checkpoint_state(&draft).expect("state");
        assert_eq!(state["schema_version"], CHECKPOINT_SCHEMA_VERSION);
        assert_eq!(state["goal"], "recover fixture task");
        assert!(state.get("credentials").is_none());
    }

    #[test]
    fn checkpoint_rejects_unknown_fields_and_unbounded_values() {
        let mut value = serde_json::to_value(draft()).expect("json");
        value["credentials"] = json!("CANARY_SECRET_123");
        let rejected: Result<CheckpointDraft, _> = serde_json::from_value(value);
        assert!(rejected.is_err());

        let mut too_long = draft();
        too_long.progress = vec!["x".repeat(MAX_ITEM_CHARS + 1)];
        assert!(matches!(
            validate_checkpoint(&too_long),
            Err(OrchestratorError::InvalidCheckpoint("progress"))
        ));

        let mut escape = draft();
        escape.artifacts[0].reference = "../outside.txt".to_string();
        assert!(matches!(
            validate_checkpoint(&escape),
            Err(OrchestratorError::InvalidCheckpoint("artifact_reference"))
        ));

        let mut empty_goal = draft();
        empty_goal.goal.clear();
        assert!(matches!(
            validate_checkpoint(&empty_goal),
            Err(OrchestratorError::InvalidCheckpoint("goal"))
        ));
    }

    #[test]
    fn revalidation_reasons_follow_fixed_order() {
        let now = 1_000;
        let mut check = TaskRevalidation::all_clear();
        assert_eq!(check.block_reason(now), None);

        check.deadline_unix = Some(now);
        check.grants_valid = false;
        assert_eq!(check.block_reason(now), Some("deadline_expired"));

        let mut check = TaskRevalidation::all_clear();
        check.budget_remaining = Some(0);
        check.approvals_valid = false;
        assert_eq!(check.block_reason(now), Some("budget_exhausted"));

        let mut check = TaskRevalidation::all_clear();
        check.grants_valid = false;
        check.credentials_available = false;
        assert_eq!(check.block_reason(now), Some("grant_revoked"));

        let mut check = TaskRevalidation::all_clear();
        check.approvals_valid = false;
        assert_eq!(check.block_reason(now), Some("approval_expired"));

        let mut check = TaskRevalidation::all_clear();
        check.credentials_available = false;
        assert_eq!(check.block_reason(now), Some("credential_unavailable"));

        let mut check = TaskRevalidation::all_clear();
        check.provider_available = false;
        assert_eq!(check.block_reason(now), Some("provider_unavailable"));

        let mut check = TaskRevalidation::all_clear();
        check.dependencies_met = false;
        assert_eq!(check.block_reason(now), Some("dependency_unmet"));
    }
}
