//! Self-signed LAN TLS certificate generation for `impkeeper serve
//! --api-tls-cert/--api-tls-key` (runner contract version 20).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::net::IpAddr;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use rcgen::{
    CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
    KeyUsagePurpose, PKCS_ECDSA_P256_SHA256, date_time_ymd,
};
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use sha2::{Digest, Sha256};
use thiserror::Error;

/// Longest accepted certificate or key file path in bytes.
pub const MAX_CERTIFICATE_PATH_BYTES: usize = 1024;
/// Longest accepted DNS subject alternative name in bytes.
pub const MAX_DNS_NAME_BYTES: usize = 253;
/// Longest accepted DNS label in bytes.
pub const MAX_DNS_LABEL_BYTES: usize = 63;
/// Maximum number of subject alternative name entries per certificate.
pub const MAX_SAN_ENTRIES: usize = 16;
/// Longest accepted common name in bytes.
pub const MAX_COMMON_NAME_BYTES: usize = 64;
/// Minimum validity in days.
pub const MIN_VALIDITY_DAYS: u32 = 1;
/// Maximum validity in days.
pub const MAX_VALIDITY_DAYS: u32 = 365;
/// Default validity in days.
pub const DEFAULT_VALIDITY_DAYS: u32 = 30;
/// Default certificate common name.
pub const DEFAULT_COMMON_NAME: &str = "impkeeper-lan";
/// Unix seconds per day.
const SECONDS_PER_DAY: i64 = 86_400;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CertificateError {
    #[error("invalid certificate input: certificate_file")]
    InvalidFile,
    #[error("invalid certificate input: certificate_san")]
    InvalidSan,
    #[error("invalid certificate input: certificate_days")]
    InvalidDays,
    #[error("invalid certificate input: certificate_common_name")]
    InvalidCommonName,
    #[error("certificate generation failed")]
    Generation,
    #[error("certificate write failed")]
    Write,
}

/// Result metadata of one generated certificate/key pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedCertificate {
    pub cert_file: String,
    pub key_file: String,
    pub san: Vec<String>,
    pub not_before: i64,
    pub not_after: i64,
    pub sha256_fingerprint: String,
}

/// SHA-256 fingerprint (lowercase hex) of the first certificate of a PEM file,
/// which is the one the service presents.
pub fn certificate_file_fingerprint(path: &Path) -> Result<String, CertificateError> {
    validate_certificate_path(path)?;
    let der = CertificateDer::from_pem_file(path).map_err(|_| CertificateError::InvalidFile)?;
    Ok(hex::encode(Sha256::digest(der.as_ref())))
}

/// Validate certificate or key path text: valid UTF-8, non-empty, at most
/// 1024 bytes and free of control characters.
pub fn validate_certificate_path(path: &Path) -> Result<&str, CertificateError> {
    let text = path.to_str().ok_or(CertificateError::InvalidFile)?;
    if text.is_empty()
        || text.len() > MAX_CERTIFICATE_PATH_BYTES
        || text.chars().any(char::is_control)
    {
        return Err(CertificateError::InvalidFile);
    }
    Ok(text)
}

/// Validated subject alternative name entry.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ValidatedSan {
    Ip(IpAddr),
    Dns(String),
}

impl ValidatedSan {
    fn key(&self) -> String {
        match self {
            Self::Ip(ip) => format!("ip:{}", ip.to_canonical_string()),
            Self::Dns(name) => format!("dns:{}", name.to_ascii_lowercase()),
        }
    }
}

trait CanonicalIp {
    fn to_canonical_string(&self) -> String;
}

impl CanonicalIp for IpAddr {
    fn to_canonical_string(&self) -> String {
        match self {
            IpAddr::V4(v4) => v4.to_string(),
            IpAddr::V6(v6) => v6.to_canonical().to_string(),
        }
    }
}

fn validate_dns_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_DNS_NAME_BYTES {
        return false;
    }
    bytes.split(|b| *b == b'.').all(|label| {
        !label.is_empty()
            && label.len() <= MAX_DNS_LABEL_BYTES
            && label.first().is_some_and(|b| b.is_ascii_alphanumeric())
            && label.last().is_some_and(|b| b.is_ascii_alphanumeric())
            && label
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
    })
}

