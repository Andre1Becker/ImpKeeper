//! Intent and inverse of reversible worktree file changes (Q275, ADR 0182).
//! This module never touches files: the host runs its file access inside
//! [`Database::update_file_change`].

use impkeeper_core::clock::Clock;
use impkeeper_core::event::EventType;
use impkeeper_core::redaction::PayloadRedactor;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};

use crate::db::{Database, insert_event_row_tx, load_task};
use crate::error::StorageError;
use crate::orchestrator::{LeaseProof, load_lease_tx, validate_token};

/// Upper bound of a preimage and of new contents.
pub const MAX_FILE_CHANGE_BYTES: usize = 1 << 20;

/// Who changes a file: a task at a known version, with the lease proof when the
/// task is active.
#[derive(Debug, Clone, Copy)]
pub struct FileChangeScope<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_version: u32,
    pub proof: Option<LeaseProof<'a>>,
    /// Checkpoint steps this change depends on; steering that invalidates one
    /// of them refuses the change (`steering_invalidated`). Host-supplied and
    /// must not be empty (`task_dispatch_invalid`).
    pub steps: &'a [i64],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileChangeKind {
    Create,
    Replace,
    Delete,
}

impl FileChangeKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Replace => "replace",
            Self::Delete => "delete",
        }
    }
}

/// `Intent` and `Reverting` are unresolved: the file may or may not have been
/// written, and only its digest can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileChangeState {
    Intent,
    Applied,
    Reverting,
    Reverted,
}

impl FileChangeState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Intent => "intent",
            Self::Applied => "applied",
            Self::Reverting => "reverting",
            Self::Reverted => "reverted",
        }
    }
}

#[derive(Clone, Copy)]
pub struct NewFileChange<'a> {
    pub change_id: &'a str,
    /// Canonical worktree root.
    pub root: &'a str,
    /// Normalized path below the root.
    pub rel_path: &'a str,
    pub kind: FileChangeKind,
    pub preimage: Option<&'a [u8]>,
    pub pre_digest: Option<&'a str>,
    pub pre_mode: Option<u32>,
    pub post_digest: Option<&'a str>,
}

/// Omits the preimage: file contents do not belong in logs.
impl std::fmt::Debug for NewFileChange<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewFileChange")
            .field("change_id", &self.change_id)
            .field("rel_path", &self.rel_path)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct FileChange {
    pub change_id: String,
    pub project_id: String,
    pub task_id: String,
    pub root: String,
    pub rel_path: String,
    pub kind: FileChangeKind,
    /// `None` for a create and once reverted.
    pub preimage: Option<Vec<u8>>,
    pub pre_digest: Option<String>,
    pub pre_mode: Option<u32>,
    pub post_digest: Option<String>,
    pub state: FileChangeState,
}

/// Omits the preimage: file contents do not belong in logs.
impl std::fmt::Debug for FileChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileChange")
            .field("change_id", &self.change_id)
            .field("rel_path", &self.rel_path)
            .field("kind", &self.kind)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

fn require_schema(conn: &Connection) -> Result<(), StorageError> {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'task_file_changes'",
        [],
        |_| Ok(()),
    )
    .optional()?
    .ok_or_else(|| StorageError::InvalidInput("file_change_schema".to_string()))
}

/// Emergency stop, project scope, task version and lease fence.
fn require_scope(
    conn: &Connection,
    scope: &FileChangeScope<'_>,
    now: i64,
) -> Result<(), StorageError> {
    let FileChangeScope {
        project_id,
        task_id,
        expected_version,
        proof,
        ..
    } = *scope;
    require_schema(conn)?;
    crate::emergency_stop::require_emergency_not_active(conn)?;
    let task = load_task(conn, project_id, task_id)?;
    crate::emergency_stop::require_task_emergency_clear(conn, project_id, task_id)?;
    if task.version != expected_version {
        return Err(StorageError::VersionConflict {
            task_id: task.task_id,
            expected: expected_version,
            found: task.version,
        });
    }
    if !task.status.requires_lease() {
        return Ok(());
    }
    let lease = load_lease_tx(conn, task_id)?.ok_or_else(|| StorageError::LeaseNotFound {
        task_id: task_id.to_string(),
    })?;
    if !proof.is_some_and(|p| p.owner == lease.owner && p.lease_epoch == lease.lease_epoch) {
        return Err(StorageError::StaleLease {
            task_id: task_id.to_string(),
        });
    }
    if now >= lease.expires_at {
        return Err(StorageError::LeaseExpired {
            task_id: task_id.to_string(),
        });
    }
    Ok(())
}

