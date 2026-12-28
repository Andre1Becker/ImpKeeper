//! `impkeeper vault init|put|list|scan`: operator vault population for the
//! `--provider-route` file (runner contract version 21, ADR 0139).
//!
//! The credential value is read only from noninteractive standard input.
//! It is never accepted on argv or from
//! the environment and never printed, logged or written to an audit row.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::{Args, Subcommand};
use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_core::ids::SystemRandom;
use impkeeper_security::audit::{AuditAction, AuditInput, AuditLog};
use impkeeper_security::scanner::SecretScanner;
use impkeeper_security::secret_input::{read_credential_value, read_owner_only_passphrase_file};
use impkeeper_security::vault::{
    KdfParams, UnlockMode, VAULT_FORMAT_VERSION, Vault, VaultError, VaultPath,
};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::provider_route::{same_path, valid_cli_path};

/// Identifier rule shared with the runner (`[A-Za-z0-9_-]`, 1..=64 bytes).
const MAX_TOKEN_BYTES: usize = 64;
const MAX_LABEL_CHARS: usize = 128;
const DEFAULT_KIND: &str = "api_key";
const AUDIT_TARGET_VAULT: &str = "vault";

#[derive(Debug, Args)]
pub struct VaultArgs {
    #[command(subcommand)]
    pub command: VaultCommand,
}

#[derive(Debug, Subcommand)]
pub enum VaultCommand {
    /// Create a new sealed vault file (mode 0600; an existing path is refused).
    Init(VaultInitArgs),
    /// Store one credential from piped or redirected stdin (never a terminal).
    Put(VaultPutArgs),
    /// List credential metadata (never values).
    List(VaultListArgs),
    /// Fail when any stored credential appears in files below the directories.
    Scan(VaultScanArgs),
}

#[derive(Debug, Args)]
pub struct VaultInitArgs {
    /// New vault file (must not exist; its parent directory must exist).
    #[arg(long)]
    pub vault_file: PathBuf,
    /// Owner-only (mode 0600 or 0400) regular file holding the vault passphrase.
    #[arg(long)]
    pub passphrase_file: PathBuf,
    /// Hash-chained audit SQLite database (created when absent).
    #[arg(long)]
    pub audit_db: PathBuf,
    /// Operator identifier recorded in the audit row.
    #[arg(long)]
    pub actor: String,
}

#[derive(Debug, Args)]
pub struct VaultPutArgs {
    /// Existing vault file.
    #[arg(long)]
    pub vault_file: PathBuf,
    /// Owner-only (mode 0600 or 0400) regular file holding the vault passphrase.
    #[arg(long)]
    pub passphrase_file: PathBuf,
    /// Hash-chained audit SQLite database (created when absent).
    #[arg(long)]
    pub audit_db: PathBuf,
    /// Operator identifier recorded in the audit row.
    #[arg(long)]
    pub actor: String,
    /// Project that owns the credential (the `run`/`serve` `--project`).
    #[arg(long)]
    pub project: String,
    /// Credential reference used by the route file `credential_ref`.
    #[arg(long)]
    pub credential_ref: String,
    /// Credential kind (default `api_key`; kept on `--replace` when omitted).
    #[arg(long)]
    pub kind: Option<String>,
    /// Display label (kept on `--replace` when omitted).
    #[arg(long)]
    pub label: Option<String>,
    /// Replace an existing credential (refused when it does not exist).
    #[arg(long)]
    pub replace: bool,
}

#[derive(Debug, Args)]
pub struct VaultListArgs {
    /// Existing vault file.
    #[arg(long)]
    pub vault_file: PathBuf,
    /// Owner-only (mode 0600 or 0400) regular file holding the vault passphrase.
    #[arg(long)]
    pub passphrase_file: PathBuf,
}

#[derive(Debug, Args)]
pub struct VaultScanArgs {
    /// Existing vault file.
    #[arg(long)]
    pub vault_file: PathBuf,
    /// Owner-only (mode 0600 or 0400) regular file holding the vault passphrase.
    #[arg(long)]
    pub passphrase_file: PathBuf,
    /// Directory to search (repeatable).
    #[arg(long = "dir", required = true)]
    pub dirs: Vec<PathBuf>,
}

