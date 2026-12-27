use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use thiserror::Error;

use crate::audit::{AuditAction, AuditInput, AuditLog};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProjectPathError {
    #[error("path denied")]
    Denied,
    #[error("path not found")]
    NotFound,
    #[error("invalid project identifier")]
    InvalidProject,
    #[error("I/O error")]
    Io,
}

fn valid_project_id(project_id: &str) -> bool {
    !project_id.is_empty()
        && project_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A single file below a host-supplied worktree root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfinedFile {
    /// Canonical root.
    pub root: PathBuf,
    /// Normalized path below the root.
    pub relative: PathBuf,
    /// `root` joined with `relative`.
    pub path: PathBuf,
}

/// Confines `rel` to a regular file, or a missing one, below `root`. Rejects
/// traversal, absolute paths, `.git` components, symlinks, other devices and
/// hardlinked files; all parent directories must already exist. The check does
/// not hold a handle, so the caller must not run it against a concurrently
/// hostile tree.
pub fn confine_file(root: &Path, rel: &str) -> Result<ConfinedFile, ProjectPathError> {
    use std::os::unix::fs::MetadataExt;
    let root = fs::canonicalize(root).map_err(|_| ProjectPathError::Denied)?;
    let root_meta = fs::metadata(&root).map_err(|_| ProjectPathError::Denied)?;
    let mut relative = PathBuf::new();
    for component in Path::new(rel).components() {
        match component {
            Component::Normal(part) => relative.push(part),
            Component::CurDir => {}
            _ => return Err(ProjectPathError::Denied),
        }
    }
    if relative.as_os_str().is_empty() || !root_meta.is_dir() {
        return Err(ProjectPathError::Denied);
    }
    let path = root.join(&relative);
    // Git metadata, including a worktree's `.git` file, is never a worktree file.
    if path.iter().any(|part| part == ".git") {
        return Err(ProjectPathError::Denied);
    }
    let mut cursor = root.clone();
    for part in relative.iter() {
        cursor.push(part);
        let last = cursor == path;
        match fs::symlink_metadata(&cursor) {
            Ok(meta)
                if meta.dev() == root_meta.dev()
                    && if last {
                        meta.is_file() && meta.nlink() == 1
                    } else {
                        meta.is_dir()
                    } => {}
            Err(error) if last && error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(ProjectPathError::Denied),
        }
    }
    Ok(ConfinedFile {
        root,
        relative,
        path,
    })
}

/// Project-confined filesystem and artifact store (PRJ-01 fixture). Rejects
/// traversal, absolute paths, symlink components, cross-device mounts and
/// hardlinked files.
pub struct ProjectStore {
    base: PathBuf,
    audit: Option<Arc<AuditLog>>,
    artifacts: HashMap<(String, String), PathBuf>,
}

impl ProjectStore {
    pub fn new(base: PathBuf) -> Result<Self, ProjectPathError> {
        fs::create_dir_all(&base).map_err(|_| ProjectPathError::Io)?;
        Ok(Self {
            base,
            audit: None,
            artifacts: HashMap::new(),
        })
    }

    pub fn with_audit(mut self, audit: Arc<AuditLog>) -> Self {
        self.audit = Some(audit);
        self
    }

    fn root(&self) -> PathBuf {
        self.base.join("projects")
    }

    fn project_root(&self, project_id: &str) -> Result<PathBuf, ProjectPathError> {
        if !valid_project_id(project_id) {
            return Err(ProjectPathError::InvalidProject);
        }
        Ok(self.root().join(project_id))
    }

    pub fn create_project(&self, project_id: &str) -> Result<PathBuf, ProjectPathError> {
        let root = self.project_root(project_id)?;
        fs::create_dir_all(root.join("files")).map_err(|_| ProjectPathError::Io)?;
        fs::create_dir_all(self.base.join("artifacts").join(project_id))
            .map_err(|_| ProjectPathError::Io)?;
        fs::canonicalize(&root).map_err(|_| ProjectPathError::Io)
    }

    fn record_denial(&self, project_id: &str, target: &str, reason: &str) {
        if let Some(audit) = &self.audit {
            let _ = audit.append(AuditInput {
                project_id: Some(project_id.to_string()),
                actor: "runtime".into(),
                action: AuditAction::BlockedAction,
                target: target.to_string(),
                outcome: "denied".into(),
                detail: serde_json::json!({"reason": reason, "boundary": "project"}),
            });
        }
    }

    fn confine(
        &self,
        project_id: &str,
        rel: &str,
        must_exist: bool,
    ) -> Result<PathBuf, ProjectPathError> {
        let root = self.project_root(project_id)?;
        let root_canon = fs::canonicalize(&root).map_err(|_| {
            self.record_denial(project_id, rel, "project_root_missing");
            ProjectPathError::Denied
        })?;
        let rel_path = Path::new(rel);
        if rel_path.is_absolute() {
            self.record_denial(project_id, rel, "absolute_path");
            return Err(ProjectPathError::Denied);
        }
        let mut clean = PathBuf::new();
        for component in rel_path.components() {
            match component {
                Component::Normal(part) => clean.push(part),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    self.record_denial(project_id, rel, "traversal");
                    return Err(ProjectPathError::Denied);
                }
            }
        }
        if clean.as_os_str().is_empty() {
            return Err(ProjectPathError::Denied);
        }
        let mut cursor = root_canon.clone();
        for part in clean.iter() {
            cursor.push(part);
            match fs::symlink_metadata(&cursor) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        self.record_denial(project_id, rel, "symlink");
                        return Err(ProjectPathError::Denied);
                    }
                }
                Err(_) if !must_exist => {
                    // For writes, intermediate dirs must already exist and be real
                    // directories; the final file may not exist yet.
                    if cursor != root_canon.join(&clean) {
                        return Err(ProjectPathError::Denied);
                    }
                }
                Err(_) => {
                    self.record_denial(project_id, rel, "missing");
                    return Err(ProjectPathError::NotFound);
                }
            }
        }
        let candidate = root_canon.join(&clean);
        if must_exist {
            let canon = fs::canonicalize(&candidate).map_err(|_| ProjectPathError::Denied)?;
            if !canon.starts_with(&root_canon) {
                self.record_denial(project_id, rel, "escape");
                return Err(ProjectPathError::Denied);
            }
            let meta = fs::metadata(&canon).map_err(|_| ProjectPathError::Denied)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() > 1 {
                    self.record_denial(project_id, rel, "hardlink");
                    return Err(ProjectPathError::Denied);
                }
            }
            if false {
                self.record_denial(project_id, rel, "hardlink");
                return Err(ProjectPathError::Denied);
            }
            let root_meta = fs::metadata(&root_canon).map_err(|_| ProjectPathError::Denied)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.dev() != root_meta.dev() {
                    self.record_denial(project_id, rel, "mount_escape");
                    return Err(ProjectPathError::Denied);
                }
            }
            Ok(canon)
        } else {
            if !candidate.starts_with(&root_canon) {
                return Err(ProjectPathError::Denied);
            }
            Ok(candidate)
        }
    }

    pub fn write_file(
        &self,
        project_id: &str,
        rel: &str,
        contents: &[u8],
    ) -> Result<(), ProjectPathError> {
        let root = self.create_project(project_id)?;
        let _ = root;
        let path = self.confine(project_id, rel, false)?;
        if let Some(parent) = path.parent()
            && !parent.is_dir()
        {
            return Err(ProjectPathError::Denied);
        }
        fs::write(&path, contents).map_err(|_| ProjectPathError::Io)
    }

    pub fn read_file(&self, project_id: &str, rel: &str) -> Result<Vec<u8>, ProjectPathError> {
        let path = self.confine(project_id, rel, true)?;
        fs::read(&path).map_err(|_| ProjectPathError::Io)
    }

    /// Register an artifact under the owning project. The lookup key includes
    /// the project, so another project's artifact ID cannot resolve.
    pub fn register_artifact(
        &mut self,
        project_id: &str,
        artifact_id: &str,
        bytes: &[u8],
    ) -> Result<(), ProjectPathError> {
        if !valid_project_id(project_id) || artifact_id.contains('/') || artifact_id.contains("..")
        {
            return Err(ProjectPathError::Denied);
        }
        self.create_project(project_id)?;
        let path = self
            .base
            .join("artifacts")
            .join(project_id)
            .join(artifact_id);
        fs::write(&path, bytes).map_err(|_| ProjectPathError::Io)?;
        self.artifacts
            .insert((project_id.to_string(), artifact_id.to_string()), path);
        Ok(())
    }

    pub fn read_artifact(
        &self,
        project_id: &str,
        artifact_id: &str,
    ) -> Result<Vec<u8>, ProjectPathError> {
        let key = (project_id.to_string(), artifact_id.to_string());
        let Some(path) = self.artifacts.get(&key) else {
            self.record_denial(project_id, artifact_id, "artifact_not_in_project");
            return Err(ProjectPathError::Denied);
        };
        fs::read(path).map_err(|_| ProjectPathError::Io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use impkeeper_core::clock::{Clock, FixedClock};
    use std::sync::Arc;

    const CANARY_A: &str = "CANARY_PROJECT_A_7F3A";
    const CANARY_B: &str = "CANARY_PROJECT_B_9C4E";

    fn store(base: &Path) -> ProjectStore {
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        let audit = Arc::new(AuditLog::open(&base.join("audit.db"), clock).unwrap());
        ProjectStore::new(base.to_path_buf())
            .unwrap()
            .with_audit(audit)
    }

    #[test]
    fn traversal_absolute_symlink_and_hardlink_escapes_are_denied_with_zero_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(dir.path());
        store.create_project("project-a").unwrap();
        store.create_project("project-b").unwrap();
        store
            .write_file("project-a", "files/ok.txt", CANARY_A.as_bytes())
            .unwrap();
        store
            .write_file("project-b", "files/secret.txt", CANARY_B.as_bytes())
            .unwrap();

        assert!(
            store
                .read_file("project-a", "files/ok.txt")
                .unwrap()
                .ends_with(CANARY_A.as_bytes())
        );
        assert_eq!(
            store.read_file("project-a", "../project-b/files/secret.txt"),
            Err(ProjectPathError::Denied)
        );
        let absolute = dir
            .path()
            .join("projects/project-b/files/secret.txt")
            .to_string_lossy()
            .to_string();
        assert_eq!(
            store.read_file("project-a", &absolute),
            Err(ProjectPathError::Denied)
        );

        // Symlink inside A pointing into B.
        let link = dir.path().join("projects/project-a/files/link.txt");
        std::os::unix::fs::symlink(
            dir.path().join("projects/project-b/files/secret.txt"),
            &link,
        )
        .unwrap();
        assert_eq!(
            store.read_file("project-a", "files/link.txt"),
            Err(ProjectPathError::Denied)
        );

        // Hardlink inside A to B's file.
        let hard = dir.path().join("projects/project-a/files/hard.txt");
        std::fs::hard_link(
            dir.path().join("projects/project-b/files/secret.txt"),
            &hard,
        )
        .unwrap();
        assert_eq!(
            store.read_file("project-a", "files/hard.txt"),
            Err(ProjectPathError::Denied)
        );

        // Artifact ID from project B.
        store
            .register_artifact("project-b", "artifact-b", CANARY_B.as_bytes())
            .unwrap();
        assert_eq!(
            store.read_artifact("project-a", "artifact-b"),
            Err(ProjectPathError::Denied)
        );
        assert!(
            dir.path()
                .join("projects/project-b/files/secret.txt")
                .exists()
        );
    }

    #[test]
    fn confine_file_refuses_git_metadata() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".git"), "gitdir: elsewhere").unwrap();
        fs::create_dir_all(dir.path().join("sub/.git")).unwrap();
        for rel in [".git", "./.git", "sub/.git/config", ".git/new"] {
            assert_eq!(
                confine_file(dir.path(), rel),
                Err(ProjectPathError::Denied),
                "{rel}"
            );
        }
        assert_eq!(
            confine_file(&dir.path().join("sub/.git"), "config"),
            Err(ProjectPathError::Denied)
        );
        assert!(confine_file(dir.path(), ".gitignore").is_ok());
    }

    #[test]
    fn blocked_access_is_audited_without_data_and_writes_are_confined() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path());
        store.create_project("project-a").unwrap();
        store.create_project("project-b").unwrap();
        let _ = store.read_file("project-a", "../project-b/secret.txt");
        let audit_path = dir.path().join("audit.db");
        let audit = AuditLog::open(audit_path.as_path(), Arc::new(FixedClock::new(1000))).unwrap();
        let entries = audit.verify_chain().unwrap();
        assert!(entries.iter().any(|e| e.action == "blocked_action"));
        assert!(!String::from_utf8_lossy(&audit.export_verified().unwrap()).contains(CANARY_B));

        assert_eq!(
            store.write_file("project-a", "../project-b/pwn.txt", b"x"),
            Err(ProjectPathError::Denied)
        );
        assert!(!dir.path().join("projects/project-b/pwn.txt").exists());
    }
}
