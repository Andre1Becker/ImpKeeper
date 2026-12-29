//! One-time device enrollment token validation and generation for the
//! operator token file consumed by `impkeeper serve --api-enrollment-token-file`
//! (runner contract version 19).

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use impkeeper_core::ids::{RandomSource, SystemRandom};
use thiserror::Error;

/// Minimum accepted token length in bytes (unchanged from the service secret
/// file rule).
pub const MIN_ENROLLMENT_TOKEN_BYTES: usize = 16;
/// Maximum accepted token length in bytes (unchanged from the service secret
/// file rule).
pub const MAX_ENROLLMENT_TOKEN_BYTES: usize = 512;
/// Longest accepted token file path in bytes.
pub const MAX_ENROLLMENT_TOKEN_PATH_BYTES: usize = 1024;
/// Prefix of a generated one-time enrollment token.
pub const ENROLLMENT_TOKEN_PREFIX: &str = "enroll-";
/// Random bytes encoded into a generated enrollment token.
pub const ENROLLMENT_TOKEN_RANDOM_BYTES: usize = 32;
/// A raw token file may carry one trailing LF or CRLF newline.
pub const MAX_ENROLLMENT_TOKEN_READ_BYTES: u64 = (MAX_ENROLLMENT_TOKEN_BYTES + 2) as u64;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum EnrollmentTokenError {
    #[error("invalid enrollment input: enrollment_token_file")]
    InvalidFile,
    #[error("invalid enrollment input: enrollment_token_content")]
    InvalidContent,
    #[error("enrollment token generation failed")]
    Generation,
    #[error("enrollment token write failed")]
    Write,
}

/// Validate the enrollment token file path text: valid UTF-8, non-empty, at
/// most 1024 bytes and free of control characters.
pub fn validate_enrollment_token_path(path: &Path) -> Result<&str, EnrollmentTokenError> {
    let text = path.to_str().ok_or(EnrollmentTokenError::InvalidFile)?;
    if text.is_empty()
        || text.len() > MAX_ENROLLMENT_TOKEN_PATH_BYTES
        || text.chars().any(char::is_control)
    {
        return Err(EnrollmentTokenError::InvalidFile);
    }
    Ok(text)
}

/// Validate token content: one trailing LF or CRLF is stripped, then the token
/// must be 16..=512 bytes with every byte in `0x21..=0x7e` (no whitespace,
/// control or non-ASCII bytes).
pub fn validate_enrollment_token_text(raw: &str) -> Option<&str> {
    let trimmed = raw
        .strip_suffix("\r\n")
        .or_else(|| raw.strip_suffix('\n'))
        .unwrap_or(raw);
    if trimmed.len() < MIN_ENROLLMENT_TOKEN_BYTES
        || trimmed.len() > MAX_ENROLLMENT_TOKEN_BYTES
        || !trimmed.bytes().all(|b| (0x21..=0x7e).contains(&b))
    {
        return None;
    }
    Some(trimmed)
}

/// Exactly `https://host[:port]`: no user info, path, query or fragment.
pub fn is_https_origin(url: &str) -> bool {
    let Some(authority) = url.strip_prefix("https://") else {
        return false;
    };
    let (host_ok, port) = match authority.strip_prefix('[') {
        Some(rest) => {
            let Some((host, after)) = rest.split_once(']') else {
                return false;
            };
            let port = match after.strip_prefix(':') {
                Some(port) => Some(port),
                None if after.is_empty() => None,
                None => return false,
            };
            (host.parse::<std::net::Ipv6Addr>().is_ok(), port)
        }
        None => {
            let (host, port) = match authority.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (authority, None),
            };
            let host_ok = !host.is_empty()
                && host.len() <= 253
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
            (host_ok, port)
        }
    };
    host_ok
        && port.is_none_or(|port| {
            port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p > 0)
        })
}