type CliResult<T> = Result<T, Box<dyn std::error::Error>>;

fn invalid(field: &str) -> Box<dyn std::error::Error> {
    format!("invalid vault input: {field}").into()
}

fn fixed(label: &'static str) -> Box<dyn std::error::Error> {
    label.into()
}

pub(crate) fn valid_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_TOKEN_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// An absent path whose parent is an existing directory, or an existing
/// regular non-symlink file.
pub(crate) fn creatable_or_regular(path: &Path) -> bool {
    if !valid_cli_path(path) {
        return false;
    }
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata.file_type().is_file(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => parent_is_dir(path),
        Err(_) => false,
    }
}

fn parent_is_dir(path: &Path) -> bool {
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    std::fs::symlink_metadata(parent).is_ok_and(|metadata| metadata.file_type().is_dir())
}

/// An existing regular non-symlink file within `max` bytes.
pub(crate) fn existing_regular(path: &Path, max: u64) -> bool {
    valid_cli_path(path)
        && std::fs::symlink_metadata(path)
            .is_ok_and(|metadata| metadata.file_type().is_file() && metadata.len() <= max)
}

fn valid_label(label: &str) -> bool {
    label.chars().count() <= MAX_LABEL_CHARS && !label.chars().any(char::is_control)
}

fn distinct(paths: &[&Path]) -> bool {
    paths.iter().enumerate().all(|(index, left)| {
        paths[index + 1..]
            .iter()
            .all(|right| !same_path(left, right))
    })
}

fn clock() -> Arc<dyn Clock> {
    Arc::new(SystemClock)
}

fn open_unlocked(target: &Arc<VaultPath>, passphrase: &str) -> CliResult<Vault> {
    let mut vault = target.open(clock()).map_err(|error| match error {
        VaultError::Io(error) if error.kind() == std::io::ErrorKind::NotFound => {
            invalid("vault_file")
        }
        _ => fixed("vault open failed"),
    })?;
    vault
        .unlock(passphrase.as_bytes())
        .map_err(|_| fixed("vault unlock failed"))?;
    Ok(vault)
}

fn write_error(error: VaultError) -> Box<dyn std::error::Error> {
    if matches!(error, VaultError::DurabilityUncertain(_)) {
        fixed("vault publication durability uncertain; inspect current state before retrying")
    } else {
        fixed("vault write failed")
    }
}