fn load_change(
    conn: &Connection,
    project_id: &str,
    change_id: &str,
) -> Result<Option<(i64, FileChange)>, StorageError> {
    Ok(conn
        .query_row(
            "SELECT change_seq, task_id, root, rel_path, kind, preimage, pre_digest,
                    pre_mode, post_digest, state
             FROM task_file_changes WHERE project_id = ?1 AND change_id = ?2",
            params![project_id, change_id],
            |row| {
                let kind = match row.get::<_, String>(4)?.as_str() {
                    "create" => FileChangeKind::Create,
                    "replace" => FileChangeKind::Replace,
                    _ => FileChangeKind::Delete,
                };
                let state = match row.get::<_, String>(9)?.as_str() {
                    "intent" => FileChangeState::Intent,
                    "applied" => FileChangeState::Applied,
                    "reverting" => FileChangeState::Reverting,
                    _ => FileChangeState::Reverted,
                };
                Ok((
                    row.get(0)?,
                    FileChange {
                        change_id: change_id.to_string(),
                        project_id: project_id.to_string(),
                        task_id: row.get(1)?,
                        root: row.get(2)?,
                        rel_path: row.get(3)?,
                        kind,
                        preimage: row.get(5)?,
                        pre_digest: row.get(6)?,
                        pre_mode: row.get(7)?,
                        post_digest: row.get(8)?,
                        state,
                    },
                ))
            },
        )
        .optional()?)
}

fn validate_intent_values(
    change: &NewFileChange<'_>,
    redactor: &dyn PayloadRedactor,
) -> Result<(), StorageError> {
    validate_token("change_id", change.change_id)?;
    // Lossy decoding keeps every UTF-8 secret in binary content intact.
    let preimage = change.preimage.map(String::from_utf8_lossy);
    for text in [change.change_id, change.root, change.rel_path]
        .into_iter()
        .chain(preimage.as_deref())
    {
        let value = Value::String(text.to_string());
        if redactor.redact(&value)? != value {
            return Err(StorageError::FileChange("file_change_secret"));
        }
    }
    if change
        .preimage
        .is_some_and(|bytes| bytes.len() > MAX_FILE_CHANGE_BYTES)
    {
        return Err(StorageError::FileChange("file_change_too_large"));
    }
    Ok(())
}

fn validate_intent_state(
    conn: &Connection,
    scope: &FileChangeScope<'_>,
    change: &NewFileChange<'_>,
    now: i64,
) -> Result<(), StorageError> {
    require_scope(conn, scope, now)?;
    if !load_task(conn, scope.project_id, scope.task_id)?
        .status
        .requires_lease()
    {
        return Err(StorageError::FileChange("file_change_task_inactive"));
    }
    if load_change(conn, scope.project_id, change.change_id)?.is_some() {
        return Err(StorageError::FileChange("file_change_exists"));
    }
    let unresolved: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_file_changes
         WHERE project_id = ?1
           AND rtrim(root, '/') || '/' || rel_path = rtrim(?2, '/') || '/' || ?3
           AND state IN ('intent', 'reverting'))",
        params![scope.project_id, change.root, change.rel_path],
        |row| row.get(0),
    )?;
    if unresolved {
        return Err(StorageError::FileChange("file_change_unresolved"));
    }
    Ok(())
}

impl Database {
    /// The recorded change of this task, if any. Foreign projects and tasks see
    /// nothing.
    pub fn file_change(
        &self,
        project_id: &str,
        task_id: &str,
        change_id: &str,
    ) -> Result<Option<FileChange>, StorageError> {
        require_schema(&self.conn)?;
        Ok(load_change(&self.conn, project_id, change_id)?
            .map(|(_, change)| change)
            .filter(|change| change.task_id == task_id))
    }

