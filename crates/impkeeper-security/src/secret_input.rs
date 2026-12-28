//! Operator secret input for the vault seeding commands (runner contract
//! version 21, ADR 0139): the shared vault passphrase content rule, the
//! owner-only passphrase file reader and the credential value reader for
//! noninteractive standard input.
//!
//! No function in this module accepts a secret from argv or the process
//! environment, and no error message carries secret content.

use std::fs::OpenOptions;
use std::io::Read;
use std::os::fd::RawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

use thiserror::Error;
use zeroize::Zeroizing;

/// Longest accepted vault passphrase in bytes (unchanged from the accepted
/// `vault_passphrase_file` rule of runner contract version 15).
pub const MAX_PASSPHRASE_BYTES: usize = 512;
/// Longest accepted credential value in bytes after the trailing newline is
/// stripped.
pub const MAX_CREDENTIAL_VALUE_BYTES: usize = 4096;
/// Longest accepted secret file path in bytes.
pub const MAX_SECRET_PATH_BYTES: usize = 1024;
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SecretInputError {
    #[error("invalid vault input: passphrase_file")]
    PassphraseFile,
    #[error("invalid vault input: credential_value")]
    CredentialValue,
}

/// Shared vault passphrase content rule: one trailing LF or CRLF is stripped,
/// then the passphrase must be non-empty, at most 512 bytes and free of
/// control characters (`< 0x20` and `0x7f`).
pub fn validate_passphrase_text(raw: &str) -> Option<&str> {
    let trimmed = raw
        .strip_suffix("\r\n")
        .or_else(|| raw.strip_suffix('\n'))
        .unwrap_or(raw);
    if trimmed.is_empty()
        || trimmed.len() > MAX_PASSPHRASE_BYTES
        || trimmed.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
    {
        return None;
    }
    Some(trimmed)
}

/// Open a regular file for reading without following a final symlink or
/// blocking on a FIFO. Callers apply their own permission and content policy.
pub fn open_regular_nofollow(path: &Path) -> std::io::Result<std::fs::File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(file)
}

/// Open a directory without following a final symlink. `O_DIRECTORY` refuses
/// every other file type, so a FIFO swapped in under the name cannot block.
pub fn open_directory_nofollow(path: &Path) -> std::io::Result<std::fs::File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

/// The path text rule of a passphrase file, also for one still to be written.
pub fn validate_secret_path(path: &Path) -> Result<(), SecretInputError> {
    let invalid = || SecretInputError::PassphraseFile;
    let text = path.to_str().ok_or_else(invalid)?;
    if text.is_empty() || text.len() > MAX_SECRET_PATH_BYTES || text.chars().any(char::is_control) {
        return Err(invalid());
    }
    Ok(())
}

/// The bytes of an owner-only secret file of at most `limit` bytes: the path
/// text must be valid UTF-8, non-empty, at most 1024 bytes and control-free;
/// the file is opened with `O_NOFOLLOW | O_NONBLOCK` (a symlink, FIFO or device
/// never blocks), must be a regular file of this user with one name and without
/// group or other permission bits and is read with a bound.
fn read_owner_only(path: &Path, limit: usize) -> Result<Zeroizing<Vec<u8>>, SecretInputError> {
    let invalid = || SecretInputError::PassphraseFile;
    validate_secret_path(path)?;
    let mut file = open_regular_nofollow(path).map_err(|_| invalid())?;
    let metadata = file.metadata().map_err(|_| invalid())?;
    if metadata.permissions().mode() & 0o077 != 0
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.nlink() != 1
        || metadata.len() > limit as u64
    {
        return Err(invalid());
    }
    read_bounded(limit, |buf| file.read(buf)).map_err(|_| invalid())
}

/// Reads an owner-only vault passphrase file; the shared content rule applies.
pub fn read_owner_only_passphrase_file(path: &Path) -> Result<Zeroizing<String>, SecretInputError> {
    let invalid = || SecretInputError::PassphraseFile;
    let bytes = read_owner_only(path, MAX_PASSPHRASE_BYTES + 2)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
    let passphrase = validate_passphrase_text(text).ok_or_else(invalid)?;
    Ok(Zeroizing::new(passphrase.to_string()))
}

