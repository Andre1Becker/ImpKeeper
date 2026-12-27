use std::fs;
use std::path::{Path, PathBuf};

use impkeeper_core::redaction::{PayloadRedactor, Redactor, encoded_variants};
use serde_json::Value;
use thiserror::Error;
use zeroize::{Zeroize as _, Zeroizing};

#[derive(Debug, Error)]
pub enum ScannerError {
    #[error("secret list must not contain empty values")]
    EmptySecret,
    #[error("scan I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("redaction failed")]
    RedactionFailed,
    #[error("redaction gate rejected output containing a registered secret")]
    SecretFoundInOutput,
}

/// Recursive canary scanner for F7-style verification over files, SQLite
/// DB/WAL/SHM, logs, exports and backups. Findings report the path only, never
/// the secret value.
pub struct SecretScanner {
    needles: Vec<Vec<u8>>,
}

impl Drop for SecretScanner {
    fn drop(&mut self) {
        self.needles.zeroize();
    }
}

impl SecretScanner {
    pub fn new<I, S>(secrets: I) -> Result<Self, ScannerError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut needles = Vec::new();
        for secret in secrets {
            let secret: String = secret.into();
            if secret.is_empty() {
                return Err(ScannerError::EmptySecret);
            }
            needles.push(secret.as_bytes().to_vec());
            encoded(&secret, &mut needles);
        }
        Ok(Self { needles })
    }

    /// Like [`Self::new`], but searches for every encoding the redactor
    /// registers (also URL-safe, unpadded and percent forms).
    pub fn with_redactor_encodings<'a, I>(secrets: I) -> Result<Self, ScannerError>
    where
        I: IntoIterator<Item = &'a str>,
    {
        let mut needles = Vec::new();
        for secret in secrets {
            if secret.is_empty() {
                return Err(ScannerError::EmptySecret);
            }
            needles.extend(encoded_variants(secret).into_iter().map(String::into_bytes));
            // Retained files are mostly JSON and URLs: add the usual escapes.
            let json = Zeroizing::new(
                serde_json::to_string(secret).map_err(|_| ScannerError::RedactionFailed)?,
            );
            let inner = &json[1..json.len() - 1];
            needles.push(inner.as_bytes().to_vec());
            needles.push(inner.replace('/', "\\/").into_bytes());
            for upper in [true, false] {
                needles.push(url_encoded(secret, upper));
            }
        }
        Ok(Self { needles })
    }

    pub fn scan_bytes(&self, data: &[u8]) -> bool {
        self.needles
            .iter()
            .any(|needle| contains_bytes(data, needle))
    }

    pub fn scan_dir(&self, root: &Path) -> Result<ScanReport, ScannerError> {
        let mut report = ScanReport::default();
        let mut stack = vec![root.to_path_buf()];
        while let Some(path) = stack.pop() {
            // One fallible stat: an entry that cannot be inspected must fail
            // the scan instead of looking like something to skip.
            let kind = fs::symlink_metadata(&path)?.file_type();
            if kind.is_dir() {
                for entry in fs::read_dir(&path)? {
                    stack.push(entry?.path());
                }
            } else if kind.is_file() {
                let data = fs::read(&path)?;
                report.files_scanned += 1;
                if self.scan_bytes(&data) {
                    report.findings.push(path);
                }
            }
        }
        report.findings.sort();
        Ok(report)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ScanReport {
    pub files_scanned: usize,
    pub findings: Vec<PathBuf>,
}

impl ScanReport {
    pub fn is_clean(&self) -> bool {
        self.findings.is_empty()
    }
}

/// Percent-encode everything outside the RFC 3986 unreserved set.
fn url_encoded(secret: &str, upper: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(secret.len() * 3);
    for byte in secret.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte);
        } else if upper {
            out.extend_from_slice(format!("%{byte:02X}").as_bytes());
        } else {
            out.extend_from_slice(format!("%{byte:02x}").as_bytes());
        }
    }
    out
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack.windows(needle.len()).any(|w| w == needle)
}

fn encoded(secret: &str, needles: &mut Vec<Vec<u8>>) {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    if secret.len() >= 6 {
        for variant in [
            STANDARD.encode(secret.as_bytes()),
            hex::encode(secret.as_bytes()),
            hex::encode_upper(secret.as_bytes()),
        ] {
            needles.push(variant.into_bytes());
        }
    }
}

/// Central export/write gate: the redactor must succeed and the scanner must
/// find no registered secret in the serialized output. Any failure blocks the
/// export.
pub fn guarded_export(
    payload: &Value,
    redactor: &dyn PayloadRedactor,
    scanner: &SecretScanner,
) -> Result<Vec<u8>, ScannerError> {
    let redacted = redactor
        .redact(payload)
        .map_err(|_| ScannerError::RedactionFailed)?;
    let bytes = serde_json::to_vec(&redacted).map_err(|_| ScannerError::RedactionFailed)?;
    if scanner.scan_bytes(&bytes) {
        return Err(ScannerError::SecretFoundInOutput);
    }
    Ok(bytes)
}

static LAST_PANIC: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Install a panic hook that redacts registered secrets before anything is
/// written to stderr or captured as a diagnostic trace (SVC-04).
pub fn install_redacting_panic_hook(redactor: Redactor) {
    std::panic::set_hook(Box::new(move |info| {
        let sanitized = redactor.redact_str(&info.to_string());
        *LAST_PANIC.lock().expect("panic message lock") = Some(sanitized.clone());
        eprintln!("panic: {sanitized}");
    }));
}

