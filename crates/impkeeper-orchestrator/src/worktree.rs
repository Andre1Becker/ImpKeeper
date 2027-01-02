//! Isolated per-task Git worktrees and bounded worktree diffs (FT-04a, ADR 0233).
//! Fixture/loopback helpers over the host `git` binary: no network, no shell,
//! hooks disabled, and no write to the checkout working tree.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use impkeeper_core::redaction::PayloadRedactor;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Largest diff text returned for one applied worktree patch.
pub const MAX_WORKTREE_DIFF_BYTES: usize = 8192;

/// Result of allocating or reusing one isolated task worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeAllocation {
    pub root: PathBuf,
    pub base_commit: String,
    pub reused: bool,
}

/// Bounded diff of the applied worktree paths; `truncated` is honest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeDiff {
    pub diff: String,
    pub truncated: bool,
}

fn git_output(repo: &Path, args: &[&OsStr]) -> Result<std::process::Output, &'static str> {
    Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|_| "worktree_unavailable")
}

fn git(repo: &Path, args: &[&str]) -> Result<std::process::Output, &'static str> {
    let os: Vec<&OsStr> = args.iter().map(|arg| OsStr::new(*arg)).collect();
    git_output(repo, &os)
}

fn trimmed_stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn valid_relative_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 160
        && !path.starts_with('/')
        && !path.ends_with('/')
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
}

fn registered_worktrees(repo: &Path) -> Result<Vec<PathBuf>, &'static str> {
    let listed = git(repo, &["worktree", "list", "--porcelain"])?;
    if !listed.status.success() {
        return Err("worktree_unavailable");
    }
    Ok(String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(|path| std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path)))
        .collect())
}

/// Allocates (or reuses) the isolated Git worktree of one task attempt at
/// `<location_root>/<project>-<task>-a<attempt>` from `base_commit` of the
/// checkout at `repo_root`. The location must be outside the checkout; a
/// pre-existing target with changes is refused `worktree_target_dirty` with
/// zero overwrite; a clean registered worktree at the same base commit is
/// reused; every other existing target is refused `worktree_target_exists`.
pub fn allocate_task_worktree(
    repo_root: &Path,
    location_root: &Path,
    project_id: &str,
    task_id: &str,
    attempt: u32,
    base_commit: &str,
) -> Result<WorktreeAllocation, &'static str> {
    if !valid_name(project_id) || !valid_name(task_id) {
        return Err("worktree_location_invalid");
    }
    if base_commit.is_empty() || base_commit.len() > 128 || base_commit.starts_with('-') {
        return Err("worktree_base_invalid");
    }
    let repo = std::fs::canonicalize(repo_root).map_err(|_| "worktree_unavailable")?;
    let location = std::fs::canonicalize(location_root).map_err(|_| "worktree_location_invalid")?;
    if !location.is_dir() {
        return Err("worktree_location_invalid");
    }
    let target = location.join(format!("{project_id}-{task_id}-a{attempt}"));
    if target.starts_with(&repo) || location.starts_with(&repo) {
        return Err("worktree_location_invalid");
    }
    let resolved = git(
        &repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{base_commit}^{{commit}}"),
        ],
    )
    .map_err(|_| "worktree_unavailable")?;
    if !resolved.status.success() {
        return Err("worktree_base_invalid");
    }
    let base_sha = trimmed_stdout(&resolved);
    if base_sha.is_empty() {
        return Err("worktree_base_invalid");
    }
    match std::fs::symlink_metadata(&target) {
        Ok(_) => {
            let inside = git(&target, &["rev-parse", "--is-inside-work-tree"])
                .map_err(|_| "worktree_target_exists")?;
            if !inside.status.success() || trimmed_stdout(&inside) != "true" {
                return Err("worktree_target_exists");
            }
            let status = git(&target, &["status", "--porcelain", "--untracked-files=all"])?;
            if !status.status.success() {
                return Err("worktree_target_exists");
            }
            if !status.stdout.is_empty() {
                return Err("worktree_target_dirty");
            }
            let target_canon =
                std::fs::canonicalize(&target).map_err(|_| "worktree_target_exists")?;
            if !registered_worktrees(&repo)?.contains(&target_canon) {
                return Err("worktree_target_exists");
            }
            let head = git(&target, &["rev-parse", "HEAD"])?;
            if !head.status.success() || trimmed_stdout(&head) != base_sha {
                return Err("worktree_target_exists");
            }
            Ok(WorktreeAllocation {
                root: target_canon,
                base_commit: base_sha,
                reused: true,
            })
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let args: [&OsStr; 6] = [
                OsStr::new("worktree"),
                OsStr::new("add"),
                OsStr::new("--detach"),
                OsStr::new("--"),
                target.as_os_str(),
                OsStr::new(base_commit),
            ];
            let added = git_output(&repo, &args)?;
            if !added.status.success() {
                return Err("worktree_unavailable");
            }
            let root = std::fs::canonicalize(&target).map_err(|_| "worktree_unavailable")?;
            Ok(WorktreeAllocation {
                root,
                base_commit: base_sha,
                reused: false,
            })
        }
        Err(_) => Err("worktree_target_exists"),
    }
}

