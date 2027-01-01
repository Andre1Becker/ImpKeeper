//! Reversible worktree file changes (Q275, ADR 0182): library operations and
//! their read-only preview. Every write in either direction needs a WP02 policy
//! `Allow`; apply is also admitted against the per-task impact budget (ADR 0183).
//! The headless CLI `impkeeper file-change` is the production caller.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use impkeeper_core::clock::Clock;
use impkeeper_core::impact::ImpactDeclaration;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_security::paths::{ConfinedFile, confine_file};
use impkeeper_security::policy::{Decision, PolicyRequest, Profile, RiskTier};
use impkeeper_storage::{
    FileChange, FileChangeKind, FileChangeScope, FileChangeState, ImpactAdmissionOutcome,
    MAX_FILE_CHANGE_BYTES, NewFileChange, StorageError,
};
use sha2::{Digest, Sha256};

use crate::{ImpactActionDraft, Orchestrator, OrchestratorError, impact_budget_approval_scope};

/// Operation label evaluated against the WP02 project policy.
pub const FILE_CHANGE_OPERATION: &str = "file_change";

/// Read-only result of one previewed file change. Never carries file contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChangePreview {
    pub change_id: String,
    pub root: String,
    pub rel_path: String,
    pub kind: FileChangeKind,
    pub pre_digest: Option<String>,
    pub pre_mode: Option<u32>,
    pub post_digest: Option<String>,
    /// False only for an already applied identical change.
    pub would_write: bool,
    /// True when a configured impact budget would park the task and no
    /// decided approval of the exact scope exists. Preview never parks.
    pub impact_wait: bool,
}

/// One change to one file.
#[derive(Clone, Copy)]
pub enum FileEdit<'a> {
    Create(&'a [u8]),
    Replace(&'a [u8]),
    Delete,
}

/// Omits the new contents: file contents do not belong in logs.
impl std::fmt::Debug for FileEdit<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Create(_) => f.write_str("Create(..)"),
            Self::Replace(_) => f.write_str("Replace(..)"),
            Self::Delete => f.write_str("Delete"),
        }
    }
}

struct Current {
    bytes: Vec<u8>,
    mode: u32,
}

fn refused(label: &'static str) -> StorageError {
    StorageError::FileChange(label)
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn confine(root: &Path, rel: &str) -> Result<ConfinedFile, StorageError> {
    confine_file(root, rel).map_err(|_| refused("file_change_path_denied"))
}

fn read(path: &Path) -> Result<Option<Current>, StorageError> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(refused("file_change_io")),
    };
    let meta = file.metadata().map_err(|_| refused("file_change_io"))?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_CHANGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| refused("file_change_io"))?;
    if bytes.len() > MAX_FILE_CHANGE_BYTES {
        return Err(refused("file_change_too_large"));
    }
    Ok(Some(Current {
        bytes,
        mode: meta.permissions().mode() & 0o7777,
    }))
}

/// Atomically replaces the file with `contents`, or removes it for `None`. An
/// error means the file is unchanged; [`sync_parent`] makes success durable.
fn write(path: &Path, contents: Option<&[u8]>, mode: Option<u32>) -> std::io::Result<()> {
    let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    match contents {
        None => fs::remove_file(path)?,
        Some(contents) => {
            let nanos = std::time::UNIX_EPOCH
                .elapsed()
                .map_or(0, |elapsed| elapsed.as_nanos());
            let temp = parent.join(format!(".impkeeper-tmp-{}-{nanos}", std::process::id()));
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(if mode.is_some() { 0o600 } else { 0o666 })
                .open(&temp)?;
            let written = file
                .write_all(contents)
                .and_then(|()| match mode {
                    Some(mode) => file.set_permissions(fs::Permissions::from_mode(mode)),
                    None => Ok(()),
                })
                .and_then(|()| file.sync_all())
                .and_then(|()| fs::rename(&temp, path));
            if written.is_err() {
                let _ = fs::remove_file(&temp);
            }
            written?;
        }
    }
    Ok(())
}

fn sync_parent(path: &Path) -> Result<(), StorageError> {
    path.parent()
        .ok_or(std::io::ErrorKind::InvalidInput.into())
        .and_then(|parent| fs::File::open(parent)?.sync_all())
        .map_err(|_: std::io::Error| refused("file_change_io"))
}

