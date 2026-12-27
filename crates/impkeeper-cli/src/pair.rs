//! Operator device pairing (`pair qr`, ADR 0173): prints a one-time,
//! short-lived enrollment token as a QR code for a phone camera.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::{Args, Subcommand};
use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_security::audit::{AuditAction, AuditInput, AuditLog};
use impkeeper_security::certificate::certificate_file_fingerprint;
use impkeeper_security::enrollment::generate_enrollment_token;
use impkeeper_security::enrollment_store::{
    EnrollmentTokenStore, QR_TOKEN_TTL_SECONDS, validate_enrollment_token_store_path,
};
use impkeeper_security::worker_store::{
    PAIRING_CODE_TTL_SECONDS, WorkerState, generate_pairing_code,
};
use qrcode::{Color, EcLevel, QrCode};
use serde_json::{Value, json};

use crate::enrollment::{SessionStoreArgs, open_store};

/// Black on white whatever the terminal theme is; cameras need the contrast.
const COLOURS: &str = "\x1b[38;5;16;48;5;231m";
const RESET: &str = "\x1b[0m";
/// Light border around the code, in modules.
const QUIET_ZONE: usize = 4;

#[derive(Debug, Args)]
pub struct PairArgs {
    #[command(subcommand)]
    pub command: PairCommand,
}

#[derive(Debug, Subcommand)]
pub enum PairCommand {
    /// Print a QR code that pairs a phone browser once, within 10 minutes.
    Qr(QrArgs),
    /// Print a one-time code that pairs a worker node, within 10 minutes.
    Code(CodeArgs),
    /// List the worker nodes waiting for confirmation.
    Pending(SessionStoreArgs),
    /// Confirm one waiting worker node: only the id that machine printed.
    Confirm(ConfirmArgs),
}

#[derive(Debug, Args)]
pub struct CodeArgs {
    #[command(flatten)]
    pub store: SessionStoreArgs,
    /// Certificate the service presents (`--api-tls-cert`).
    #[arg(long)]
    pub tls_cert: PathBuf,
    /// Existing service audit database (`--api-audit-db`).
    #[arg(long)]
    pub audit_db: PathBuf,
}

#[derive(Debug, Args)]
pub struct ConfirmArgs {
    #[command(flatten)]
    pub store: SessionStoreArgs,
    /// Worker id of the `Paired as node-...` line on the worker machine. If
    /// the worker was refused, confirm nothing and revoke the waiting entry
    /// (`enrollment revoke --session <ID>`).
    #[arg(long)]
    pub worker: String,
    /// Existing service audit database (`--api-audit-db`).
    #[arg(long)]
    pub audit_db: PathBuf,
}

#[derive(Debug, Args)]
pub struct QrArgs {
    /// Durable store the service uses (`--api-enrollment-token-store`).
    #[arg(long)]
    pub token_store: PathBuf,
    /// HTTPS origin the phone opens, for example `https://192.168.1.20:8443`.
    #[arg(long)]
    pub url: String,
    /// Project the live view opens.
    #[arg(long)]
    pub project: String,
    /// Existing service audit database; without it the issuance is not audited.
    #[arg(long)]
    pub audit_db: Option<PathBuf>,
}