pub fn last_sanitized_panic_message() -> Option<String> {
    LAST_PANIC.lock().expect("panic message lock").clone()
}

/// Build a diagnostic bundle from labelled parts (auth header, prompt, tool
/// output, environment, trace). Redaction runs first and the scanner gate
/// rejects the bundle if any secret survives (SVC-04).
pub fn build_diagnostic_bundle(
    parts: &[(&str, &str)],
    redactor: &dyn PayloadRedactor,
    scanner: &SecretScanner,
) -> Result<Vec<u8>, ScannerError> {
    let mut map = serde_json::Map::new();
    for (label, value) in parts {
        map.insert((*label).to_string(), Value::String((*value).to_string()));
    }
    guarded_export(&Value::Object(map), redactor, scanner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use impkeeper_core::ids::DeterministicRandom;
    use impkeeper_core::redaction::{RedactionError, Redactor};
    use serde_json::json;

    const SECRET: &str = "CANARY_SECRET_B_9C4E";

    struct FailingRedactor;
    impl PayloadRedactor for FailingRedactor {
        fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
            Err(RedactionError::Failed)
        }
    }

    #[test]
    fn scanner_finds_raw_and_encoded_canaries_across_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("clean.txt"), "nothing to see").unwrap();
        fs::write(dir.path().join("leak.log"), format!("token={SECRET}")).unwrap();
        let scanner = SecretScanner::new([SECRET]).unwrap();
        let report = scanner.scan_dir(dir.path()).unwrap();
        assert_eq!(report.files_scanned, 2);
        assert!(!report.is_clean());
        assert_eq!(report.findings.len(), 1);
        assert_eq!(
            report.findings[0].file_name().unwrap().to_str().unwrap(),
            "leak.log"
        );
        assert!(!format!("{report:?}").contains(SECRET));
    }

    #[test]
    fn scan_fails_when_an_entry_cannot_be_inspected() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("leak.log"), SECRET).unwrap();
        // Listable but not searchable: entries show up, stat fails.
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o600)).unwrap();
        let result = SecretScanner::new([SECRET]).unwrap().scan_dir(dir.path());
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o700)).unwrap();
        // Root ignores the mode bits and then finds the leak instead.
        assert!(result.map_or(true, |report| !report.is_clean()));
    }

    #[test]
    fn redactor_encodings_cover_json_and_url_escapes() {
        let secret = r#"k+y/"q\z="#;
        let scanner = SecretScanner::with_redactor_encodings([secret]).unwrap();
        for leak in [
            r#"{"key":"k+y/\"q\\z="}"#,
            r#"{"key":"k+y\/\"q\\z="}"#,
            "?key=k%2By%2F%22q%5Cz%3D",
            "?key=k%2by%2f%22q%5cz%3d",
        ] {
            assert!(scanner.scan_bytes(leak.as_bytes()), "{leak}");
        }
    }

    #[test]
    fn guarded_export_blocks_when_redactor_fails_or_secret_survives() {
        let scanner = SecretScanner::new([SECRET]).unwrap();
        let payload = json!({"tool_output": format!("echo {SECRET}")});

        let failing = guarded_export(&payload, &FailingRedactor, &scanner);
        assert!(matches!(failing, Err(ScannerError::RedactionFailed)));

        let identity = Redactor::empty();
        let leaked = guarded_export(&payload, &identity, &scanner);
        assert!(matches!(leaked, Err(ScannerError::SecretFoundInOutput)));

        let good_redactor = Redactor::new([SECRET]).unwrap();
        let ok = guarded_export(&payload, &good_redactor, &scanner).unwrap();
        assert!(!String::from_utf8_lossy(&ok).contains(SECRET));
        assert!(!scanner.scan_bytes(&ok));
    }

    #[test]
    fn property_fuzz_nested_payloads_redact_all_registered_encodings() {
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;
        let redactor = Redactor::new([SECRET]).unwrap();
        let scanner = SecretScanner::new([SECRET]).unwrap();
        let variants = [
            SECRET.to_string(),
            STANDARD.encode(SECRET),
            hex::encode(SECRET),
            hex::encode_upper(SECRET),
        ];
        let mut rng = DeterministicRandom::new(12345);
        for i in 0..200u32 {
            let mut buf = [0u8; 4];
            use impkeeper_core::ids::RandomSource;
            rng.fill(&mut buf).unwrap();
            let variant = &variants[(i as usize) % variants.len()];
            let depth = (i % 5) as usize;
            let mut value = json!({
                "index": i,
                "encoded": variant,
                "note": format!("prefix-{variant}-suffix"),
            });
            for level in 0..depth {
                value = json!({"layer": level, "items": [value, {"x": variant}]});
            }
            let redacted = redactor.redact_json(&value).unwrap();
            let text = redactor.redact_str(&value.to_string());
            assert!(!text.contains(SECRET));
            for v in &variants {
                assert!(!text.contains(v), "variant leaked at iteration {i}: {v}");
            }
            let bytes = serde_json::to_vec(&redacted).unwrap();
            assert!(!scanner.scan_bytes(&bytes));
            let export = guarded_export(&value, &redactor, &scanner).unwrap();
            assert!(!scanner.scan_bytes(&export));
        }
    }
}