impl Orchestrator {
    /// Stored steering invalidations against the host-supplied checkpoint steps
    /// (same labels and order as the task dispatch gate): an empty binding
    /// fails `task_dispatch_invalid`, an invalidated step fails
    /// `steering_invalidated`. File changes consume no WP02 approval, so no
    /// approval id is bound.
    fn check_file_change_steering(
        &self,
        scope: &FileChangeScope<'_>,
    ) -> Result<(), OrchestratorError> {
        if scope.steps.is_empty() {
            return Err(OrchestratorError::Authority("task_dispatch_invalid"));
        }
        let records = self.db.list_steering(scope.project_id, scope.task_id)?;
        if records.iter().any(|record| {
            record
                .invalidated_steps
                .iter()
                .any(|step| scope.steps.contains(step))
        }) {
            return Err(OrchestratorError::Authority("steering_invalidated"));
        }
        Ok(())
    }

    /// Only `Allow` from the host policy permits a write. `Ask` is refused:
    /// no approval flow exists for this operation. The profile is the
    /// project's stored effective autonomy level, read at each call
    /// (ADR 0193); a caller cannot declare one.
    fn require_file_change_policy(&self, project_id: &str) -> Result<(), StorageError> {
        let unavailable = || refused("file_change_autonomy_unavailable");
        let stored = self
            .db
            .effective_autonomy(project_id)
            .map_err(|_| unavailable())?;
        let profile = match stored.level {
            "observer" => Profile::Observer,
            "assistant" => Profile::Assistant,
            "developer" => Profile::Developer,
            "operator" => Profile::Operator,
            "autonomous" => Profile::Autonomous,
            _ => return Err(unavailable()),
        };
        match self.host_policy.evaluate(&PolicyRequest {
            profile,
            risk: RiskTier::R2Modify,
            operation: FILE_CHANGE_OPERATION.to_string(),
            caller_project: project_id.to_string(),
            target_project: project_id.to_string(),
            isolation_required: false,
            isolation_satisfied: true,
            budget_exhausted: false,
            untrusted_context: None,
        }) {
            Decision::Allow { .. } => Ok(()),
            Decision::Ask { .. } => Err(refused("file_change_approval_required")),
            Decision::Deny { .. } => Err(refused("file_change_policy_denied")),
        }
    }