/// The project id form the live view accepts.
pub fn is_project_id(project: &str) -> bool {
    (1..=64).contains(&project.len())
        && project
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The QR pairing link: the token travels in the fragment (ADR 0173).
pub fn pairing_link(origin: &str, project: &str, token: &str) -> String {
    format!("{origin}/?live=1&project={project}#pair={token}")
}

/// Generate a one-time enrollment token from 32 OS-random bytes encoded as 64
/// lowercase hex characters with the `enroll-` prefix.
pub fn generate_enrollment_token() -> Result<String, EnrollmentTokenError> {
    let mut source = SystemRandom;
    let mut bytes = [0u8; ENROLLMENT_TOKEN_RANDOM_BYTES];
    source
        .fill(&mut bytes)
        .map_err(|_| EnrollmentTokenError::Generation)?;
    Ok(format!("{ENROLLMENT_TOKEN_PREFIX}{}", hex::encode(bytes)))
}

/// Read and validate an existing token file. The path must be a regular
/// non-symlink file within the size bound; one trailing LF or CRLF newline is
/// tolerated and stripped.
pub fn read_enrollment_token_file(path: &Path) -> Result<String, EnrollmentTokenError> {
    validate_enrollment_token_path(path)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| EnrollmentTokenError::InvalidFile)?;
    let metadata = file
        .metadata()
        .map_err(|_| EnrollmentTokenError::InvalidFile)?;
    if !metadata.file_type().is_file() {
        return Err(EnrollmentTokenError::InvalidFile);
    }
    if metadata.len() > MAX_ENROLLMENT_TOKEN_READ_BYTES {
        return Err(EnrollmentTokenError::InvalidContent);
    }
    let mut bytes = Vec::new();
    file.take(MAX_ENROLLMENT_TOKEN_READ_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| EnrollmentTokenError::InvalidFile)?;
    if bytes.len() as u64 > MAX_ENROLLMENT_TOKEN_READ_BYTES {
        return Err(EnrollmentTokenError::InvalidContent);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| EnrollmentTokenError::InvalidContent)?;
    validate_enrollment_token_text(text)
        .map(str::to_string)
        .ok_or(EnrollmentTokenError::InvalidContent)
}

/// Write a fresh token into a new file with mode 0600. An existing path of any
/// type (file, symlink or directory) is refused and left untouched.
pub fn write_new_enrollment_token_file(
    path: &Path,
    token: &str,
) -> Result<(), EnrollmentTokenError> {
    write_new_enrollment_token_file_with(path, token, write_token_and_lock)
}

fn write_new_enrollment_token_file_with(
    path: &Path,
    token: &str,
    write: impl FnOnce(File, &str) -> std::io::Result<()>,
) -> Result<(), EnrollmentTokenError> {
    validate_enrollment_token_path(path)?;
    if validate_enrollment_token_text(token) != Some(token) {
        return Err(EnrollmentTokenError::InvalidContent);
    }
    if !parent_directory_exists(path) {
        return Err(EnrollmentTokenError::InvalidFile);
    }
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|_| EnrollmentTokenError::InvalidFile)?;
    if write(file, token)
        .and_then(|()| sync_parent_directory(path))
        .is_err()
    {
        let _ = std::fs::remove_file(path);
        return Err(EnrollmentTokenError::Write);
    }
    Ok(())
}

/// Rotate an existing valid token file: generate a fresh token different from
/// the current one, write it to an exclusive same-directory temp file (mode
/// 0600, synced) and rename it atomically over the target. Any failure leaves
/// the previous file untouched and removes the temp file.
pub fn rotate_enrollment_token_file(path: &Path) -> Result<String, EnrollmentTokenError> {
    rotate_enrollment_token_file_with(path, write_token_and_lock)
}