/// Exactly `https://host[:port]`: no user info, path, query or fragment.
pub(crate) fn is_https_origin(url: &str) -> bool {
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
fn is_project_id(project: &str) -> bool {
    (1..=64).contains(&project.len())
        && project
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Two modules per character cell, using half blocks.
fn render(code: &QrCode) -> String {
    let width = code.width();
    let colours = code.to_colors();
    let dark = |x: usize, y: usize| {
        let inside = QUIET_ZONE..QUIET_ZONE + width;
        inside.contains(&x)
            && inside.contains(&y)
            && colours[(y - QUIET_ZONE) * width + (x - QUIET_ZONE)] == Color::Dark
    };
    let size = width + 2 * QUIET_ZONE;
    let mut text = String::new();
    for y in (0..size).step_by(2) {
        text.push_str(COLOURS);
        for x in 0..size {
            text.push(match (dark(x, y), dark(x, y + 1)) {
                (true, true) => '\u{2588}',
                (true, false) => '\u{2580}',
                (false, true) => '\u{2584}',
                (false, false) => ' ',
            });
        }
        text.push_str(RESET);
        text.push('\n');
    }
    text
}

fn qr(args: &QrArgs) -> Result<String, Box<dyn std::error::Error>> {
    if !is_https_origin(&args.url) {
        return Err("invalid pair input: url".into());
    }
    if !is_project_id(&args.project) {
        return Err("invalid pair input: project".into());
    }
    if !validate_enrollment_token_store_path(&args.token_store) {
        return Err("invalid pair input: token_store".into());
    }
    let token = generate_enrollment_token()?;
    let link = format!("{}/?live=1&project={}#pair={token}", args.url, args.project);
    // The library error could quote the data, so it is replaced.
    let code = QrCode::with_error_correction_level(link.as_bytes(), EcLevel::M)
        .map_err(|_| "QR code generation failed")?;
    let now = SystemClock.now_unix_seconds();
    let expires_at = now + QR_TOKEN_TTL_SECONDS;
    let until = local_time(expires_at)?;
    let audit = args.audit_db.as_deref().map(open_audit).transpose()?;
    let record = |outcome: &str| match &audit {
        Some(audit) => append(audit, "pair qr", outcome, json!({})),
        None => Ok(()),
    };
    // Audit before mutation: without an audit row nothing is issued.
    record("started")?;
    EnrollmentTokenStore::open(&args.token_store)?.issue_qr(&token, now, expires_at)?;
    record("allowed")?;
    Ok(format!(
        "{}Scan with the phone camera. Valid for {} minutes, until {until}. Pairs one device.\n",
        render(&code),
        QR_TOKEN_TTL_SECONDS / 60
    ))
}

fn local_time(unix_seconds: i64) -> Result<String, jiff::Error> {
    Ok(jiff::Timestamp::from_second(unix_seconds)?
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .strftime("%H:%M:%S %Z")
        .to_string())
}

fn open_audit(path: &Path) -> Result<AuditLog, Box<dyn std::error::Error>> {
    AuditLog::open_existing(path, Arc::new(SystemClock))
        .map_err(|_| "audit database unavailable; nothing changed".into())
}

fn append(
    audit: &AuditLog,
    target: &str,
    outcome: &str,
    detail: Value,
) -> Result<(), Box<dyn std::error::Error>> {
    audit
        .append(AuditInput {
            project_id: None,
            actor: "operator-host".into(),
            action: AuditAction::Enrollment,
            target: target.into(),
            outcome: outcome.into(),
            detail,
        })
        .map(|_| ())
        .map_err(|_| "audit write failed".into())
}

fn code(args: &CodeArgs) -> Result<String, Box<dyn std::error::Error>> {
    let fingerprint = certificate_file_fingerprint(&args.tls_cert)?;
    let sessions = open_store(&args.store)?;
    let audit = open_audit(&args.audit_db)?;
    let code = generate_pairing_code().ok_or("randomness unavailable")?;
    let now = SystemClock.now_unix_seconds();
    let until = local_time(now + PAIRING_CODE_TTL_SECONDS)?;
    append(&audit, "pair code", "started", json!({}))?;
    sessions.issue_pairing_code(&code, now)?;
    append(&audit, "pair code", "allowed", json!({}))?;
    Ok(format!(
        "Pairing code: {code}\nServer certificate SHA-256: {fingerprint}\n\
         Valid for {} minutes, until {until}. Pairs one worker node, which you then confirm \
         (`impkeeper pair pending`, `impkeeper pair confirm`).\n\
         Confirm only the id in the worker's `Paired as node-...` line. If the worker was \
         refused, confirm nothing and revoke the waiting entry (`impkeeper enrollment \
         revoke`).\n",
        PAIRING_CODE_TTL_SECONDS / 60
    ))
}

fn pending(args: &SessionStoreArgs) -> Result<String, Box<dyn std::error::Error>> {
    let waiting: Vec<Value> = open_store(args)?
        .workers(SystemClock.now_unix_seconds())?
        .into_iter()
        .filter(|worker| worker.state == WorkerState::Pending)
        .map(|worker| {
            json!({
                "worker_id": worker.worker_id,
                "name": worker.name,
                "type": worker.kind,
                "source_address": worker.source_address,
                "created_at": worker.created_at,
            })
        })
        .collect();
    Ok(format!("{}\n", json!({ "pending": waiting })))
}

fn confirm(args: &ConfirmArgs) -> Result<String, Box<dyn std::error::Error>> {
    let sessions = open_store(&args.store)?;
    let audit = open_audit(&args.audit_db)?;
    let detail = json!({ "worker_id": args.worker });
    append(&audit, "pair confirm", "started", detail.clone())?;
    if !sessions.confirm_worker(&args.worker, SystemClock.now_unix_seconds())? {
        append(&audit, "pair confirm", "denied", detail)?;
        return Err("no waiting worker with this id".into());
    }
    append(&audit, "pair confirm", "allowed", detail)?;
    Ok(format!(
        "{}\n",
        json!({ "worker_id": args.worker, "confirmed": true })
    ))
}

/// Text for standard output; the token appears only inside the QR code.
pub fn run(args: &PairArgs) -> Result<String, Box<dyn std::error::Error>> {
    match &args.command {
        PairCommand::Qr(args) => qr(args),
        PairCommand::Code(args) => code(args),
        PairCommand::Pending(args) => pending(args),
        PairCommand::Confirm(args) => confirm(args),
    }
}