/// Validates every labeled store path: each immediate parent must be an
/// owner-controlled directory, every covered SQLite name (and sidecar) must be
/// an unaliased regular file when present, and no two roles may share a name
/// or inode. Returns the offending field label on rejection.
pub(crate) fn separate_store_paths(
    files: &[(&'static str, &Path)],
    sqlite: &[(&'static str, &Path)],
) -> Result<(), &'static str> {
    use std::os::unix::fs::MetadataExt;
    for &(label, path) in files {
        if impkeeper_security::vault::open_trusted_parent(path).is_err() {
            return Err(label);
        }
    }
    let mut database_files: Vec<(&'static str, PathBuf)> = Vec::new();
    for &(label, path) in sqlite {
        if impkeeper_security::vault::open_trusted_parent(path).is_err() {
            return Err(label);
        }
        database_files.push((label, path.to_path_buf()));
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut sidecar = path.as_os_str().to_os_string();
            sidecar.push(suffix);
            database_files.push((label, sidecar.into()));
        }
    }
    let all: Vec<(&'static str, &Path)> = files
        .iter()
        .copied()
        .chain(
            database_files
                .iter()
                .map(|(label, path)| (*label, path.as_path())),
        )
        .collect();
    for (index, (_, left)) in all.iter().enumerate() {
        for (right_label, right) in &all[index + 1..] {
            if same_path(left, right) {
                return Err(*right_label);
            }
        }
    }
    for (label, path) in &database_files {
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() && meta.nlink() == 1 => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err(label),
        }
    }
    Ok(())
}

fn reject_known_metadata(fields: &[&str], excluded: &[&str]) -> CliResult<()> {
    if fields
        .iter()
        .any(|field| excluded.iter().any(|value| field.contains(value)))
    {
        return Err(invalid("metadata"));
    }
    Ok(())
}

fn open_audit(path: &Path) -> CliResult<AuditLog> {
    AuditLog::open(path, clock()).map_err(|_| fixed("vault audit failed"))
}

pub fn run(args: &VaultArgs) -> CliResult<Value> {
    match &args.command {
        VaultCommand::Init(init) => run_init(init),
        VaultCommand::Put(put) => run_put(put),
        VaultCommand::List(list) => run_list(list),
        VaultCommand::Scan(scan) => run_scan(scan),
    }
}

fn run_init(args: &VaultInitArgs) -> CliResult<Value> {
    // Every input is validated before any file is opened or created.
    if !valid_cli_path(&args.vault_file)
        || std::fs::symlink_metadata(&args.vault_file).is_ok()
        || !parent_is_dir(&args.vault_file)
    {
        return Err(invalid("vault_file"));
    }
    if !valid_cli_path(&args.passphrase_file) {
        return Err(invalid("passphrase_file"));
    }
    if !creatable_or_regular(&args.audit_db) {
        return Err(invalid("audit_db"));
    }
    if let Err(field) = separate_store_paths(
        &[
            ("vault_file", &args.vault_file),
            ("passphrase_file", &args.passphrase_file),
        ],
        &[("audit_db", &args.audit_db)],
    ) {
        return Err(invalid(field));
    }
    if !valid_token(&args.actor) {
        return Err(invalid("actor"));
    }
    let passphrase = read_owner_only_passphrase_file(&args.passphrase_file)
        .map_err(|_| invalid("passphrase_file"))?;
    reject_known_metadata(
        &[&args.actor, args.vault_file.to_str().unwrap_or_default()],
        &[passphrase.as_str()],
    )?;
    let target = VaultPath::bind(&args.vault_file).map_err(write_error)?;
    target.lock_exclusive().map_err(write_error)?;
    if std::fs::symlink_metadata(&args.vault_file).is_ok() {
        return Err(invalid("vault_file"));
    }
    let audit = open_audit(&args.audit_db)?;
    // Audit-first: an audit failure leaves no vault behind.
    audit
        .append_verified_excluding(
            AuditInput {
                project_id: None,
                actor: args.actor.clone(),
                action: AuditAction::PolicyChange,
                target: AUDIT_TARGET_VAULT.into(),
                outcome: "intent".into(),
                detail: json!({
                    "change": "vault_init_requested",
                    "format_version": VAULT_FORMAT_VERSION,
                    "unlock_mode": "manual",
                }),
            },
            &[passphrase.as_str()],
        )
        .map_err(|_| fixed("vault audit failed"))?;
    let mut random = SystemRandom;
    let kdf = KdfParams::interactive(&mut random).map_err(|_| fixed("vault write failed"))?;
    target
        .create_new(
            passphrase.as_bytes(),
            &mut random,
            clock(),
            kdf,
            UnlockMode::Manual,
        )
        .map_err(write_error)?;
    Ok(json!({
        "initialized": true,
        "format_version": VAULT_FORMAT_VERSION,
        "unlock_mode": "manual",
    }))
}

fn run_put(args: &VaultPutArgs) -> CliResult<Value> {
    validate_put(args)?;
    // Read before taking the writer lock; an idle pipe cannot block other
    // operators. Reopen and check the current snapshot only under the lock.
    let value = read_credential_value(stdin_fd()).map_err(|_| invalid("credential_value"))?;
    store_credential(args, &value)
}

/// `vault put` for a value the caller has already read and validated.
pub(crate) fn put_credential(args: &VaultPutArgs, value: &[u8]) -> CliResult<Value> {
    validate_put(args)?;
    store_credential(args, value)
}

fn validate_put(args: &VaultPutArgs) -> CliResult<()> {
    if !valid_cli_path(&args.vault_file) {
        return Err(invalid("vault_file"));
    }
    if !valid_cli_path(&args.passphrase_file) {
        return Err(invalid("passphrase_file"));
    }
    if !creatable_or_regular(&args.audit_db) {
        return Err(invalid("audit_db"));
    }
    if let Err(field) = separate_store_paths(
        &[
            ("vault_file", &args.vault_file),
            ("passphrase_file", &args.passphrase_file),
        ],
        &[("audit_db", &args.audit_db)],
    ) {
        return Err(invalid(field));
    }
    if !valid_token(&args.actor) {
        return Err(invalid("actor"));
    }
    if !valid_token(&args.project) {
        return Err(invalid("project"));
    }
    if !valid_token(&args.credential_ref) {
        return Err(invalid("credential_ref"));
    }
    if args.kind.as_deref().is_some_and(|kind| !valid_token(kind)) {
        return Err(invalid("kind"));
    }
    if args
        .label
        .as_deref()
        .is_some_and(|label| !valid_label(label))
    {
        return Err(invalid("label"));
    }
    Ok(())
}

fn store_credential(args: &VaultPutArgs, value: &[u8]) -> CliResult<Value> {
    let value_text = std::str::from_utf8(value).map_err(|_| invalid("credential_value"))?;
    let passphrase = read_owner_only_passphrase_file(&args.passphrase_file)
        .map_err(|_| invalid("passphrase_file"))?;
    let excluded = [passphrase.as_str(), value_text];
    reject_known_metadata(
        &[
            args.vault_file.to_str().unwrap_or_default(),
            args.passphrase_file.to_str().unwrap_or_default(),
            args.audit_db.to_str().unwrap_or_default(),
            &args.actor,
            &args.project,
            &args.credential_ref,
            args.kind.as_deref().unwrap_or_default(),
            args.label.as_deref().unwrap_or_default(),
        ],
        &excluded,
    )?;
    let target = VaultPath::bind(&args.vault_file).map_err(|_| fixed("vault open failed"))?;
    target.lock_exclusive().map_err(write_error)?;
    if let Err(field) = separate_store_paths(
        &[
            ("vault_file", &args.vault_file),
            ("passphrase_file", &args.passphrase_file),
        ],
        &[("audit_db", &args.audit_db)],
    ) {
        return Err(invalid(field));
    }
    let mut vault = open_unlocked(&target, &passphrase)?;
    let existing = vault
        .secret_records()
        .into_iter()
        .find(|record| record.project_id == args.project && record.id == args.credential_ref);
    match (&existing, args.replace) {
        (Some(_), false) => return Err(fixed("vault credential exists")),
        (None, true) => return Err(fixed("vault credential not found")),
        _ => {}
    }
    let kind = args
        .kind
        .clone()
        .or_else(|| existing.as_ref().map(|record| record.kind.clone()))
        .unwrap_or_else(|| DEFAULT_KIND.to_string());
    let label = args
        .label
        .clone()
        .or_else(|| existing.as_ref().map(|record| record.label.clone()))
        .unwrap_or_default();
    reject_known_metadata(&[&kind, &label], &excluded)?;
    let version = existing
        .as_ref()
        .map_or(Some(1), |record| record.version.checked_add(1))
        .ok_or_else(|| fixed("vault credential version exhausted"))?;
    let audit = open_audit(&args.audit_db)?;
    let change = if existing.is_some() {
        "vault_credential_replace_requested"
    } else {
        "vault_credential_store_requested"
    };
    audit
        .append_verified_excluding_with_caller_target(
            AuditInput {
                project_id: Some(args.project.clone()),
                actor: args.actor.clone(),
                action: AuditAction::PolicyChange,
                target: args.credential_ref.clone(),
                outcome: "intent".into(),
                detail: json!({
                    "change": change,
                    "credential_ref": args.credential_ref,
                    "kind": kind,
                    "version": version,
                }),
            },
            &excluded,
        )
        .map_err(|_| fixed("vault audit failed"))?;
    let stored = vault
        .put_secret(&args.project, &args.credential_ref, &kind, &label, value)
        .map_err(write_error)?;
    Ok(json!({
        "project_id": args.project,
        "credential_ref": args.credential_ref,
        "kind": kind,
        "label": label,
        "version": stored,
        "stored": true,
        "replaced": existing.is_some(),
    }))
}

fn run_scan(args: &VaultScanArgs) -> CliResult<Value> {
    if !valid_cli_path(&args.vault_file) {
        return Err(invalid("vault_file"));
    }
    if !valid_cli_path(&args.passphrase_file)
        || !distinct(&[&args.vault_file, &args.passphrase_file])
    {
        return Err(invalid("passphrase_file"));
    }
    // A missing directory would scan nothing and look clean.
    if !args.dirs.iter().all(|dir| {
        valid_cli_path(dir)
            && std::fs::symlink_metadata(dir).is_ok_and(|metadata| metadata.is_dir())
    }) {
        return Err(invalid("dir"));
    }
    let passphrase = read_owner_only_passphrase_file(&args.passphrase_file)
        .map_err(|_| invalid("passphrase_file"))?;
    let target = VaultPath::bind(&args.vault_file).map_err(|_| fixed("vault open failed"))?;
    let mut vault = open_unlocked(&target, &passphrase)?;
    let mut values = Vec::new();
    for record in vault.secret_records() {
        let (_, value) = vault
            .get_secret(&record.project_id, &record.id)
            .map_err(|_| fixed("vault scan failed"))?;
        // `vault put` stores visible ASCII only; anything else cannot be checked.
        let text = std::str::from_utf8(value.expose()).map_err(|_| fixed("vault scan failed"))?;
        values.push(Zeroizing::new(text.to_string()));
    }
    if values.is_empty() {
        return Err(fixed("vault scan has no credentials"));
    }
    let scanner = SecretScanner::with_redactor_encodings(values.iter().map(|v| v.as_str()))
        .map_err(|_| fixed("vault scan failed"))?;
    let mut files_scanned = 0;
    let mut findings = Vec::new();
    for dir in &args.dirs {
        let report = scanner
            .scan_dir(dir)
            .map_err(|_| fixed("vault scan failed"))?;
        // One empty or mistaken directory must not hide behind another.
        if report.files_scanned == 0 {
            return Err(fixed("vault scan found no files"));
        }
        files_scanned += report.files_scanned;
        findings.extend(report.findings);
    }
    // A path that itself holds a credential is counted, never echoed.
    let shown: Vec<String> = findings
        .iter()
        .map(|path| path.display().to_string())
        .filter(|path| !scanner.scan_bytes(path.as_bytes()))
        .collect();
    Ok(json!({
        "clean": findings.is_empty(),
        "credentials_checked": values.len(),
        "files_scanned": files_scanned,
        "finding_count": findings.len(),
        "findings": shown,
    }))
}

fn stdin_fd() -> std::os::fd::RawFd {
    use std::os::fd::AsRawFd;
    std::io::stdin().as_raw_fd()
}

fn run_list(args: &VaultListArgs) -> CliResult<Value> {
    if !valid_cli_path(&args.vault_file) {
        return Err(invalid("vault_file"));
    }
    if !valid_cli_path(&args.passphrase_file)
        || !distinct(&[&args.vault_file, &args.passphrase_file])
    {
        return Err(invalid("passphrase_file"));
    }
    let passphrase = read_owner_only_passphrase_file(&args.passphrase_file)
        .map_err(|_| invalid("passphrase_file"))?;
    reject_known_metadata(
        &[
            args.vault_file.to_str().unwrap_or_default(),
            args.passphrase_file.to_str().unwrap_or_default(),
        ],
        &[passphrase.as_str()],
    )?;
    let target = VaultPath::bind(&args.vault_file).map_err(|_| fixed("vault open failed"))?;
    let vault = open_unlocked(&target, &passphrase)?;
    let credentials: Vec<Value> = vault
        .secret_records()
        .into_iter()
        .map(|record| {
            json!({
                "project_id": record.project_id,
                "credential_ref": record.id,
                "kind": record.kind,
                "label": record.label,
                "version": record.version,
                "created_at": record.created_at,
                "updated_at": record.updated_at,
            })
        })
        .collect();
    // Every echoed value is checked against the known passphrase.
    let echoed = serde_json::to_string(&credentials).map_err(|_| fixed("vault list failed"))?;
    reject_known_metadata(&[echoed.as_str()], &[passphrase.as_str()])?;
    Ok(json!({
        "credentials": credentials,
    }))
}