/// Host-triggered cleanup of one allocated worktree. Refuses a dirty worktree
/// (`worktree_target_dirty`) unless `force` is true; the checkout working tree
/// is never touched.
pub fn remove_task_worktree(
    repo_root: &Path,
    worktree_root: &Path,
    force: bool,
) -> Result<(), &'static str> {
    let repo = std::fs::canonicalize(repo_root).map_err(|_| "worktree_unavailable")?;
    let target = std::fs::canonicalize(worktree_root).map_err(|_| "worktree_remove_failed")?;
    if !registered_worktrees(&repo)?.contains(&target) {
        return Err("worktree_remove_failed");
    }
    if !force {
        let status = git(&target, &["status", "--porcelain", "--untracked-files=all"])?;
        if !status.status.success() {
            return Err("worktree_remove_failed");
        }
        if !status.stdout.is_empty() {
            return Err("worktree_target_dirty");
        }
    }
    let mut args: Vec<&OsStr> = vec![OsStr::new("worktree"), OsStr::new("remove")];
    if force {
        args.push(OsStr::new("--force"));
    }
    args.push(target.as_os_str());
    let removed = git_output(&repo, &args)?;
    if !removed.status.success() {
        return Err("worktree_remove_failed");
    }
    Ok(())
}

/// Deterministic token change id of one file change of a runner patch.
pub fn patch_change_id(
    project_id: &str,
    task_id: &str,
    attempt: u32,
    index: usize,
    path: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher
        .update(format!("{project_id}:{task_id}:attempt{attempt}:patch:{index}:{path}").as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest
        .iter()
        .take(12)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("rp{hex}")
}

fn parent_confined_under(root: &Path, path: &Path) -> bool {
    let mut current = path.parent();
    while let Some(parent) = current {
        if parent.exists() {
            return std::fs::canonicalize(parent)
                .is_ok_and(|canonical| canonical.starts_with(root));
        }
        current = parent.parent();
    }
    false
}

/// Bounded, redacted Git diff of only the named worktree-relative paths. Every
/// path must be a valid relative path confined below `root`; outside files, the
/// checkout and unrelated worktree edits are never included. The text is
/// capped at `limit` bytes on a UTF-8 character boundary and `truncated` is
/// honest; a redactor that would change the diff refuses `redaction_failed`.
pub fn bounded_worktree_diff(
    root: &Path,
    paths: &[String],
    redactor: &dyn PayloadRedactor,
    limit: usize,
) -> Result<WorktreeDiff, &'static str> {
    if limit == 0 || paths.is_empty() {
        return Err("worktree_path_invalid");
    }
    let root = std::fs::canonicalize(root).map_err(|_| "worktree_unavailable")?;
    let mut raw = String::new();
    for path in paths {
        if !valid_relative_path(path) {
            return Err("worktree_path_invalid");
        }
        let target = root.join(path);
        if !parent_confined_under(&root, &target) {
            return Err("worktree_path_invalid");
        }
        if target.exists() {
            let canonical = std::fs::canonicalize(&target).map_err(|_| "worktree_path_invalid")?;
            if !canonical.starts_with(&root) {
                return Err("worktree_path_invalid");
            }
        }
        let tracked = git(&root, &["ls-files", "--error-unmatch", "--", path])?;
        let output = if tracked.status.success() {
            git(
                &root,
                &[
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "--unified=3",
                    "HEAD",
                    "--",
                    path,
                ],
            )?
        } else {
            // `git -C <root>` resolves the relative path inside the worktree,
            // so the diff header never embeds the absolute location path.
            let args: [&OsStr; 7] = [
                OsStr::new("diff"),
                OsStr::new("--no-color"),
                OsStr::new("--no-ext-diff"),
                OsStr::new("--no-index"),
                OsStr::new("--"),
                OsStr::new("/dev/null"),
                OsStr::new(path),
            ];
            git_output(&root, &args)?
        };
        if !(output.status.success() || output.status.code() == Some(1)) {
            return Err("worktree_unavailable");
        }
        raw.push_str(&String::from_utf8_lossy(&output.stdout));
        if !raw.ends_with('\n') {
            raw.push('\n');
        }
    }
    let truncated = raw.len() > limit;
    let mut kept = raw;
    if truncated {
        let mut end = limit;
        while !kept.is_char_boundary(end) {
            end -= 1;
        }
        kept.truncate(end);
    }
    if redactor
        .redact(&Value::String(kept.clone()))
        .map_err(|_| "redaction_failed")?
        != Value::String(kept.clone())
    {
        return Err("redaction_failed");
    }
    Ok(WorktreeDiff {
        diff: kept,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use impkeeper_core::redaction::Redactor;

    fn git_fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("checkout");
        std::fs::create_dir_all(&repo).expect("repo dir");
        let run = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args([
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=fixture@example.com",
                ])
                .args(args)
                .status()
                .expect("git");
            assert!(status.success(), "git {args:?}");
        };
        run(&["init", "-q"]);
        std::fs::create_dir_all(repo.join("src")).expect("src");
        std::fs::write(repo.join("src/a.txt"), "old\n").expect("write");
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "base"]);
        dir
    }

    #[test]
    fn allocate_reuses_clean_and_refuses_dirty_target() {
        let dir = git_fixture();
        let repo = dir.path().join("checkout");
        let location = dir.path().join("worktrees");
        std::fs::create_dir_all(&location).expect("location");
        let first = allocate_task_worktree(&repo, &location, "project-a", "task-1", 1, "HEAD")
            .expect("allocate");
        assert!(!first.reused);
        assert!(
            first
                .root
                .starts_with(std::fs::canonicalize(&location).expect("canon"))
        );
        let reused = allocate_task_worktree(&repo, &location, "project-a", "task-1", 1, "HEAD")
            .expect("reuse");
        assert!(reused.reused);
        assert_eq!(reused.root, first.root);
        std::fs::write(first.root.join("foreign.txt"), "pre-existing edit").expect("dirty");
        assert_eq!(
            allocate_task_worktree(&repo, &location, "project-a", "task-1", 1, "HEAD"),
            Err("worktree_target_dirty")
        );
        assert_eq!(
            std::fs::read_to_string(first.root.join("foreign.txt")).expect("read"),
            "pre-existing edit"
        );
        assert_eq!(
            remove_task_worktree(&repo, &first.root, false),
            Err("worktree_target_dirty")
        );
        assert_eq!(
            std::fs::read_to_string(first.root.join("foreign.txt")).expect("still there"),
            "pre-existing edit"
        );
        // The main checkout working tree never received the worktree edit.
        assert!(!repo.join("foreign.txt").exists());
    }

    #[test]
    fn allocation_refuses_location_inside_checkout_and_bad_base() {
        let dir = git_fixture();
        let repo = dir.path().join("checkout");
        assert_eq!(
            allocate_task_worktree(&repo, &repo, "project-a", "task-1", 1, "HEAD"),
            Err("worktree_location_invalid")
        );
        let location = dir.path().join("worktrees");
        std::fs::create_dir_all(&location).expect("location");
        assert_eq!(
            allocate_task_worktree(&repo, &location, "project-a", "task-1", 1, "no-such-commit"),
            Err("worktree_base_invalid")
        );
    }

    #[test]
    fn bounded_diff_covers_only_named_paths_and_reports_truncation() {
        let dir = git_fixture();
        let repo = dir.path().join("checkout");
        let location = dir.path().join("worktrees");
        std::fs::create_dir_all(&location).expect("location");
        let allocation = allocate_task_worktree(&repo, &location, "project-a", "task-1", 1, "HEAD")
            .expect("allocate");
        let root = allocation.root;
        std::fs::write(root.join("src/a.txt"), "new content\n").expect("replace");
        std::fs::write(root.join("src/created.txt"), "created content\n").expect("create");
        std::fs::write(root.join("foreign.txt"), "FOREIGN_SECRET_MARKER\n").expect("foreign");
        let redactor = Redactor::empty();
        let diff = bounded_worktree_diff(
            &root,
            &["src/a.txt".into(), "src/created.txt".into()],
            &redactor,
            MAX_WORKTREE_DIFF_BYTES,
        )
        .expect("diff");
        assert!(!diff.truncated);
        assert!(diff.diff.contains("new content"));
        assert!(diff.diff.contains("created content"));
        assert!(!diff.diff.contains("FOREIGN_SECRET_MARKER"));
        // Neither the absolute worktree location nor its canonical root may
        // leak into the diff header, including the untracked-create entry.
        let location_text = std::fs::canonicalize(&location)
            .expect("canon")
            .to_string_lossy()
            .into_owned();
        let root_text = root.to_string_lossy().into_owned();
        assert!(!diff.diff.contains(&location_text), "{}", diff.diff);
        assert!(!diff.diff.contains(&root_text), "{}", diff.diff);
        assert!(diff.diff.contains("src/created.txt"));
        let truncated = bounded_worktree_diff(
            &root,
            &["src/a.txt".into(), "src/created.txt".into()],
            &redactor,
            32,
        )
        .expect("bounded");
        assert!(truncated.truncated);
        assert!(truncated.diff.len() <= 32);
        assert!(
            bounded_worktree_diff(&root, &["../checkout/src/a.txt".into()], &redactor, 1024)
                .is_err()
        );
    }

    #[test]
    fn change_ids_are_deterministic_tokens() {
        let one = patch_change_id("project-a", "task-1", 1, 0, "src/a.txt");
        let two = patch_change_id("project-a", "task-1", 1, 0, "src/a.txt");
        let three = patch_change_id("project-a", "task-1", 1, 1, "src/a.txt");
        assert_eq!(one, two);
        assert_ne!(one, three);
        assert!(one.len() <= 64 && one.bytes().all(|b| b.is_ascii_alphanumeric()));
    }
}
