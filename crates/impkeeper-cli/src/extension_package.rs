//! Host-side reader for a local skill package directory (runner contract
//! version 27, ADR 0154). It walks one directory tree with every contract
//! limit enforced while reading, follows no symlink, accepts regular files and
//! directories only and returns inventory metadata plus the `SKILL.md` text.
//! Nothing is executed and no other file content leaves this module.

use std::fs::File;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use impkeeper_orchestrator::{
    FileEntry, MAX_BODY_BYTES, MAX_FILE_BYTES, MAX_MANIFEST_BYTES, MAX_PACKAGE_BYTES,
    MAX_PACKAGE_FILES, Manifest, PackageSnapshot, SKILL_FILE_PATH, compute_integrity_digest,
    content_sha256, file_kind_for_path, parse_manifest, validate_relative_path,
};
use impkeeper_security::secret_input::{open_directory_nofollow, open_regular_nofollow};

use crate::provider_route::valid_cli_path;

/// Directories below the package root; bounds a tree without files.
const MAX_PACKAGE_DIRS: usize = 256;

const DIR_LABEL: &str = "extension_package_dir";
const ENTRY_LABEL: &str = "extension_package_entry";
const READ_LABEL: &str = "extension_package_read";
const MANIFEST_LABEL: &str = "extension_manifest_file";

type Labelled<T> = Result<T, &'static str>;

/// An opened directory whose children are resolved through its descriptor, so
/// replacing a path component during the walk cannot redirect the reader.
struct PinnedDir(File);

impl PinnedDir {
    fn open(path: &Path, label: &'static str) -> Labelled<Self> {
        open_directory_nofollow(path).map(Self).map_err(|_| label)
    }

    fn path(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.0.as_raw_fd()))
    }

    /// Sorted child names; stops as soon as no valid package can match.
    fn names(&self) -> Labelled<Vec<String>> {
        let mut names = Vec::new();
        for entry in std::fs::read_dir(self.path()).map_err(|_| READ_LABEL)? {
            let name = entry.map_err(|_| READ_LABEL)?.file_name();
            names.push(name.into_string().map_err(|_| "extension_path")?);
            if names.len() > MAX_PACKAGE_FILES + MAX_PACKAGE_DIRS {
                return Err("extension_file_limit");
            }
        }
        names.sort_unstable();
        Ok(names)
    }
}

/// Reads one regular file without following a symlink, refusing more than
/// `max` bytes with `too_large`.
fn read_bounded(
    path: &Path,
    max: u64,
    unreadable: &'static str,
    too_large: &'static str,
) -> Labelled<Vec<u8>> {
    let file = open_regular_nofollow(path).map_err(|_| unreadable)?;
    if file.metadata().map_err(|_| unreadable)?.len() > max {
        return Err(too_large);
    }
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unreadable)?;
    if bytes.len() as u64 > max {
        return Err(too_large);
    }
    Ok(bytes)
}

#[derive(Default)]
struct Inventory {
    files: Vec<FileEntry>,
    dirs: usize,
    total_bytes: u64,
    skill_md: String,
}

impl Inventory {
    fn walk(&mut self, dir: &PinnedDir, prefix: &str) -> Labelled<()> {
        for name in dir.names()? {
            let relative = format!("{prefix}{name}");
            validate_relative_path(&relative, "extension_path").map_err(|error| error.label())?;
            let child = dir.path().join(&name);
            let kind = std::fs::symlink_metadata(&child)
                .map_err(|_| READ_LABEL)?
                .file_type();
            if kind.is_dir() {
                self.dirs += 1;
                if self.dirs > MAX_PACKAGE_DIRS {
                    return Err("extension_file_limit");
                }
                let child = PinnedDir::open(&child, READ_LABEL)?;
                self.walk(&child, &format!("{relative}/"))?;
            } else if kind.is_file() {
                self.add_file(&child, relative)?;
            } else {
                return Err(ENTRY_LABEL);
            }
        }
        Ok(())
    }

    fn add_file(&mut self, path: &Path, relative: String) -> Labelled<()> {
        if self.files.len() >= MAX_PACKAGE_FILES {
            return Err("extension_file_limit");
        }
        let is_skill = relative == SKILL_FILE_PATH;
        let (max, too_large) = if is_skill {
            (MAX_BODY_BYTES as u64, "extension_body_size")
        } else {
            (MAX_FILE_BYTES, "extension_file_size")
        };
        let bytes = read_bounded(path, max, READ_LABEL, too_large)?;
        self.total_bytes += bytes.len() as u64;
        if self.total_bytes > MAX_PACKAGE_BYTES {
            return Err("extension_package_size");
        }
        self.files.push(FileEntry {
            kind: file_kind_for_path(&relative),
            path: relative,
            size: bytes.len() as u64,
            sha256: content_sha256(&bytes),
        });
        if is_skill {
            self.skill_md = String::from_utf8(bytes).map_err(|_| "extension_body_content")?;
        }
        Ok(())
    }
}