    /// Checks whether an intent can currently be recorded without changing storage.
    /// The intent transaction rechecks state because this is not a reservation.
    pub fn check_file_change_intent(
        &self,
        scope: &FileChangeScope<'_>,
        change: &NewFileChange<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(), StorageError> {
        validate_intent_values(change, redactor)?;
        validate_intent_state(&self.conn, scope, change, clock.now_unix_seconds())
    }

    /// Read-only check of the stored change scope: schema, emergency stop,
    /// task, expected version and lease fence at `clock`. Writes nothing.
    pub fn check_file_change_scope(
        &self,
        scope: &FileChangeScope<'_>,
        clock: &dyn Clock,
    ) -> Result<(), StorageError> {
        require_scope(&self.conn, scope, clock.now_unix_seconds())
    }

    /// Commits the intent and inverse before the host touches the file. Only an
    /// active, leased task may start a change. Refuses a reused ID, a path with
    /// an unresolved change and any value the redactor would alter.
    pub fn record_file_change_intent(
        &mut self,
        scope: &FileChangeScope<'_>,
        change: &NewFileChange<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(), StorageError> {
        validate_intent_values(change, redactor)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        validate_intent_state(&tx, scope, change, now)?;
        tx.execute(
            "INSERT INTO task_file_changes
                (project_id, task_id, change_id, root, rel_path, kind, preimage,
                 pre_digest, pre_mode, post_digest, state, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'intent', ?11, ?11)",
            params![
                scope.project_id,
                scope.task_id,
                change.change_id,
                change.root,
                change.rel_path,
                change.kind.as_str(),
                change.preimage,
                change.pre_digest,
                change.pre_mode,
                change.post_digest,
                now
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Moves a change to the state `step` returns. `step` runs inside one
    /// immediate transaction after the scope checks, so an emergency stop or a
    /// second host cannot interleave with its file access. Its second argument
    /// says whether a later unreverted change of the same path exists. If `step`
    /// fails or the commit is lost, the state stays as recorded.
    pub fn update_file_change(
        &mut self,
        scope: &FileChangeScope<'_>,
        change_id: &str,
        clock: &dyn Clock,
        step: impl FnOnce(&FileChange, bool) -> Result<FileChangeState, StorageError>,
    ) -> Result<FileChange, StorageError> {
        self.update_file_change_inner(scope, change_id, clock, None, step)
    }

    /// Like [`Database::update_file_change`], and when the transition moves a
    /// change to `Applied`, records one `file_change_applied` event with the
    /// exact metadata-only payload `change_id`, `rel_path`, `kind` and `state`
    /// in the same transaction. A redactor that would change the payload fails
    /// closed with `file_change_secret` before `step` runs, so no file is
    /// written and the transaction rolls back.
    pub fn update_file_change_recording_applied(
        &mut self,
        scope: &FileChangeScope<'_>,
        change_id: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
        step: impl FnOnce(&FileChange, bool) -> Result<FileChangeState, StorageError>,
    ) -> Result<FileChange, StorageError> {
        self.update_file_change_inner(scope, change_id, clock, Some(redactor), step)
    }

    fn update_file_change_inner(
        &mut self,
        scope: &FileChangeScope<'_>,
        change_id: &str,
        clock: &dyn Clock,
        event_redactor: Option<&dyn PayloadRedactor>,
        step: impl FnOnce(&FileChange, bool) -> Result<FileChangeState, StorageError>,
    ) -> Result<FileChange, StorageError> {
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_scope(&tx, scope, now)?;
        let (seq, mut change) = load_change(&tx, scope.project_id, change_id)?
            .filter(|(_, change)| change.task_id == scope.task_id)
            .ok_or(StorageError::FileChange("file_change_unknown"))?;
        let superseded: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_file_changes
             WHERE project_id = ?1
               AND rtrim(root, '/') || '/' || rel_path = rtrim(?2, '/') || '/' || ?3
               AND change_seq > ?4 AND state <> 'reverted')",
            params![scope.project_id, change.root, change.rel_path, seq],
            |row| row.get(0),
        )?;
        // The event payload is fixed for an `Intent` transition, so build and
        // fail-closed check it before `step` touches the filesystem: a redactor
        // that changes the payload refuses without writing the file.
        let prepared_event = if change.state == FileChangeState::Intent
            && let Some(redactor) = event_redactor
        {
            let payload = json!({
                "change_id": change.change_id,
                "rel_path": change.rel_path,
                "kind": change.kind.as_str(),
                "state": "applied",
            });
            let redacted = redactor.redact(&payload)?;
            if redacted != payload {
                return Err(StorageError::FileChange("file_change_secret"));
            }
            let payload_json = serde_json::to_string(&redacted)?;
            Some((redacted, payload_json))
        } else {
            None
        };
        let next = step(&change, superseded)?;
        if next != change.state {
            if next == FileChangeState::Reverted {
                change.preimage = None;
            }
            tx.execute(
                "UPDATE task_file_changes SET state = ?1, preimage = ?2, updated_at = ?3
                 WHERE change_seq = ?4",
                params![next.as_str(), change.preimage, now, seq],
            )?;
            if change.state == FileChangeState::Intent
                && next == FileChangeState::Applied
                && let Some((redacted, payload_json)) = prepared_event
            {
                let state_version = load_task(&tx, scope.project_id, scope.task_id)?.version;
                insert_event_row_tx(
                    &tx,
                    scope.project_id,
                    scope.task_id,
                    EventType::FileChangeApplied,
                    redacted,
                    &payload_json,
                    state_version,
                    now,
                )?;
            }
            change.state = next;
            tx.commit()?;
        }
        Ok(change)
    }
}
