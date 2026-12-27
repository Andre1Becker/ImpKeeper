//! Reversible worktree file changes (Q275, ADR 0182): a library-host operation.
//! No runner, service or UI calls it.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_security::paths::{ConfinedFile, confine_file};
use impkeeper_storage::{
    FileChange, FileChangeKind, FileChangeScope, FileChangeState, MAX_FILE_CHANGE_BYTES,
    NewFileChange, StorageError,
};
use sha2::{Digest, Sha256};

use crate::{Orchestrator, OrchestratorError};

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
    /// Records the inverse of `edit`, then applies it below `root`. Repeating an
    /// applied request returns its record without writing; an unresolved one is
    /// never retried. A change known not to have written is closed as
    /// `Reverted` and still returns its error.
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
        let pre_digest = current.as_ref().map(|current| digest(&current.bytes));
        let mode = current.as_ref().map(|current| current.mode);
        self.db.record_file_change_intent(
            scope,
            &NewFileChange {
                change_id,
                root,
                rel_path,
                kind,
                preimage: current.as_ref().map(|current| current.bytes.as_slice()),
                pre_digest: pre_digest.as_deref(),
                pre_mode: mode,
                post_digest: post_digest.as_deref(),
            },
            clock,
            redactor,
        )?;
        let mut unwritten = None;
        let change = self
            .db
            .update_file_change(scope, change_id, clock, |change, _| {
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
            })?;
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
        let change =
            self.db
                .update_file_change(scope, change_id, clock, |change, superseded| {
                    Ok(inspect(change, superseded)?.0)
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