/// Reads one credential from an owner-only file, with the content rule of
/// [`read_credential_value`].
pub fn read_owner_only_credential_file(path: &Path) -> Result<Zeroizing<String>, SecretInputError> {
    let invalid = || SecretInputError::CredentialValue;
    let bytes = read_owner_only(path, MAX_CREDENTIAL_VALUE_BYTES + 2).map_err(|_| invalid())?;
    let value = validate_credential_value(&bytes).ok_or_else(invalid)?;
    let text = std::str::from_utf8(value).map_err(|_| invalid())?;
    Ok(Zeroizing::new(text.to_string()))
}

/// Longest accepted terminal answer in bytes (the canonical mode line limit).
const MAX_TERMINAL_LINE_BYTES: usize = 4095;

/// Restores the terminal settings when a hidden read ends.
struct Restore(RawFd, libc::termios);

impl Drop for Restore {
    fn drop(&mut self) {
        // SAFETY: the settings were read from this descriptor.
        unsafe { libc::tcsetattr(self.0, libc::TCSAFLUSH, &self.1) };
    }
}

/// Prompts on standard error and reads one line from the terminal `fd`,
/// without read-ahead. `Ok(None)` is end of input or, for a hidden line, an
/// interrupt. A hidden line is not echoed: echo is off before the prompt is
/// shown, and Ctrl-C ends the read instead of signalling, so that the settings
/// are restored.
pub fn prompt_terminal_line(
    fd: RawFd,
    prompt: &str,
    hidden: bool,
) -> std::io::Result<Option<Zeroizing<String>>> {
    const INTERRUPT: u8 = 0x03;
    let restore = if hidden {
        // SAFETY: a zeroed termios is a valid output buffer for tcgetattr.
        let mut settings: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: settings is writable and fd is only inspected.
        if unsafe { libc::tcgetattr(fd, &mut settings) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let restore = Restore(fd, settings);
        settings.c_lflag &= !(libc::ECHO | libc::ECHONL | libc::ISIG);
        settings.c_lflag |= libc::ICANON;
        settings.c_cc[libc::VEOL] = INTERRUPT;
        // SAFETY: settings is the initialised structure from above.
        if unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, &settings) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Some(restore)
    } else {
        None
    };
    eprint!("{prompt}");
    let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_TERMINAL_LINE_BYTES));
    let mut byte = Zeroizing::new([0u8; 1]);
    let line = loop {
        // SAFETY: byte is a writable region of one byte.
        match unsafe { libc::read(fd, byte.as_mut_ptr().cast(), 1) } {
            0 => break false,
            n if n < 0 => {
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
            _ if byte[0] == b'\n' => break true,
            _ if hidden && byte[0] == INTERRUPT => break false,
            _ if bytes.len() == MAX_TERMINAL_LINE_BYTES => {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            _ => bytes.push(byte[0]),
        }
    };
    if restore.is_some() {
        eprintln!();
    }
    if !line {
        return Ok(None);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| std::io::ErrorKind::InvalidData)?;
    Ok(Some(Zeroizing::new(text.to_string())))
}

/// Credential value rule: one trailing LF or CRLF is stripped, then the value
/// must be 1..=4096 bytes, each in `0x21..=0x7e` (visible ASCII, no
/// whitespace, control or non-ASCII bytes).
pub fn validate_credential_value(raw: &[u8]) -> Option<&[u8]> {
    let trimmed = raw
        .strip_suffix(b"\r\n")
        .or_else(|| raw.strip_suffix(b"\n"))
        .unwrap_or(raw);
    if trimmed.is_empty()
        || trimmed.len() > MAX_CREDENTIAL_VALUE_BYTES
        || !trimmed.iter().all(|byte| (0x21..=0x7e).contains(byte))
    {
        return None;
    }
    Some(trimmed)
}

// Read directly into one fixed-capacity zeroizing allocation, including the
// overflow byte. No reallocations, unprotected staging or read-ahead.
fn read_bounded(
    limit: usize,
    mut read: impl FnMut(&mut [u8]) -> std::io::Result<usize>,
) -> std::io::Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(vec![0; limit + 1]);
    let mut len = 0;
    loop {
        match read(&mut bytes[len..]) {
            Ok(0) => break,
            Ok(n) => len += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
        if len > limit {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
    }
    bytes.truncate(len);
    Ok(bytes)
}

/// Reads one bounded credential to EOF. Direct terminal input is rejected
/// before reading any bytes, and no terminal settings are changed.
pub fn read_credential_value(fd: RawFd) -> Result<Zeroizing<Vec<u8>>, SecretInputError> {
    // SAFETY: isatty only inspects the supplied descriptor.
    if unsafe { libc::isatty(fd) } == 1 {
        return Err(SecretInputError::CredentialValue);
    }
    let invalid = || SecretInputError::CredentialValue;
    let mut raw = read_bounded(MAX_CREDENTIAL_VALUE_BYTES + 2, |buf| {
        // SAFETY: buf is a writable region of buf.len() bytes.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n < 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(n as usize)
        }
    })
    .map_err(|_| invalid())?;
    let len = validate_credential_value(&raw).ok_or_else(invalid)?.len();
    raw[len..].fill(0);
    raw.truncate(len);
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::fs;
    use std::io::Write;
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::time::{Duration, Instant};

    const CANARY: &str = "wp02-seeding-canary-credential-91f3";

    fn write_mode(path: &Path, content: &[u8], mode: u32) {
        fs::write(path, content).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn passphrase_text_rule_matches_the_route_file_rule() {
        assert_eq!(
            validate_passphrase_text("pass phrase\n"),
            Some("pass phrase")
        );
        assert_eq!(validate_passphrase_text("pass\r\n"), Some("pass"));
        assert_eq!(validate_passphrase_text("pass"), Some("pass"));
        assert_eq!(validate_passphrase_text(""), None);
        assert_eq!(validate_passphrase_text("\n"), None);
        assert_eq!(validate_passphrase_text("pass\n\n"), None);
        assert_eq!(validate_passphrase_text("pa\tss"), None);
        assert_eq!(validate_passphrase_text("pa\u{7f}ss"), None);
        let max = "p".repeat(MAX_PASSPHRASE_BYTES);
        assert_eq!(validate_passphrase_text(&max), Some(max.as_str()));
        assert_eq!(
            validate_passphrase_text(&"p".repeat(MAX_PASSPHRASE_BYTES + 1)),
            None
        );
    }

    #[test]
    fn owner_only_passphrase_file_accepts_0600_and_0400() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.passphrase");
        write_mode(&path, b"fixture passphrase\n", 0o600);
        assert_eq!(
            read_owner_only_passphrase_file(&path).unwrap().as_str(),
            "fixture passphrase"
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
        assert_eq!(
            read_owner_only_passphrase_file(&path).unwrap().as_str(),
            "fixture passphrase"
        );
    }

    #[test]
    fn owner_only_passphrase_file_refuses_unsafe_files_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("good.passphrase");
        write_mode(&good, b"fixture passphrase\n", 0o600);
        let refused = |path: &Path| {
            assert_eq!(
                read_owner_only_passphrase_file(path).unwrap_err(),
                SecretInputError::PassphraseFile,
                "{} must be refused",
                path.display()
            );
        };
        for mode in [0o640, 0o604, 0o644, 0o660, 0o666] {
            let path = dir.path().join(format!("mode-{mode:o}.passphrase"));
            write_mode(&path, b"fixture passphrase\n", mode);
            refused(&path);
        }
        let link = dir.path().join("link.passphrase");
        std::os::unix::fs::symlink(&good, &link).unwrap();
        refused(&link);
        let hard = dir.path().join("hard.passphrase");
        fs::hard_link(&good, &hard).unwrap();
        refused(&hard);
        refused(dir.path());
        refused(Path::new("/dev/null"));
        refused(&dir.path().join("missing.passphrase"));
        let fifo = dir.path().join("fifo.passphrase");
        let c_path = CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        let started = Instant::now();
        refused(&fifo);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "FIFO must not block"
        );
        let oversized = dir.path().join("oversized.passphrase");
        write_mode(&oversized, &[b'p'; MAX_PASSPHRASE_BYTES + 3], 0o600);
        refused(&oversized);
        let control = dir.path().join("control.passphrase");
        write_mode(&control, b"pass\x07phrase\n", 0o600);
        refused(&control);
        let empty = dir.path().join("empty.passphrase");
        write_mode(&empty, b"\n", 0o600);
        refused(&empty);
        let non_utf8 = dir.path().join("non-utf8.passphrase");
        write_mode(&non_utf8, &[0xff, 0xfe, b'\n'], 0o600);
        refused(&non_utf8);
        refused(Path::new(""));
        refused(&dir.path().join("bad\u{1}name"));
        refused(Path::new(&"a".repeat(MAX_SECRET_PATH_BYTES + 1)));
    }

    #[test]
    fn credential_value_rule_strips_one_newline_and_requires_visible_ascii() {
        assert_eq!(
            validate_credential_value(b"sk-test-value\n"),
            Some(&b"sk-test-value"[..])
        );
        assert_eq!(validate_credential_value(b"sk\r\n"), Some(&b"sk"[..]));
        assert_eq!(validate_credential_value(b"sk"), Some(&b"sk"[..]));
        for bad in [
            &b""[..],
            b"\n",
            b"sk\n\n",
            b"s k",
            b"s\tk",
            b"s\x00k",
            b"s\x7fk",
            "s\u{e9}k".as_bytes(),
        ] {
            assert_eq!(validate_credential_value(bad), None, "{bad:?}");
        }
        let max = vec![b'k'; MAX_CREDENTIAL_VALUE_BYTES];
        assert_eq!(validate_credential_value(&max), Some(max.as_slice()));
        assert_eq!(
            validate_credential_value(&vec![b'k'; MAX_CREDENTIAL_VALUE_BYTES + 1]),
            None
        );
    }

    fn pipe_with(content: &[u8]) -> OwnedFd {
        let mut fds = [0; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let reader = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        let mut writer = unsafe { fs::File::from_raw_fd(fds[1]) };
        let content = content.to_vec();
        // Write from a thread so a large payload cannot fill the pipe buffer.
        std::thread::spawn(move || {
            let _ = writer.write_all(&content);
        });
        reader
    }

    #[test]
    fn piped_credential_value_is_read_to_eof() {
        use std::os::fd::AsRawFd;
        let reader = pipe_with(format!("{CANARY}\n").as_bytes());
        let value = read_credential_value(reader.as_raw_fd()).unwrap();
        assert_eq!(value.as_slice(), CANARY.as_bytes());

        for bad in [
            Vec::new(),
            b"\n".to_vec(),
            b"two\nlines\n".to_vec(),
            vec![b'k'; MAX_CREDENTIAL_VALUE_BYTES * 4],
        ] {
            let reader = pipe_with(&bad);
            assert_eq!(
                read_credential_value(reader.as_raw_fd()).unwrap_err(),
                SecretInputError::CredentialValue
            );
        }
    }

    #[test]
    fn terminal_is_refused_without_changing_echo() {
        use std::os::fd::AsRawFd;
        let mut master: libc::c_int = -1;
        let mut slave: libc::c_int = -1;
        let opened = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        assert_eq!(opened, 0, "openpty");
        let master = unsafe { OwnedFd::from_raw_fd(master) };
        let slave = unsafe { OwnedFd::from_raw_fd(slave) };
        let echo_on = |fd: RawFd| -> bool {
            let mut termios: libc::termios = unsafe { std::mem::zeroed() };
            assert_eq!(unsafe { libc::tcgetattr(fd, &mut termios) }, 0);
            termios.c_lflag & libc::ECHO != 0
        };
        assert!(echo_on(slave.as_raw_fd()), "pty starts with echo on");
        assert_eq!(
            read_credential_value(slave.as_raw_fd()).unwrap_err(),
            SecretInputError::CredentialValue
        );
        assert!(echo_on(slave.as_raw_fd()), "terminal state unchanged");
        drop(master);
    }

    #[test]
    fn directory_open_refuses_links_fifos_and_files_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "x").unwrap();
        // No writer: a blocking open of this FIFO would never return.
        let fifo = dir.path().join("fifo");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(status.success());
        assert!(open_directory_nofollow(dir.path()).is_ok());
        for path in [&link, &file, &fifo] {
            assert!(open_directory_nofollow(path).is_err(), "{path:?}");
        }
    }
}