fn validate_san(value: &str) -> Result<ValidatedSan, CertificateError> {
    if value.is_empty()
        || value.len() > MAX_DNS_NAME_BYTES
        || value
            .bytes()
            .any(|b| !(0x21..=0x7e).contains(&b) || b == b'/' || b == b'\\')
    {
        return Err(CertificateError::InvalidSan);
    }
    match value.parse::<IpAddr>() {
        Ok(ip) => Ok(ValidatedSan::Ip(ip)),
        Err(_) if validate_dns_name(value) => Ok(ValidatedSan::Dns(value.to_string())),
        Err(_) => Err(CertificateError::InvalidSan),
    }
}

/// Validate the repeatable `--san` list: 1..=16 bare IPv4/IPv6 addresses or
/// DNS names without wildcard, duplicates, whitespace or control characters.
pub fn validate_san_list(values: &[String]) -> Result<Vec<String>, CertificateError> {
    if values.is_empty() || values.len() > MAX_SAN_ENTRIES {
        return Err(CertificateError::InvalidSan);
    }
    let mut seen = Vec::with_capacity(values.len());
    let mut validated = Vec::with_capacity(values.len());
    for value in values {
        let san = validate_san(value)?;
        let key = san.key();
        if seen.contains(&key) {
            return Err(CertificateError::InvalidSan);
        }
        seen.push(key);
        validated.push(match san {
            ValidatedSan::Ip(ip) => ip.to_canonical_string(),
            ValidatedSan::Dns(name) => name,
        });
    }
    Ok(validated)
}

/// Validate the certificate common name: 1..=64 visible non-whitespace ASCII
/// characters (0x21..=0x7e).
pub fn validate_common_name(value: &str) -> Result<(), CertificateError> {
    if value.is_empty()
        || value.len() > MAX_COMMON_NAME_BYTES
        || !value.bytes().all(|b| (0x21..=0x7e).contains(&b))
    {
        return Err(CertificateError::InvalidCommonName);
    }
    Ok(())
}

/// Validate the bounded validity in days (1..=365).
pub fn validate_days(days: u32) -> Result<(), CertificateError> {
    if !(MIN_VALIDITY_DAYS..=MAX_VALIDITY_DAYS).contains(&days) {
        return Err(CertificateError::InvalidDays);
    }
    Ok(())
}

/// Convert unix seconds to a civil UTC date and the UTC day number.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

fn utc_day(unix_seconds: i64) -> i64 {
    unix_seconds.div_euclid(SECONDS_PER_DAY)
}