pub(crate) fn read_manifest(path: &Path) -> Labelled<Manifest> {
    if !valid_cli_path(path) {
        return Err(MANIFEST_LABEL);
    }
    let bytes = read_bounded(
        path,
        MAX_MANIFEST_BYTES as u64,
        MANIFEST_LABEL,
        "extension_manifest_size",
    )?;
    let text = std::str::from_utf8(&bytes).map_err(|_| "extension_manifest_parse")?;
    parse_manifest(text).map_err(|error| error.label())
}

/// Reads the package directory into a snapshot. The caller validates it.
pub(crate) fn read_package(dir: &Path, manifest: Manifest) -> Labelled<PackageSnapshot> {
    if !valid_cli_path(dir) {
        return Err(DIR_LABEL);
    }
    // Rebuilding from components drops a trailing slash, which would make the
    // symlink check follow the link.
    let root: PathBuf = dir.components().collect();
    let mut inventory = Inventory::default();
    inventory.walk(&PinnedDir::open(&root, DIR_LABEL)?, "")?;
    let integrity_digest = compute_integrity_digest(&manifest, &inventory.files);
    Ok(PackageSnapshot {
        manifest,
        files: inventory.files,
        skill_md: inventory.skill_md,
        integrity_digest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;

    fn walk(dir: &Path) -> Labelled<Inventory> {
        let mut inventory = Inventory::default();
        inventory.walk(&PinnedDir::open(dir, DIR_LABEL)?, "")?;
        Ok(inventory)
    }

    #[test]
    fn inventory_is_sorted_hashed_and_kinded_and_ignores_empty_directories() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("scripts/deep")).unwrap();
        fs::create_dir(dir.path().join("empty")).unwrap();
        fs::write(dir.path().join("SKILL.md"), "body").unwrap();
        fs::write(dir.path().join("scripts/deep/run.sh"), "echo").unwrap();
        fs::write(dir.path().join("LICENSE.txt"), "").unwrap();
        let inventory = walk(dir.path()).unwrap();
        let rows: Vec<(&str, u64, &str)> = inventory
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.size, file.kind.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("LICENSE.txt", 0, "other"),
                ("SKILL.md", 4, "instructions"),
                ("scripts/deep/run.sh", 4, "script"),
            ]
        );
        assert_eq!(inventory.files[1].sha256, content_sha256(b"body"));
        assert_eq!(inventory.skill_md, "body");
    }

    #[test]
    fn file_directory_and_total_limits_stop_the_walk() {
        let dir = tempfile::tempdir().unwrap();
        for index in 0..MAX_PACKAGE_FILES {
            fs::write(dir.path().join(format!("f{index}")), "").unwrap();
        }
        assert_eq!(walk(dir.path()).unwrap().files.len(), MAX_PACKAGE_FILES);
        fs::write(dir.path().join("one-more"), "").unwrap();
        assert_eq!(walk(dir.path()).err(), Some("extension_file_limit"));

        let dirs = tempfile::tempdir().unwrap();
        for index in 0..MAX_PACKAGE_DIRS {
            fs::create_dir(dirs.path().join(format!("d{index}"))).unwrap();
        }
        assert!(walk(dirs.path()).is_ok());
        fs::create_dir(dirs.path().join("one-more")).unwrap();
        assert_eq!(walk(dirs.path()).err(), Some("extension_file_limit"));

        // Eight full files reach the total limit exactly; one byte exceeds it.
        let total = tempfile::tempdir().unwrap();
        for index in 0..MAX_PACKAGE_BYTES / MAX_FILE_BYTES {
            let file = File::create(total.path().join(format!("f{index}"))).unwrap();
            file.set_len(MAX_FILE_BYTES).unwrap();
        }
        assert!(walk(total.path()).is_ok());
        fs::write(total.path().join("one-more"), "x").unwrap();
        assert_eq!(walk(total.path()).err(), Some("extension_package_size"));
    }

    #[test]
    fn names_roots_and_bodies_outside_the_rules_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("has space"), "").unwrap();
        assert_eq!(walk(dir.path()).err(), Some("extension_path"));

        let non_utf8 = tempfile::tempdir().unwrap();
        fs::write(
            non_utf8.path().join(std::ffi::OsStr::from_bytes(b"\xff")),
            "",
        )
        .unwrap();
        assert_eq!(walk(non_utf8.path()).err(), Some("extension_path"));

        let body = tempfile::tempdir().unwrap();
        fs::write(body.path().join("SKILL.md"), [0xff]).unwrap();
        assert_eq!(walk(body.path()).err(), Some("extension_body_content"));
        fs::write(body.path().join("SKILL.md"), vec![b'a'; MAX_BODY_BYTES + 1]).unwrap();
        assert_eq!(walk(body.path()).err(), Some("extension_body_size"));

        // A symlinked root is refused, also when written with a trailing slash.
        let links = tempfile::tempdir().unwrap();
        let link = links.path().join("link");
        symlink(body.path(), &link).unwrap();
        let manifest = || {
            read_manifest(
                &Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../fixtures/extensions/local_skill/manifest.json"),
            )
            .unwrap()
        };
        let slashed = PathBuf::from(format!("{}/", link.display()));
        assert_eq!(read_package(&link, manifest()).err(), Some(DIR_LABEL));
        assert_eq!(read_package(&slashed, manifest()).err(), Some(DIR_LABEL));
    }
}