    /// Read-only preview of an apply: runs the same checks without writing a
    /// file, intent, admission, event or task version.
    #[allow(clippy::too_many_arguments)]
    pub fn preview_file_change(
        &self,
        root: &Path,
        scope: &FileChangeScope<'_>,
        change_id: &str,
        rel: &str,
        edit: FileEdit<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<FileChangePreview, OrchestratorError> {
        let target = confine(root, rel)?;
        let (kind, contents) = match edit {
            FileEdit::Create(bytes) => (FileChangeKind::Create, Some(bytes)),
            FileEdit::Replace(bytes) => (FileChangeKind::Replace, Some(bytes)),
            FileEdit::Delete => (FileChangeKind::Delete, None),
        };
        if contents.is_some_and(|bytes| bytes.len() > MAX_FILE_CHANGE_BYTES) {
            return Err(refused("file_change_too_large").into());
        }
        let post_digest = contents.map(digest);
        let (Some(root), Some(rel_path)) = (target.root.to_str(), target.relative.to_str()) else {
            return Err(refused("file_change_path_denied").into());
        };
        if let Some(change) = self
            .db
            .file_change(scope.project_id, scope.task_id, change_id)?
        {
            self.db.check_file_change_scope(scope, clock)?;
            self.check_file_change_steering(scope)?;
            let same = change.root == root
                && change.rel_path == rel_path
                && change.kind == kind
                && change.post_digest == post_digest;
            return match change.state {
                FileChangeState::Applied if same => Ok(FileChangePreview {
                    change_id: change.change_id,
                    root: change.root,
                    rel_path: change.rel_path,
                    kind: change.kind,
                    pre_digest: change.pre_digest,
                    pre_mode: change.pre_mode,
                    post_digest: change.post_digest,
                    would_write: false,
                    impact_wait: false,
                }),
                FileChangeState::Intent | FileChangeState::Reverting => {
                    Err(refused("file_change_unresolved").into())
                }
                _ => Err(refused("file_change_exists").into()),
            };
        }
        let current = read(&target.path)?;
        if current.is_some() == (kind == FileChangeKind::Create) {
            return Err(refused("file_change_precondition").into());
        }
        self.require_file_change_policy(scope.project_id)?;
        let pre_digest = current.as_ref().map(|current| digest(&current.bytes));
        let mode = current.as_ref().map(|current| current.mode);
        let intent = NewFileChange {
            change_id,
            root,
            rel_path,
            kind,
            preimage: current.as_ref().map(|current| current.bytes.as_slice()),
            pre_digest: pre_digest.as_deref(),
            pre_mode: mode,
            post_digest: post_digest.as_deref(),
        };
        self.db
            .check_file_change_intent(scope, &intent, clock, redactor)?;
        self.check_file_change_steering(scope)?;
        let impact_wait = self.preview_impact_wait(scope, change_id, rel_path)?;
        Ok(FileChangePreview {
            change_id: change_id.to_string(),
            root: root.to_string(),
            rel_path: rel_path.to_string(),
            kind,
            pre_digest,
            pre_mode: mode,
            post_digest,
            would_write: true,
            impact_wait,
        })
    }

    /// Read-only mirror of apply's impact admission: reports whether a
    /// configured budget would park the task. Writes nothing.
    fn preview_impact_wait(
        &self,
        scope: &FileChangeScope<'_>,
        change_id: &str,
        rel_path: &str,
    ) -> Result<bool, OrchestratorError> {
        let policy = self.host_policy.clone();
        if policy.impact_budget_for(scope.project_id).is_none() {
            return Ok(false);
        }
        let declaration = ImpactDeclaration {
            changed_files: vec![rel_path.to_string()],
            ..ImpactDeclaration::default()
        };
        let action_id = format!("{FILE_CHANGE_OPERATION}:{change_id}");
        let evaluation = self.evaluate_impact_budget(
            scope.project_id,
            scope.task_id,
            &action_id,
            FILE_CHANGE_OPERATION,
            &declaration,
            &policy,
        )?;
        if evaluation.within_budget() {
            return Ok(false);
        }
        let effective = self.resolved_impact_budget(&policy, scope.project_id);
        let approval = impact_budget_approval_scope(
            scope.project_id,
            scope.task_id,
            &action_id,
            &declaration,
            &effective,
            &evaluation.exceeded,
        );
        Ok(self
            .db
            .decided_impact_approval(&approval.request_hash())?
            .is_none())
    }

    /// Records the inverse of `edit`, then applies it below `root`. Repeating an
    /// applied request returns its record without writing; an unresolved one is
    /// never retried. A change known not to have written is closed as
    /// `Reverted` and still returns its error.
    ///
    /// A new change needs a policy `Allow` for the project's effective level. With a configured
    /// impact budget the path is admitted before the intent; over budget the
    /// task parks in the `budget` wait and `file_change_impact_wait` is
    /// returned. An admitted path counts even if the write then fails.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_file_change(
        &mut self,
        root: &Path,
        scope: &FileChangeScope<'_>,
        change_id: &str,
        rel: &str,
        edit: FileEdit<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<FileChange, OrchestratorError> {
        let target = confine(root, rel)?;
        let (kind, contents) = match edit {
            FileEdit::Create(bytes) => (FileChangeKind::Create, Some(bytes)),
            FileEdit::Replace(bytes) => (FileChangeKind::Replace, Some(bytes)),
            FileEdit::Delete => (FileChangeKind::Delete, None),
        };
        if contents.is_some_and(|bytes| bytes.len() > MAX_FILE_CHANGE_BYTES) {
            return Err(refused("file_change_too_large").into());
        }
        let post_digest = contents.map(digest);
        let (Some(root), Some(rel_path)) = (target.root.to_str(), target.relative.to_str()) else {
            return Err(refused("file_change_path_denied").into());
        };
        if self
            .db
            .file_change(scope.project_id, scope.task_id, change_id)?
            .is_some()
        {
            self.db.check_file_change_scope(scope, clock)?;
            self.check_file_change_steering(scope)?;
            return Ok(self
                .db
                .update_file_change(scope, change_id, clock, |change, _| {
                    let same = change.root == root
                        && change.rel_path == rel_path
                        && change.kind == kind
                        && change.post_digest == post_digest;
                    match change.state {
                        FileChangeState::Applied if same => Ok(change.state),
                        FileChangeState::Intent | FileChangeState::Reverting => {
                            Err(refused("file_change_unresolved"))
                        }
                        _ => Err(refused("file_change_exists")),
                    }
                })?);
        }
        let current = read(&target.path)?;
        if current.is_some() == (kind == FileChangeKind::Create) {
            return Err(refused("file_change_precondition").into());
        }
        self.require_file_change_policy(scope.project_id)?;
        let pre_digest = current.as_ref().map(|current| digest(&current.bytes));
        let mode = current.as_ref().map(|current| current.mode);
        let intent = NewFileChange {
            change_id,
            root,
            rel_path,
            kind,
            preimage: current.as_ref().map(|current| current.bytes.as_slice()),
            pre_digest: pre_digest.as_deref(),
            pre_mode: mode,
            post_digest: post_digest.as_deref(),
        };
        self.db
            .check_file_change_intent(scope, &intent, clock, redactor)?;
        self.check_file_change_steering(scope)?;
        let Some(proof) = scope.proof else {
            return Err(refused("file_change_task_inactive").into());
        };
        let declaration = ImpactDeclaration {
            changed_files: vec![rel_path.to_string()],
            ..ImpactDeclaration::default()
        };
        let admission = self.admit_host_action(
            &ImpactActionDraft {
                project_id: scope.project_id,
                task_id: scope.task_id,
                action_id: &format!("{FILE_CHANGE_OPERATION}:{change_id}"),
                operation: FILE_CHANGE_OPERATION,
                declaration: &declaration,
                approval_id: None,
                approval_expires_at: None,
            },
            proof,
            clock,
            redactor,
        )?;
        if let Some(ImpactAdmissionOutcome::WaitingApproval { .. }) = admission {
            return Err(refused("file_change_impact_wait").into());
        }
        self.db
            .record_file_change_intent(scope, &intent, clock, redactor)?;
        let mut unwritten = None;
        let change = self.db.update_file_change_recording_applied(
            scope,
            change_id,
            clock,
            redactor,
            |change, _| {
                if change.state != FileChangeState::Intent {
                    return Err(refused("file_change_unresolved"));
                }
                let attempt = (|| {
                    let target = confine(&target.root, &change.rel_path)?;
                    if read(&target.path)?.map(|current| digest(&current.bytes))
                        != change.pre_digest
                    {
                        return Err(refused("file_change_diverged"));
                    }
                    write(&target.path, contents, mode).map_err(|_| refused("file_change_io"))?;
                    Ok(target.path)
                })();
                match attempt {
                    Ok(path) => {
                        sync_parent(&path)?;
                        Ok(FileChangeState::Applied)
                    }
                    Err(error) => {
                        unwritten = Some(error);
                        Ok(FileChangeState::Reverted)
                    }
                }
            },
        )?;
        match unwritten {
            Some(error) => Err(error.into()),
            None => Ok(change),
        }
    }

    /// Restores the preimage only while the file still has the recorded post
    /// digest. An unresolved change whose file already has the pre digest is
    /// settled without a write, so repeating a revert never writes twice.
    pub fn revert_file_change(
        &mut self,
        root: &Path,
        scope: &FileChangeScope<'_>,
        change_id: &str,
        clock: &dyn Clock,
    ) -> Result<FileChange, OrchestratorError> {
        // The file's state: `Reverting` still needs the write, `Reverted` does not.
        let inspect = |change: &FileChange, superseded: bool| {
            if change.state == FileChangeState::Reverted {
                return Ok((FileChangeState::Reverted, None));
            }
            let target = confine(root, &change.rel_path)?;
            if target.root.to_str() != Some(change.root.as_str()) {
                return Err(refused("file_change_root_mismatch"));
            }
            if superseded {
                return Err(refused("file_change_superseded"));
            }
            let current = read(&target.path)?;
            let found = current.as_ref().map(|current| digest(&current.bytes));
            if change.state != FileChangeState::Applied && found == change.pre_digest {
                Ok((FileChangeState::Reverted, None))
            } else if found == change.post_digest {
                let mode = current.map(|current| current.mode).or(change.pre_mode);
                Ok((FileChangeState::Reverting, Some((target.path, mode))))
            } else {
                Err(refused("file_change_diverged"))
            }
        };
        // Decided up front, applied inside the transaction: a refused revert
        // must not move the state, while settling without a write needs none.
        let permit = self.require_file_change_policy(scope.project_id);
        // The explicit check keeps the fixed label before the transaction
        // closure; `update_file_change` rechecks the same scope and lease.
        self.db.check_file_change_scope(scope, clock)?;
        self.check_file_change_steering(scope)?;
        let change =
            self.db
                .update_file_change(scope, change_id, clock, |change, superseded| {
                    let state = inspect(change, superseded)?.0;
                    if state == FileChangeState::Reverting {
                        permit?;
                    }
                    Ok(state)
                })?;
        if change.state == FileChangeState::Reverted {
            return Ok(change);
        }
        Ok(self
            .db
            .update_file_change(scope, change_id, clock, |change, superseded| {
                if let (_, Some((path, mode))) = inspect(change, superseded)? {
                    write(&path, change.preimage.as_deref(), mode)
                        .map_err(|_| refused("file_change_io"))?;
                    sync_parent(&path)?;
                }
                Ok(FileChangeState::Reverted)
            })?)
    }
}