fn same_path(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    let normalize = |path: &Path| {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = path.file_name()?;
        let parent = std::fs::canonicalize(parent).ok()?;
        Some(parent.join(file_name))
    };
    match (normalize(left), normalize(right)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// Generate a self-signed ECDSA P-256 certificate/key pair and write both
/// files with `create_new` (certificate mode 0644, private key mode 0600).
/// Existing paths of any type, missing or non-directory parents, invalid input
/// and identical cert/key paths are refused before anything is written; any
/// write failure removes both created files.
#[allow(clippy::too_many_arguments)]
pub fn generate_certificate(
    cert_path: &Path,
    key_path: &Path,
    sans: &[String],
    days: u32,
    common_name: &str,
    now_unix: i64,
) -> Result<GeneratedCertificate, CertificateError> {
    validate_certificate_path(cert_path)?;
    validate_certificate_path(key_path)?;
    if same_path(cert_path, key_path) {
        return Err(CertificateError::InvalidFile);
    }
    let validated_sans = validate_san_list(sans)?;
    validate_days(days)?;
    validate_common_name(common_name)?;
    if !parent_directory_exists(cert_path) || !parent_directory_exists(key_path) {
        return Err(CertificateError::InvalidFile);
    }
    if std::fs::symlink_metadata(cert_path).is_ok() || std::fs::symlink_metadata(key_path).is_ok() {
        return Err(CertificateError::InvalidFile);
    }
    let (cert_pem, key_pem, not_before, not_after, fingerprint) =
        build_certificate(&validated_sans, days, common_name, now_unix)?;
    write_certificate_pair(cert_path, &cert_pem, key_path, &key_pem)?;
    Ok(GeneratedCertificate {
        cert_file: cert_path.display().to_string(),
        key_file: key_path.display().to_string(),
        san: validated_sans,
        not_before,
        not_after,
        sha256_fingerprint: fingerprint,
    })
}

fn build_certificate(
    sans: &[String],
    days: u32,
    common_name: &str,
    now_unix: i64,
) -> Result<(String, String, i64, i64, String), CertificateError> {
    let today = utc_day(now_unix);
    let not_before_day = today;
    let not_after_day = today + i64::from(days);
    let (y1, m1, d1) = civil_from_days(not_before_day);
    let (y2, m2, d2) = civil_from_days(not_after_day);
    let mut params =
        CertificateParams::new(sans.to_vec()).map_err(|_| CertificateError::InvalidSan)?;
    params.not_before = date_time_ymd(y1 as i32, m1 as u8, d1 as u8);
    params.not_after = date_time_ymd(y2 as i32, m2 as u8, d2 as u8);
    let mut name = DistinguishedName::new();
    name.push(DnType::CommonName, common_name);
    params.distinguished_name = name;
    params.is_ca = IsCa::ExplicitNoCa;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let key =
        KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(|_| CertificateError::Generation)?;
    let cert = params
        .self_signed(&key)
        .map_err(|_| CertificateError::Generation)?;
    let fingerprint = hex::encode(Sha256::digest(cert.der().as_ref()));
    Ok((
        cert.pem(),
        key.serialize_pem(),
        not_before_day * SECONDS_PER_DAY,
        not_after_day * SECONDS_PER_DAY,
        fingerprint,
    ))
}

fn parent_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn parent_directory_exists(path: &Path) -> bool {
    parent_directory(path).is_dir()
}

fn write_certificate_pair(
    cert_path: &Path,
    cert_pem: &str,
    key_path: &Path,
    key_pem: &str,
) -> Result<(), CertificateError> {
    write_certificate_pair_with(cert_path, cert_pem, key_path, key_pem, write_file_and_lock)
}

fn write_certificate_pair_with(
    cert_path: &Path,
    cert_pem: &str,
    key_path: &Path,
    key_pem: &str,
    write: impl Fn(File, &str, u32) -> std::io::Result<()>,
) -> Result<(), CertificateError> {
    let cert_file = create_new_file(cert_path, 0o644)?;
    let key_file = match create_new_file(key_path, 0o600) {
        Ok(file) => file,
        Err(error) => {
            let _ = std::fs::remove_file(cert_path);
            return Err(error);
        }
    };
    let written = write(cert_file, cert_pem, 0o644)
        .and_then(|()| write(key_file, key_pem, 0o600))
        .and_then(|()| {
            sync_parent_directory(cert_path)?;
            if parent_directory(cert_path) != parent_directory(key_path) {
                sync_parent_directory(key_path)?;
            }
            Ok(())
        });
    if written.is_err() {
        let _ = std::fs::remove_file(cert_path);
        let _ = std::fs::remove_file(key_path);
        let _ = sync_parent_directory(cert_path);
        if parent_directory(cert_path) != parent_directory(key_path) {
            let _ = sync_parent_directory(key_path);
        }
        return Err(CertificateError::Write);
    }
    Ok(())
}

fn create_new_file(path: &Path, mode: u32) -> Result<File, CertificateError> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                CertificateError::InvalidFile
            } else {
                CertificateError::Write
            }
        })
}

fn write_file_and_lock(mut file: File, content: &str, mode: u32) -> std::io::Result<()> {
    file.write_all(content.as_bytes())?;
    file.set_permissions(std::fs::Permissions::from_mode(mode))?;
    file.sync_all()?;
    Ok(())
}