fn rotate_enrollment_token_file_with(
    path: &Path,
    write: impl Fn(File, &str) -> std::io::Result<()>,
) -> Result<String, EnrollmentTokenError> {
    validate_enrollment_token_path(path)?;
    let current = read_enrollment_token_file(path)?;
    if !parent_directory_exists(path) {
        return Err(EnrollmentTokenError::InvalidFile);
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or(EnrollmentTokenError::InvalidFile)?;
    let mut fresh = generate_enrollment_token()?;
    for _ in 0..8 {
        if fresh != current {
            break;
        }
        fresh = generate_enrollment_token()?;
    }
    if fresh == current {
        return Err(EnrollmentTokenError::Generation);
    }
    let parent = parent_directory(path);
    let mut temp = None;
    for _ in 0..8 {
        let mut suffix = [0u8; 8];
        let mut source = SystemRandom;
        source
            .fill(&mut suffix)
            .map_err(|_| EnrollmentTokenError::Generation)?;
        let candidate = parent.join(format!(".{file_name}.tmp-{}", hex::encode(suffix)));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&candidate)
        {
            Ok(file) => {
                temp = Some((candidate, file));
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(EnrollmentTokenError::Write),
        }
    }
    let Some((temp_path, temp_file)) = temp else {
        return Err(EnrollmentTokenError::Write);
    };
    if write(temp_file, &fresh).is_err() {
        let _ = std::fs::remove_file(&temp_path);
        return Err(EnrollmentTokenError::Write);
    }
    if std::fs::rename(&temp_path, path).is_err() {
        let _ = std::fs::remove_file(&temp_path);
        return Err(EnrollmentTokenError::Write);
    }
    sync_parent_directory(path).map_err(|_| EnrollmentTokenError::Write)?;
    Ok(fresh)
}

fn parent_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn parent_directory_exists(path: &Path) -> bool {
    parent_directory(path).is_dir()
}

fn sync_parent_directory(path: &Path) -> std::io::Result<()> {
    File::open(parent_directory(path))?.sync_all()
}

fn write_token_and_lock(mut file: File, token: &str) -> std::io::Result<()> {
    file.write_all(token.as_bytes())?;
    file.sync_all()?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn token_of(len: usize) -> String {
        "a".repeat(len)
    }

    #[test]
    fn content_validation_strips_one_trailing_newline_and_enforces_bounds() {
        assert_eq!(
            validate_enrollment_token_text(&format!("{}\n", token_of(16))),
            Some(token_of(16).as_str())
        );
        assert_eq!(
            validate_enrollment_token_text(&format!("{}\r\n", token_of(16))),
            Some(token_of(16).as_str())
        );
        assert_eq!(
            validate_enrollment_token_text(&token_of(16)),
            Some(token_of(16).as_str())
        );
        assert_eq!(
            validate_enrollment_token_text(&token_of(512)),
            Some(token_of(512).as_str())
        );
        assert_eq!(validate_enrollment_token_text(&token_of(15)), None);
        assert_eq!(validate_enrollment_token_text(&token_of(513)), None);
        assert_eq!(validate_enrollment_token_text(""), None);
        assert_eq!(
            validate_enrollment_token_text(&format!("{} ", token_of(16))),
            None
        );
        assert_eq!(
            validate_enrollment_token_text(&format!("{}x", " ".repeat(16))),
            None
        );
        assert_eq!(
            validate_enrollment_token_text(&format!("{}\n\n", token_of(16))),
            None
        );
        assert_eq!(
            validate_enrollment_token_text(&format!("{}\r", token_of(16))),
            None
        );
        assert_eq!(
            validate_enrollment_token_text(&format!("{}é", "a".repeat(15))),
            None
        );
    }

    #[test]
    fn generated_tokens_are_prefixed_hex_and_distinct() {
        let first = generate_enrollment_token().expect("token");
        let second = generate_enrollment_token().expect("token");
        assert_ne!(first, second);
        assert!(first.starts_with(ENROLLMENT_TOKEN_PREFIX));
        assert_eq!(
            first.len(),
            ENROLLMENT_TOKEN_PREFIX.len() + ENROLLMENT_TOKEN_RANDOM_BYTES * 2
        );
        assert_eq!(validate_enrollment_token_text(&first), Some(first.as_str()));
        assert!(
            first[ENROLLMENT_TOKEN_PREFIX.len()..]
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
    }

    #[test]
    fn issue_creates_private_file_and_refuses_existing_paths() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("enroll.token");
        let token = generate_enrollment_token().expect("token");
        write_new_enrollment_token_file(&path, &token).expect("issue");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), token);
        let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(read_enrollment_token_file(&path).expect("read"), token);

        let original = std::fs::read_to_string(&path).expect("read");
        assert_eq!(
            write_new_enrollment_token_file(&path, &token),
            Err(EnrollmentTokenError::InvalidFile)
        );
        assert_eq!(std::fs::read_to_string(&path).expect("read"), original);

        let missing_parent = dir.path().join("missing").join("enroll.token");
        assert_eq!(
            write_new_enrollment_token_file(&missing_parent, &token),
            Err(EnrollmentTokenError::InvalidFile)
        );

        let directory = dir.path().join("as-dir");
        std::fs::create_dir(&directory).expect("dir");
        assert_eq!(
            write_new_enrollment_token_file(&directory, &token),
            Err(EnrollmentTokenError::InvalidFile)
        );

        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, "untouched").expect("victim");
        let link = dir.path().join("link.token");
        std::os::unix::fs::symlink(&victim, &link).expect("symlink");
        assert_eq!(
            write_new_enrollment_token_file(&link, &token),
            Err(EnrollmentTokenError::InvalidFile)
        );
        assert_eq!(
            std::fs::read_to_string(&victim).expect("victim"),
            "untouched"
        );
        assert!(
            std::fs::symlink_metadata(&link)
                .expect("meta")
                .file_type()
                .is_symlink()
        );

        let bad_path = dir.path().join("bad\nname.token");
        assert_eq!(
            write_new_enrollment_token_file(&bad_path, &token),
            Err(EnrollmentTokenError::InvalidFile)
        );
        assert_eq!(
            write_new_enrollment_token_file(&path, "short"),
            Err(EnrollmentTokenError::InvalidContent)
        );
    }

    #[test]
    fn read_accepts_legacy_newline_and_refuses_invalid_sources() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("legacy.token");
        let token = token_of(20);
        std::fs::write(&path, format!("{token}\n")).expect("write");
        assert_eq!(read_enrollment_token_file(&path).expect("read"), token);
        std::fs::write(&path, format!("{token}\r\n")).expect("write");
        assert_eq!(read_enrollment_token_file(&path).expect("read"), token);

        let missing = dir.path().join("missing.token");
        assert_eq!(
            read_enrollment_token_file(&missing),
            Err(EnrollmentTokenError::InvalidFile)
        );
        let directory = dir.path().join("directory");
        std::fs::create_dir(&directory).expect("dir");
        assert_eq!(
            read_enrollment_token_file(&directory),
            Err(EnrollmentTokenError::InvalidFile)
        );
        let target = dir.path().join("target.token");
        std::fs::write(&target, &token).expect("target");
        let link = dir.path().join("link.token");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        assert_eq!(
            read_enrollment_token_file(&link),
            Err(EnrollmentTokenError::InvalidFile)
        );

        for invalid in [
            String::new(),
            token_of(15),
            token_of(513),
            format!("{} ", token_of(20)),
            format!("{}x", " ".repeat(20)),
            format!("{}x", "a".repeat(512)),
            "a\u{0}bcdefghijklmnop".into(),
        ] {
            std::fs::write(&path, invalid).expect("write");
            assert_eq!(
                read_enrollment_token_file(&path),
                Err(EnrollmentTokenError::InvalidContent)
            );
        }
        std::fs::write(&path, [0xffu8, 0xfe, 0xfd]).expect("write");
        assert_eq!(
            read_enrollment_token_file(&path),
            Err(EnrollmentTokenError::InvalidContent)
        );
    }

    #[test]
    fn reissue_rotates_atomically_and_leaves_invalid_files_untouched() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("enroll.token");
        let token = generate_enrollment_token().expect("token");
        write_new_enrollment_token_file(&path, &token).expect("issue");

        let fresh = rotate_enrollment_token_file(&path).expect("reissue");
        assert_ne!(fresh, token);
        assert_eq!(read_enrollment_token_file(&path).expect("read"), fresh);
        let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| name.contains(".tmp-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files left behind: {leftovers:?}"
        );

        assert_eq!(
            rotate_enrollment_token_file(&dir.path().join("missing.token")),
            Err(EnrollmentTokenError::InvalidFile)
        );
        let target = dir.path().join("target.txt");
        std::fs::write(&target, &token).expect("target");
        let link = dir.path().join("link.token");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        assert_eq!(
            rotate_enrollment_token_file(&link),
            Err(EnrollmentTokenError::InvalidFile)
        );
        assert_eq!(std::fs::read_to_string(&target).expect("target"), token);

        let invalid = dir.path().join("invalid.token");
        std::fs::write(&invalid, "short").expect("invalid");
        assert_eq!(
            rotate_enrollment_token_file(&invalid),
            Err(EnrollmentTokenError::InvalidContent)
        );
        assert_eq!(std::fs::read_to_string(&invalid).expect("invalid"), "short");
    }

    #[test]
    fn special_files_are_refused_without_blocking() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fifo = dir.path().join("fifo.token");
        let c_path = std::ffi::CString::new(fifo.to_str().expect("fifo path")).expect("cstring");
        // SAFETY: `c_path` is a valid NUL-terminated path string for mkfifo.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        assert_eq!(
            read_enrollment_token_file(&fifo),
            Err(EnrollmentTokenError::InvalidFile)
        );
        assert_eq!(
            rotate_enrollment_token_file(&fifo),
            Err(EnrollmentTokenError::InvalidFile)
        );
        let null = Path::new("/dev/null");
        if null.exists() {
            assert_eq!(
                read_enrollment_token_file(null),
                Err(EnrollmentTokenError::InvalidFile)
            );
            assert_eq!(
                write_new_enrollment_token_file(null, &token_of(20)),
                Err(EnrollmentTokenError::InvalidFile)
            );
        }
    }

    #[test]
    fn issue_and_reissue_clean_up_on_injected_write_failures() {
        let dir = tempfile::tempdir().expect("tempdir");
        let token = generate_enrollment_token().expect("token");
        let issue_path = dir.path().join("issue.token");
        assert_eq!(
            write_new_enrollment_token_file_with(&issue_path, &token, |_file, _token| {
                Err(std::io::Error::other("injected"))
            }),
            Err(EnrollmentTokenError::Write)
        );
        assert!(!issue_path.exists(), "partial issue file was not removed");

        let rotate_path = dir.path().join("rotate.token");
        write_new_enrollment_token_file(&rotate_path, &token).expect("issue");
        assert_eq!(
            rotate_enrollment_token_file_with(&rotate_path, |_file, _token| {
                Err(std::io::Error::other("injected"))
            }),
            Err(EnrollmentTokenError::Write)
        );
        assert_eq!(fs::read_to_string(&rotate_path).expect("read"), token);
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .expect("read dir")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| name.contains(".tmp-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files left behind: {leftovers:?}"
        );
    }

    #[test]
    fn reissue_failure_before_rename_keeps_old_file_and_no_temp_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let long_name = format!("{}.token", "a".repeat(244));
        let path = dir.path().join(&long_name);
        let token = generate_enrollment_token().expect("token");
        write_new_enrollment_token_file(&path, &token).expect("issue long name");
        assert_eq!(
            rotate_enrollment_token_file(&path),
            Err(EnrollmentTokenError::Write)
        );
        assert_eq!(fs::read_to_string(&path).expect("read"), token);
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .expect("read dir")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| name.contains(".tmp-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files left behind: {leftovers:?}"
        );
    }
}