fn sync_parent_directory(path: &Path) -> std::io::Result<()> {
    File::open(parent_directory(path))?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn san_validation_accepts_ips_and_dns_names_and_refuses_invalid_entries() {
        let valid = validate_san_list(&[
            "192.168.1.20".into(),
            "impkeeper.local".into(),
            "::1".into(),
        ])
        .expect("sans");
        assert_eq!(valid, vec!["192.168.1.20", "impkeeper.local", "::1"]);
        assert!(validate_san_list(&[]).is_err());
        assert!(
            validate_san_list(
                &(0..=MAX_SAN_ENTRIES)
                    .map(|i| format!("h{i}.test"))
                    .collect::<Vec<_>>()
            )
            .is_err()
        );
        for invalid in [
            "",
            " ",
            "bad host",
            "*.example.test",
            "-bad.test",
            "bad-.test",
            "bad..test",
            "host/evil",
            "host\u{0}.test",
            "ver\u{ff}y.test",
            "a".repeat(64).as_str(),
            &format!("{}.test", "a".repeat(250)),
        ] {
            let entry = invalid.to_string();
            let result = validate_san_list(&[entry]);
            if invalid.is_empty() {
                assert!(result.is_err(), "empty san must fail");
            } else {
                assert!(result.is_err(), "invalid san accepted: {invalid:?}");
            }
        }
        assert!(validate_san_list(&["192.168.1.20".into(), "192.168.1.20".into()]).is_err());
        assert!(validate_san_list(&["Example.Test".into(), "example.test".into()]).is_err());
    }

    #[test]
    fn days_path_and_common_name_validation_enforce_bounds() {
        assert!(validate_days(1).is_ok());
        assert!(validate_days(365).is_ok());
        assert_eq!(validate_days(0), Err(CertificateError::InvalidDays));
        assert_eq!(validate_days(366), Err(CertificateError::InvalidDays));
        assert!(validate_common_name("impkeeper-lan").is_ok());
        assert!(validate_common_name("").is_err());
        assert!(validate_common_name(&"a".repeat(65)).is_err());
        assert!(validate_common_name("bad name").is_err());
        assert!(validate_common_name("bad\nname").is_err());
        assert!(validate_certificate_path(Path::new("")).is_err());
        assert!(validate_certificate_path(Path::new("bad\u{0}")).is_err());
        assert!(
            validate_certificate_path(Path::new(&"a".repeat(MAX_CERTIFICATE_PATH_BYTES + 1)))
                .is_err()
        );
    }

    #[test]
    fn generated_certificate_carries_sans_cn_eku_and_bounded_validity() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cert_path = dir.path().join("lan-cert.pem");
        let key_path = dir.path().join("lan-key.pem");
        let now = 1_798_000_000;
        let generated = generate_certificate(
            &cert_path,
            &key_path,
            &["192.168.1.20".into(), "impkeeper.local".into()],
            30,
            DEFAULT_COMMON_NAME,
            now,
        )
        .expect("generate");
        assert_eq!(generated.san, vec!["192.168.1.20", "impkeeper.local"]);
        assert_eq!(generated.not_before % SECONDS_PER_DAY, 0);
        assert_eq!(
            generated.not_before,
            (now / SECONDS_PER_DAY) * SECONDS_PER_DAY,
            "validity must start at the current UTC date 00:00"
        );
        assert_eq!(
            generated.not_after - generated.not_before,
            30 * SECONDS_PER_DAY
        );
        assert!(generated.not_before <= now && now < generated.not_after);
        let cert_mode = fs::metadata(&cert_path)
            .expect("cert meta")
            .permissions()
            .mode()
            & 0o777;
        let key_mode = fs::metadata(&key_path)
            .expect("key meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(cert_mode, 0o644);
        assert_eq!(key_mode, 0o600);

        let cert_pem = fs::read_to_string(&cert_path).expect("cert pem");
        let key_pem = fs::read_to_string(&key_path).expect("key pem");
        assert!(cert_pem.contains("BEGIN CERTIFICATE"));
        assert!(key_pem.contains("BEGIN PRIVATE KEY"));
        assert!(!key_pem.contains("CERTIFICATE"));
        let (_, parsed) = x509_parser::pem::parse_x509_pem(cert_pem.as_bytes()).expect("pem");
        let cert = parsed.parse_x509().expect("x509");
        let fingerprint = hex::encode(Sha256::digest(cert.as_ref()));
        assert_eq!(fingerprint, generated.sha256_fingerprint);
        let cn = cert
            .subject()
            .iter_common_name()
            .next()
            .and_then(|cn| cn.as_str().ok());
        assert_eq!(cn, Some(DEFAULT_COMMON_NAME));
        let sans: Vec<String> = cert
            .subject_alternative_name()
            .expect("san extension")
            .expect("san")
            .value
            .general_names
            .iter()
            .map(|name| name.to_string())
            .collect();
        assert_eq!(
            sans,
            vec![
                "IPAddress(c0:a8:01:14)".to_string(),
                "DNSName(impkeeper.local)".to_string()
            ]
        );
        assert!(
            cert.extended_key_usage()
                .expect("eku")
                .expect("eku ext")
                .value
                .server_auth
        );
        assert!(
            cert.key_usage()
                .expect("ku")
                .expect("ku ext")
                .value
                .digital_signature()
        );
        let public_key = cert.public_key();
        assert_eq!(
            public_key.algorithm.algorithm.to_id_string(),
            "1.2.840.10045.2.1"
        );
        let parameters = public_key
            .algorithm
            .parameters
            .as_ref()
            .expect("ec parameters");
        assert_eq!(
            parameters.data,
            &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07][..],
            "public key parameters must name prime256v1 (P-256)"
        );
        assert_eq!(public_key.subject_public_key.data.len(), 65);
        let basic = cert.basic_constraints().expect("bc").expect("bc ext").value;
        assert!(!basic.ca);
        assert_eq!(cert.validity().not_before.timestamp(), generated.not_before);
        assert_eq!(cert.validity().not_after.timestamp(), generated.not_after);
    }

    #[test]
    fn generation_refuses_existing_paths_symlinks_missing_parents_and_conflicts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cert_path = dir.path().join("cert.pem");
        let key_path = dir.path().join("key.pem");
        fs::write(&cert_path, "existing").expect("existing cert");
        assert_eq!(
            generate_certificate(
                &cert_path,
                &key_path,
                &["192.168.1.20".into()],
                30,
                DEFAULT_COMMON_NAME,
                1_798_000_000
            ),
            Err(CertificateError::InvalidFile)
        );
        assert_eq!(fs::read_to_string(&cert_path).unwrap(), "existing");
        assert!(!key_path.exists());

        let fresh_cert = dir.path().join("fresh-cert.pem");
        fs::write(&key_path, "existing key").expect("existing key");
        assert_eq!(
            generate_certificate(
                &fresh_cert,
                &key_path,
                &["192.168.1.20".into()],
                30,
                DEFAULT_COMMON_NAME,
                1_798_000_000
            ),
            Err(CertificateError::InvalidFile)
        );
        assert!(!fresh_cert.exists());
        fs::remove_file(&key_path).expect("remove key");

        let target = dir.path().join("target.pem");
        fs::write(&target, "target").expect("target");
        let link = dir.path().join("link.pem");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        assert_eq!(
            generate_certificate(
                &link,
                &key_path,
                &["192.168.1.20".into()],
                30,
                DEFAULT_COMMON_NAME,
                1_798_000_000
            ),
            Err(CertificateError::InvalidFile)
        );
        assert_eq!(
            generate_certificate(
                &fresh_cert,
                &fresh_cert,
                &["192.168.1.20".into()],
                30,
                DEFAULT_COMMON_NAME,
                1_798_000_000
            ),
            Err(CertificateError::InvalidFile)
        );
        let missing_parent = dir.path().join("missing").join("cert.pem");
        assert_eq!(
            generate_certificate(
                &missing_parent,
                &key_path,
                &["192.168.1.20".into()],
                30,
                DEFAULT_COMMON_NAME,
                1_798_000_000
            ),
            Err(CertificateError::InvalidFile)
        );
        assert_eq!(
            generate_certificate(
                &fresh_cert,
                &key_path,
                &["not a san".into()],
                30,
                DEFAULT_COMMON_NAME,
                1_798_000_000
            ),
            Err(CertificateError::InvalidSan)
        );
        assert_eq!(
            generate_certificate(
                &fresh_cert,
                &key_path,
                &["192.168.1.20".into()],
                0,
                DEFAULT_COMMON_NAME,
                1_798_000_000
            ),
            Err(CertificateError::InvalidDays)
        );
        assert_eq!(
            generate_certificate(
                &fresh_cert,
                &key_path,
                &["192.168.1.20".into()],
                30,
                "bad name",
                1_798_000_000
            ),
            Err(CertificateError::InvalidCommonName)
        );

        // An existing directory or a symlink in the key position is refused
        // without creating the other file.
        let cert_dir = dir.path().join("cert-dir");
        fs::create_dir(&cert_dir).expect("cert dir");
        assert_eq!(
            generate_certificate(
                &cert_dir,
                &key_path,
                &["192.168.1.20".into()],
                30,
                DEFAULT_COMMON_NAME,
                1_798_000_000
            ),
            Err(CertificateError::InvalidFile)
        );
        let fresh_cert_two = dir.path().join("fresh-cert-two.pem");
        assert_eq!(
            generate_certificate(
                &fresh_cert_two,
                &link,
                &["192.168.1.20".into()],
                30,
                DEFAULT_COMMON_NAME,
                1_798_000_000
            ),
            Err(CertificateError::InvalidFile)
        );
        assert!(!fresh_cert_two.exists());
    }

    #[test]
    fn write_failure_removes_both_created_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cert_path = dir.path().join("cert.pem");
        let key_path = dir.path().join("key.pem");
        assert_eq!(
            write_certificate_pair_with(
                &cert_path,
                "cert",
                &key_path,
                "key",
                |_file, _content, _mode| Err(std::io::Error::other("injected"))
            ),
            Err(CertificateError::Write)
        );
        assert!(
            !cert_path.exists(),
            "partial certificate file was not removed"
        );
        assert!(!key_path.exists(), "partial key file was not removed");
    }
}
