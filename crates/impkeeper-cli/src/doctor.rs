//! Read-only offline installation doctor (`impkeeper doctor`, Round 23
//! Q285–Q289, doctor contract v1). Every check reads durable state only: the
//! SQLite database is never opened in write mode, a non-empty write-ahead log
//! is inspected through a private temporary copy (database plus WAL) and an
//! installation without a pending WAL is opened with SQLite `immutable=1`, so
//! SQLite never creates `-shm`/`-wal` side files in the data directory. No
//! network call, no directory creation, no migration, no permission change and
//! no `--fix` exist here.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::Args;
use impkeeper_core::DOCTOR_CONTRACT_VERSION;
use impkeeper_core::clock::SystemClock;
use impkeeper_core::live::LiveCallPolicy;
use impkeeper_providers::capability::{CapabilityRegistry, ConsentDecision, RegistryError};
use impkeeper_providers::contract::ProviderKind;
use impkeeper_security::audit::{AuditError, GENESIS_HASH, verify_chain_read_only};
use impkeeper_security::enrollment::{MAX_ENROLLMENT_TOKEN_READ_BYTES, MIN_ENROLLMENT_TOKEN_BYTES};
use impkeeper_security::scanner::SecretScanner;
use impkeeper_security::secret_input::MAX_PASSPHRASE_BYTES;
use impkeeper_security::vault::{MAX_VAULT_FILE_BYTES, open_trusted_parent};
use impkeeper_security::web_ui::WebUiBundle;
use impkeeper_storage::emergency_stop::read_emergency_stop_state;
use impkeeper_storage::migrations;
use impkeeper_storage::setup::{SetupPhase, read_setup_progress, read_setup_step_detail};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::Serialize;
use serde_json::{Value, json};

use crate::provider_route::{
    ProviderRouteConfig, missing_route_references, parse_provider_route,
    validate_provider_route_paths,
};

/// Stable check IDs of doctor contract v1 (WP01 core checks).
pub const CHECK_BINARY_VERSION: &str = "doctor.binary_version";
pub const CHECK_DATA_DIRECTORY: &str = "doctor.data_directory";
pub const CHECK_SCHEMA_MIGRATIONS: &str = "doctor.schema_migrations";
pub const CHECK_SQLITE_INTEGRITY: &str = "doctor.sqlite_integrity";
pub const CHECK_AUDIT_CHAIN: &str = "doctor.audit_chain";
pub const CHECK_LIVE_CALL_GUARD: &str = "doctor.live_call_guard";
pub const CHECK_CANARY_SCAN: &str = "doctor.canary_scan";
pub const CHECK_SETUP: &str = "doctor.setup";
pub const CHECK_VAULT: &str = "doctor.vault";
pub const CHECK_OWNER_AUTH: &str = "doctor.owner_auth";
pub const CHECK_PROVIDER_ROUTES: &str = "doctor.provider_routes";
pub const CHECK_PROVIDER_CONSENT: &str = "doctor.provider_consent";
pub const CHECK_EMERGENCY_STOP: &str = "doctor.emergency_stop";
pub const CHECK_EXTENSION_INTEGRITY: &str = "doctor.extension_integrity";
pub const CHECK_FTS5: &str = "doctor.fts5";
pub const CHECK_WORKERS_MCP: &str = "doctor.workers_mcp";
pub const CHECK_ASSET_COMPATIBILITY: &str = "doctor.asset_compatibility";
/// The migration that added the emergency-stop tables.
const EMERGENCY_STOP_MIGRATION: i64 = 12;
/// The migration that created the `events_fts` index.
const EVENTS_FTS_MIGRATION: i64 = 1;
/// The migration that added the extension registry installs.
const EXTENSION_REGISTRY_MIGRATION: i64 = 26;
/// The migration that added the extension lockfile and offline cache.
const EXTENSION_LOCKFILE_MIGRATION: i64 = 27;
/// The migration that added extension worker and MCP records.
const EXTENSION_WORKERS_MIGRATION: i64 = 28;
/// The migration that rebuilt the knowledge schema the doctor can evaluate.
const KNOWLEDGE_SCHEMA_MIGRATION: i64 = 50;
/// Primary remedy for stored tables that an already-recorded migration
/// created: `impkeeper migrate --db <path>` skips every version recorded in
/// `schema_migrations`, so it cannot recreate them; only a backup restores
/// them. `impkeeper migrate` is mentioned only for an unmigrated database.
const RESTORE_INSTALLATION: &str = "restore the installation database from backup";
/// FTS5 shadow tables SQLite creates for `events_fts`.
const FTS5_SHADOW_TABLES: [&str; 5] = [
    "events_fts_data",
    "events_fts_idx",
    "events_fts_content",
    "events_fts_docsize",
    "events_fts_config",
];
const MAX_ASSET_MISSING_PATHS: usize = 8;

/// Upper bound of `--canary` values the doctor scans for in one run.
pub const MAX_DOCTOR_CANARIES: usize = 16;
/// Upper bound of characters of a single `--canary` value.
pub const MAX_CANARY_CHARS: usize = 256;
const MAX_QUICK_CHECK_ROWS: usize = 5;

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Installation SQLite database to inspect (read-only).
    #[arg(long)]
    pub db: PathBuf,
    /// Installation data directory to inspect (defaults to the database's parent directory).
    #[arg(long)]
    pub data_dir: Option<PathBuf>,
    /// Served web UI bundle directory to validate read-only (same rules as `serve --api-ui-dir`).
    #[arg(long = "ui-dir")]
    pub ui_dir: Option<PathBuf>,
    /// Print the versioned JSON report instead of human-readable text.
    #[arg(long)]
    pub json: bool,
    /// Treat `warn` findings as failures for the exit code.
    #[arg(long)]
    pub strict: bool,
    /// Canary value to scan for across the data directory; repeatable and never echoed.
    #[arg(long = "canary", value_name = "VALUE")]
    pub canary: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Ok,
    Info,
    Warn,
    Fail,
}

impl Severity {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Fail => "fail",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DoctorCheck {
    pub id: &'static str,
    pub severity: Severity,
    pub message: String,
    pub detail: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DoctorSummary {
    pub ok: usize,
    pub info: usize,
    pub warn: usize,
    pub fail: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    pub contract_version: u32,
    pub strict: bool,
    pub passed: bool,
    pub summary: DoctorSummary,
    pub checks: Vec<DoctorCheck>,
}

fn check(
    id: &'static str,
    severity: Severity,
    message: impl Into<String>,
    detail: Value,
) -> DoctorCheck {
    DoctorCheck {
        id,
        severity,
        message: message.into(),
        detail,
        remediation: None,
    }
}

fn with_remediation(mut check: DoctorCheck, remediation: impl Into<String>) -> DoctorCheck {
    check.remediation = Some(remediation.into());
    check
}

fn classify_sqlite_error(err: &rusqlite::Error) -> &'static str {
    if matches!(
        err.sqlite_error_code(),
        Some(rusqlite::ErrorCode::NotADatabase)
    ) {
        "not_a_database"
    } else {
        "unreadable"
    }
}

fn sqlite_uri(path: &Path, query: &str) -> String {
    use std::fmt::Write as _;
    #[cfg(unix)]
    let raw: Vec<u8> = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let raw: Vec<u8> = path.to_string_lossy().into_owned().into_bytes();
    let mut encoded = String::from("file:");
    for byte in raw {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                encoded.push(byte as char);
            }
            _ => {
                let _ = write!(encoded, "%{byte:02x}");
            }
        }
    }
    encoded.push('?');
    encoded.push_str(query);
    encoded
}

fn open_with_flags(target: &str) -> Result<Connection, &'static str> {
    let conn = Connection::open_with_flags(
        target,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|err| classify_sqlite_error(&err))?;
    conn.execute_batch("PRAGMA query_only = ON;")
        .map_err(|err| classify_sqlite_error(&err))?;
    Ok(conn)
}

fn sibling_path(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn snapshot_base(data_dir: &Path) -> Option<PathBuf> {
    let data_canon = fs::canonicalize(data_dir).ok();
    let mut candidates = vec![std::env::temp_dir(), PathBuf::from("/tmp")];
    if let Some(parent) = data_dir
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        candidates.push(parent.to_path_buf());
    }
    for candidate in candidates {
        if candidate.as_os_str().is_empty() || !candidate.is_dir() {
            continue;
        }
        if let Some(data) = &data_canon {
            let resolved = match fs::canonicalize(&candidate) {
                Ok(resolved) => resolved,
                Err(_) => continue,
            };
            if resolved.starts_with(data) {
                continue;
            }
        }
        return Some(candidate);
    }
    None
}

struct ReadOnlyConnection {
    conn: Connection,
    _snapshot: Option<tempfile::TempDir>,
}

enum DatabaseAccess {
    Missing,
    Unreadable(&'static str),
    Open(ReadOnlyConnection),
}

impl DatabaseAccess {
    fn reason(&self) -> Option<&'static str> {
        match self {
            Self::Missing => Some("missing"),
            Self::Unreadable(reason) => Some(reason),
            Self::Open(_) => None,
        }
    }

    fn connection(&self) -> Option<&Connection> {
        match self {
            Self::Open(open) => Some(&open.conn),
            _ => None,
        }
    }
}

fn open_read_only_database(path: &Path, data_dir: &Path) -> DatabaseAccess {
    match fs::metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return DatabaseAccess::Missing,
        Err(_) => return DatabaseAccess::Unreadable("unreadable"),
        Ok(meta) if !meta.is_file() => return DatabaseAccess::Unreadable("unreadable"),
        Ok(_) => {}
    }
    // Resolve symlinks before probing side files so a symlinked `--db` uses
    // the side files of the database it points at.
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let wal_path = sibling_path(&resolved, "-wal");
    let journal_path = sibling_path(&resolved, "-journal");
    let pending_side_file = |side: &Path| {
        fs::metadata(side)
            .map(|meta| meta.len() > 0)
            .unwrap_or(false)
    };
    let wal_pending = pending_side_file(&wal_path);
    let journal_pending = pending_side_file(&journal_path);
    if wal_pending || journal_pending {
        // Snapshot the database and its pending WAL or hot journal into a
        // private temporary directory outside the data directory, so SQLite
        // recovery and rollback never touch the installation.
        let base = match snapshot_base(data_dir) {
            Some(base) => base,
            None => return DatabaseAccess::Unreadable("snapshot_unavailable"),
        };
        let snapshot = match tempfile::Builder::new()
            .prefix("impkeeper-doctor-")
            // The copies keep the source file modes, so the directory is what
            // keeps other local users out.
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(&base)
        {
            Ok(dir) => dir,
            Err(_) => return DatabaseAccess::Unreadable("snapshot_unavailable"),
        };
        let copied_db = snapshot.path().join("snapshot.sqlite");
        let copied_wal = snapshot.path().join("snapshot.sqlite-wal");
        let copied_journal = snapshot.path().join("snapshot.sqlite-journal");
        if fs::copy(&resolved, &copied_db).is_err() {
            return DatabaseAccess::Unreadable("unreadable");
        }
        if wal_pending && fs::copy(&wal_path, &copied_wal).is_err() {
            return DatabaseAccess::Unreadable("unreadable");
        }
        if journal_pending && fs::copy(&journal_path, &copied_journal).is_err() {
            return DatabaseAccess::Unreadable("unreadable");
        }
        // The copy is private and disposable, so SQLite may recover a pending
        // WAL or roll back a hot journal there; the original files stay
        // untouched because this connection never points at them.
        let conn = match Connection::open(&copied_db) {
            Ok(conn) => conn,
            Err(err) => return DatabaseAccess::Unreadable(classify_sqlite_error(&err)),
        };
        return DatabaseAccess::Open(ReadOnlyConnection {
            conn,
            _snapshot: Some(snapshot),
        });
    }
    let uri = sqlite_uri(&resolved, "immutable=1");
    match open_with_flags(&uri) {
        Ok(conn) => DatabaseAccess::Open(ReadOnlyConnection {
            conn,
            _snapshot: None,
        }),
        Err(reason) => DatabaseAccess::Unreadable(reason),
    }
}

fn table_exists(conn: &Connection, name: &str) -> Result<bool, rusqlite::Error> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [name],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

fn schema_migration_versions(conn: &Connection) -> Result<Vec<i64>, rusqlite::Error> {
    let mut stmt = conn.prepare("SELECT version FROM schema_migrations")?;
    let rows = stmt.query_map([], |row| row.get::<_, i64>(0))?;
    rows.collect()
}

/// Whether `schema_migrations` records the given migration version. A database
/// without the table records no version.
fn migration_recorded(conn: &Connection, version: i64) -> Result<bool, rusqlite::Error> {
    if !table_exists(conn, "schema_migrations")? {
        return Ok(false);
    }
    Ok(schema_migration_versions(conn)?.contains(&version))
}

fn database_remediation(reason: &str, db: &Path) -> String {
    match reason {
        "missing" => format!("run `impkeeper migrate --db {}`", db.display()),
        "snapshot_unavailable" => format!(
            "make a temporary directory outside the data directory available (TMPDIR) and re-run `impkeeper doctor --db {}`",
            db.display()
        ),
        _ => format!(
            "restore the installation database from backup and verify it with `impkeeper audit-verify --db {}`",
            db.display()
        ),
    }
}

fn check_binary_version() -> DoctorCheck {
    check(
        CHECK_BINARY_VERSION,
        Severity::Ok,
        format!(
            "impkeeper {} (doctor contract v{DOCTOR_CONTRACT_VERSION})",
            env!("CARGO_PKG_VERSION")
        ),
        json!({
            "name": "impkeeper",
            "version": env!("CARGO_PKG_VERSION"),
            "contract_version": DOCTOR_CONTRACT_VERSION,
        }),
    )
}

fn check_data_directory(data_dir: &Path) -> DoctorCheck {
    let meta = match fs::metadata(data_dir) {
        Err(_) => {
            return with_remediation(
                check(
                    CHECK_DATA_DIRECTORY,
                    Severity::Fail,
                    "data directory does not exist",
                    json!({"path": data_dir.display().to_string(), "exists": false}),
                ),
                "create the data directory (for example `mkdir -p <dir>`) and run `impkeeper migrate`",
            );
        }
        Ok(meta) => meta,
    };
    if !meta.is_dir() {
        return with_remediation(
            check(
                CHECK_DATA_DIRECTORY,
                Severity::Fail,
                "data path is not a directory",
                json!({"path": data_dir.display().to_string(), "exists": true}),
            ),
            "point `--data-dir` at the installation data directory",
        );
    }
    #[cfg(unix)]
    {
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return with_remediation(
                check(
                    CHECK_DATA_DIRECTORY,
                    Severity::Warn,
                    "data directory permissions are wider than owner-only",
                    json!({
                        "path": data_dir.display().to_string(),
                        "exists": true,
                        "mode": format!("{:04o}", mode),
                    }),
                ),
                format!("chmod 700 '{}'", data_dir.display()),
            );
        }
        check(
            CHECK_DATA_DIRECTORY,
            Severity::Ok,
            "data directory exists with owner-only permissions",
            json!({
                "path": data_dir.display().to_string(),
                "exists": true,
                "mode": format!("{:04o}", mode),
            }),
        )
    }
    #[cfg(not(unix))]
    {
        check(
            CHECK_DATA_DIRECTORY,
            Severity::Ok,
            "data directory exists",
            json!({"path": data_dir.display().to_string(), "exists": true}),
        )
    }
}

fn check_schema_migrations(db: &Path, database: &DatabaseAccess) -> DoctorCheck {
    let latest = migrations::latest_version();
    let conn = match database.connection() {
        Some(conn) => conn,
        None => {
            let reason = database.reason().unwrap_or("unreadable");
            return with_remediation(
                check(
                    CHECK_SCHEMA_MIGRATIONS,
                    Severity::Fail,
                    "installation database is not readable",
                    json!({"reason": reason, "expected_schema_version": latest}),
                ),
                database_remediation(reason, db),
            );
        }
    };
    let has_table = match table_exists(conn, "schema_migrations") {
        Ok(value) => value,
        Err(err) => {
            let reason = classify_sqlite_error(&err);
            return with_remediation(
                check(
                    CHECK_SCHEMA_MIGRATIONS,
                    Severity::Fail,
                    "installation database is not a readable SQLite database",
                    json!({"reason": reason, "expected_schema_version": latest}),
                ),
                database_remediation(reason, db),
            );
        }
    };
    if !has_table {
        let pending: Vec<Value> = migrations::MIGRATIONS
            .iter()
            .map(|migration| json!({"version": migration.version, "name": migration.name}))
            .collect();
        return with_remediation(
            check(
                CHECK_SCHEMA_MIGRATIONS,
                Severity::Fail,
                "schema_migrations table is missing",
                json!({
                    "schema_version": 0,
                    "expected_schema_version": latest,
                    "pending_migrations": pending,
                }),
            ),
            format!("run `impkeeper migrate --db {}`", db.display()),
        );
    }
    let applied_versions = match schema_migration_versions(conn) {
        Ok(versions) => versions,
        Err(_) => {
            return with_remediation(
                check(
                    CHECK_SCHEMA_MIGRATIONS,
                    Severity::Fail,
                    "schema_migrations could not be read",
                    json!({"reason": "unreadable", "expected_schema_version": latest}),
                ),
                format!(
                    "restore the installation database from backup and verify it with `impkeeper audit-verify --db {}`",
                    db.display()
                ),
            );
        }
    };
    let current = applied_versions.iter().copied().max().unwrap_or(0);
    if current > latest {
        return with_remediation(
            check(
                CHECK_SCHEMA_MIGRATIONS,
                Severity::Fail,
                "database schema is newer than this binary supports",
                json!({
                    "schema_version": current,
                    "expected_schema_version": latest,
                }),
            ),
            format!("install an impkeeper binary that supports schema version {current}"),
        );
    }
    let pending: Vec<Value> = migrations::MIGRATIONS
        .iter()
        .filter(|migration| !applied_versions.contains(&migration.version))
        .map(|migration| json!({"version": migration.version, "name": migration.name}))
        .collect();
    if !pending.is_empty() {
        return with_remediation(
            check(
                CHECK_SCHEMA_MIGRATIONS,
                Severity::Fail,
                format!("{} pending migration(s)", pending.len()),
                json!({
                    "schema_version": current,
                    "expected_schema_version": latest,
                    "pending_migrations": pending,
                }),
            ),
            format!("run `impkeeper migrate --db {}`", db.display()),
        );
    }
    check(
        CHECK_SCHEMA_MIGRATIONS,
        Severity::Ok,
        format!("schema is current at version {current}"),
        json!({
            "schema_version": current,
            "expected_schema_version": latest,
        }),
    )
}

fn check_sqlite_integrity(db: &Path, database: &DatabaseAccess) -> DoctorCheck {
    let conn = match database.connection() {
        Some(conn) => conn,
        None => {
            let reason = database.reason().unwrap_or("unreadable");
            return with_remediation(
                check(
                    CHECK_SQLITE_INTEGRITY,
                    Severity::Fail,
                    "installation database is not readable for the integrity check",
                    json!({"reason": reason}),
                ),
                database_remediation(reason, db),
            );
        }
    };
    let rows = match conn.prepare("PRAGMA quick_check") {
        Ok(mut stmt) => {
            let mapped = stmt.query_map([], |row| row.get::<_, String>(0));
            match mapped {
                Ok(rows) => rows.collect::<Result<Vec<_>, _>>(),
                Err(err) => Err(err),
            }
        }
        Err(err) => Err(err),
    };
    let rows = match rows {
        Ok(rows) => rows,
        Err(err) => {
            let reason = classify_sqlite_error(&err);
            return with_remediation(
                check(
                    CHECK_SQLITE_INTEGRITY,
                    Severity::Fail,
                    "SQLite integrity quick_check could not run",
                    json!({"reason": reason}),
                ),
                database_remediation(reason, db),
            );
        }
    };
    if rows.len() == 1 && rows[0] == "ok" {
        return check(
            CHECK_SQLITE_INTEGRITY,
            Severity::Ok,
            "SQLite integrity quick_check returned ok",
            json!({"quick_check": "ok"}),
        );
    }
    let shown: Vec<&str> = rows
        .iter()
        .take(MAX_QUICK_CHECK_ROWS)
        .map(String::as_str)
        .collect();
    with_remediation(
        check(
            CHECK_SQLITE_INTEGRITY,
            Severity::Fail,
            "SQLite integrity quick_check reported problems",
            json!({
                "quick_check": "problems",
                "rows": shown,
                "row_count": rows.len(),
            }),
        ),
        format!(
            "restore the installation database from backup and verify it with `impkeeper audit-verify --db {}`",
            db.display()
        ),
    )
}

fn check_audit_chain(db: &Path, database: &DatabaseAccess) -> DoctorCheck {
    let conn = match database.connection() {
        Some(conn) => conn,
        None => {
            let reason = database.reason().unwrap_or("unreadable");
            return with_remediation(
                check(
                    CHECK_AUDIT_CHAIN,
                    Severity::Fail,
                    "audit hash chain is not readable",
                    json!({"reason": reason}),
                ),
                database_remediation(reason, db),
            );
        }
    };
    match table_exists(conn, "audit_log") {
        Ok(true) => {}
        Ok(false) => {
            return with_remediation(
                check(
                    CHECK_AUDIT_CHAIN,
                    Severity::Fail,
                    "audit log table is missing",
                    json!({"reason": "table_missing"}),
                ),
                format!("run `impkeeper migrate --db {}`", db.display()),
            );
        }
        Err(err) => {
            let reason = classify_sqlite_error(&err);
            return with_remediation(
                check(
                    CHECK_AUDIT_CHAIN,
                    Severity::Fail,
                    "audit log table could not be inspected",
                    json!({"reason": reason}),
                ),
                format!("run `impkeeper audit-verify --db {}`", db.display()),
            );
        }
    }
    match verify_chain_read_only(conn) {
        Ok(entries) => {
            let head = entries
                .last()
                .map(|entry| entry.hash.clone())
                .unwrap_or_else(|| GENESIS_HASH.to_string());
            check(
                CHECK_AUDIT_CHAIN,
                Severity::Ok,
                format!("audit hash chain verified ({} entries)", entries.len()),
                json!({"entries": entries.len(), "head_hash": head}),
            )
        }
        Err(AuditError::ChainBroken(seq)) => with_remediation(
            check(
                CHECK_AUDIT_CHAIN,
                Severity::Fail,
                format!("audit hash chain is broken at seq {seq}"),
                json!({"broken_at_seq": seq}),
            ),
            format!("run `impkeeper audit-verify --db {}`", db.display()),
        ),
        Err(_) => with_remediation(
            check(
                CHECK_AUDIT_CHAIN,
                Severity::Fail,
                "audit hash chain could not be verified",
                json!({"reason": "audit_unreadable"}),
            ),
            format!("run `impkeeper audit-verify --db {}`", db.display()),
        ),
    }
}

fn check_live_call_guard() -> DoctorCheck {
    let policy = LiveCallPolicy::from_env();
    match policy.disabled_label() {
        Some(label) => check(
            CHECK_LIVE_CALL_GUARD,
            Severity::Ok,
            format!("live provider calls are disabled: {label}"),
            json!({"live_calls_disabled": true, "label": label}),
        ),
        None => with_remediation(
            check(
                CHECK_LIVE_CALL_GUARD,
                Severity::Warn,
                "live provider calls are authorized in this environment",
                json!({
                    "live_calls_disabled": false,
                    "route_count": policy.route_count(),
                }),
            ),
            "unset `IMPKEEPER_ALLOW_LIVE_CALLS` and `IMPKEEPER_LIVE_ROUTES` (default CI guard: `impkeeper assert-live-calls-disabled`)",
        ),
    }
}

fn check_canary_scan(data_dir: &Path, canaries: &[String]) -> DoctorCheck {
    if canaries.len() > MAX_DOCTOR_CANARIES
        || canaries
            .iter()
            .any(|canary| canary.is_empty() || canary.chars().count() > MAX_CANARY_CHARS)
    {
        return with_remediation(
            check(
                CHECK_CANARY_SCAN,
                Severity::Fail,
                "canary scan configuration is invalid",
                json!({
                    "reason": "canary_invalid",
                    "canaries_configured": canaries.len(),
                }),
            ),
            format!(
                "pass at most {MAX_DOCTOR_CANARIES} non-empty `--canary` values of at most {MAX_CANARY_CHARS} characters"
            ),
        );
    }
    if canaries.is_empty() {
        return check(
            CHECK_CANARY_SCAN,
            Severity::Info,
            "no canary values configured; scan skipped",
            json!({"canaries_configured": 0}),
        );
    }
    if !data_dir.is_dir() {
        return with_remediation(
            check(
                CHECK_CANARY_SCAN,
                Severity::Fail,
                "data directory is unavailable for the canary scan",
                json!({
                    "reason": "data_directory_missing",
                    "canaries_configured": canaries.len(),
                }),
            ),
            "create the data directory and re-run `impkeeper doctor`",
        );
    }
    let scan_root = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let scanner = match SecretScanner::new(canaries.to_vec()) {
        Ok(scanner) => scanner,
        Err(_) => {
            return with_remediation(
                check(
                    CHECK_CANARY_SCAN,
                    Severity::Fail,
                    "canary scan configuration is invalid",
                    json!({
                        "reason": "canary_invalid",
                        "canaries_configured": canaries.len(),
                    }),
                ),
                "pass non-empty `--canary` values and re-run `impkeeper doctor`",
            );
        }
    };
    match scanner.scan_dir(&scan_root) {
        Ok(report) if report.is_clean() => check(
            CHECK_CANARY_SCAN,
            Severity::Ok,
            format!(
                "canary scan found no configured canary in {} file(s)",
                report.files_scanned
            ),
            json!({
                "canaries_configured": canaries.len(),
                "files_scanned": report.files_scanned,
                "findings": [],
            }),
        ),
        Ok(report) => {
            let findings: Vec<String> = report
                .findings
                .iter()
                .map(|path| path.display().to_string())
                .collect();
            with_remediation(
                check(
                    CHECK_CANARY_SCAN,
                    Severity::Fail,
                    format!(
                        "configured canary value found in {} file(s)",
                        findings.len()
                    ),
                    json!({
                        "canaries_configured": canaries.len(),
                        "files_scanned": report.files_scanned,
                        "findings": findings,
                    }),
                ),
                "remove the listed files or redact the canary, rotate the exposed secret and re-run `impkeeper doctor`",
            )
        }
        Err(_) => with_remediation(
            check(
                CHECK_CANARY_SCAN,
                Severity::Fail,
                "canary scan could not read the data directory",
                json!({
                    "reason": "scan_unreadable",
                    "canaries_configured": canaries.len(),
                }),
            ),
            "check the data directory permissions and re-run `impkeeper doctor`",
        ),
    }
}

/// First-run setup state (Q300). The recorded files are not checked.
fn check_setup(db: &Path, database: &DatabaseAccess) -> DoctorCheck {
    let progress = match database.connection() {
        Some(conn) => read_setup_progress(conn)
            .map(|progress| (progress.phase(), progress.missing_steps().to_vec()))
            .map_err(|err| classify_sqlite_error(&err)),
        None if matches!(database, DatabaseAccess::Missing) => Ok((
            SetupPhase::NotStarted,
            impkeeper_storage::setup::SETUP_STEPS.to_vec(),
        )),
        None => Err(database.reason().unwrap_or("unreadable")),
    };
    let resume = format!(
        "run `impkeeper setup --db {} --audit-db <audit>`",
        db.display()
    );
    match progress {
        Ok((SetupPhase::NotStarted, missing)) => with_remediation(
            check(
                CHECK_SETUP,
                Severity::Warn,
                "setup.incomplete: first-run setup has not been started",
                json!({"state": "not_started", "missing_steps": missing}),
            ),
            resume,
        ),
        Ok((SetupPhase::Activated, missing)) => check(
            CHECK_SETUP,
            Severity::Ok,
            "first-run setup is activated",
            json!({"state": "activated", "missing_steps": missing}),
        ),
        Ok((SetupPhase::Partial | SetupPhase::AwaitingActivation, missing)) => with_remediation(
            check(
                CHECK_SETUP,
                Severity::Warn,
                "setup.incomplete: first-run setup is not activated",
                json!({"state": "partial", "missing_steps": missing}),
            ),
            resume,
        ),
        Err(reason) => with_remediation(
            check(
                CHECK_SETUP,
                Severity::Fail,
                "first-run setup record is not readable",
                json!({"reason": reason}),
            ),
            database_remediation(reason, db),
        ),
    }
}

/// The recorded detail of a setup step, or the check that replaces the
/// finding when the record cannot be read.
fn recorded_step(
    id: &'static str,
    db: &Path,
    database: &DatabaseAccess,
    step: &str,
) -> Result<Option<Value>, Box<DoctorCheck>> {
    let detail = match database.connection() {
        Some(conn) => read_setup_step_detail(conn, step).map_err(|err| classify_sqlite_error(&err)),
        None => Err(database.reason().unwrap_or("unreadable")),
    };
    detail.map_err(|reason| {
        Box::new(with_remediation(
            check(
                id,
                Severity::Fail,
                "the setup record is not readable",
                json!({"reason": reason}),
            ),
            database_remediation(reason, db),
        ))
    })
}

fn not_recorded(id: &'static str, message: &str) -> DoctorCheck {
    check(
        id,
        Severity::Info,
        message,
        json!({"state": "not_recorded"}),
    )
}

fn record_invalid(id: &'static str, db: &Path) -> DoctorCheck {
    with_remediation(
        check(
            id,
            Severity::Fail,
            "the setup record names no usable path",
            json!({"reason": "record_invalid"}),
        ),
        database_remediation("unreadable", db),
    )
}

fn recorded_path(value: &Value) -> Option<PathBuf> {
    value
        .as_str()
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// A path as it may appear inside a suggested command.
fn command_path(path: &Path) -> String {
    let text = path.display().to_string();
    if text.chars().any(|c| c.is_control() || c == '\'') {
        "<path from the detail>".into()
    } else {
        text
    }
}

type Issues = Vec<(Severity, &'static str)>;

/// Metadata of a file the record names; the file is never opened. A missing or
/// unusable entry is added to `issues` under `missing` or `unusable`.
fn file_metadata(
    path: &Path,
    missing: (Severity, &'static str),
    unusable: (Severity, &'static str),
    issues: &mut Issues,
) -> Option<fs::Metadata> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Some(meta),
        Ok(_) => {
            issues.push(unusable);
            None
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            issues.push(missing);
            None
        }
        Err(_) => {
            issues.push(unusable);
            None
        }
    }
}

fn owned_by_caller(meta: &fs::Metadata) -> bool {
    // SAFETY: geteuid has no preconditions and cannot fail.
    meta.uid() == unsafe { libc::geteuid() }
}

/// The result of a check over one recorded file: the worst issue decides.
fn file_result(
    id: &'static str,
    subject: &str,
    path: &Path,
    issues: Issues,
    meta: Option<&fs::Metadata>,
    remediation: String,
) -> DoctorCheck {
    let severity = issues
        .iter()
        .map(|issue| issue.0)
        .max()
        .unwrap_or(Severity::Ok);
    let labels: Vec<&str> = issues.iter().map(|issue| issue.1).collect();
    let message = if labels.is_empty() {
        format!("{subject} passed the offline check")
    } else {
        format!("{subject}: {}", labels.join(", "))
    };
    let mut detail = json!({
        "state": "recorded",
        "path": path.display().to_string(),
        "issues": labels,
    });
    if let Some(meta) = meta {
        detail["mode"] = json!(format!("{:04o}", meta.mode() & 0o777));
    }
    let result = check(id, severity, message, detail);
    if severity >= Severity::Warn {
        with_remediation(result, remediation)
    } else {
        result
    }
}

/// Vault and passphrase file metadata; neither file is opened or decrypted.
fn check_vault(db: &Path, database: &DatabaseAccess) -> DoctorCheck {
    let detail = match recorded_step(CHECK_VAULT, db, database, "vault") {
        Ok(Some(detail)) => detail,
        Ok(None) => return not_recorded(CHECK_VAULT, "no vault is recorded by setup"),
        Err(result) => return *result,
    };
    let (Some(path), Some(passphrase)) = (
        recorded_path(&detail["file"]),
        recorded_path(&detail["passphrase_file"]),
    ) else {
        return record_invalid(CHECK_VAULT, db);
    };
    let mut issues = Issues::new();
    let meta = file_metadata(
        &path,
        (Severity::Fail, "missing"),
        (Severity::Fail, "not_a_readable_file"),
        &mut issues,
    );
    // The same refusals as `Vault::open`, from metadata alone.
    if let Some(meta) = &meta {
        if meta.mode() & 0o077 != 0 || meta.mode() & 0o400 == 0 {
            issues.push((Severity::Fail, "permissions"));
        }
        if !owned_by_caller(meta) {
            issues.push((Severity::Fail, "owner"));
        }
        if meta.nlink() > 1 {
            issues.push((Severity::Fail, "hard_link"));
        }
        if meta.len() > MAX_VAULT_FILE_BYTES {
            issues.push((Severity::Fail, "size"));
        }
        if open_trusted_parent(&path).is_err() {
            issues.push((Severity::Fail, "parent_untrusted"));
        }
    }
    if let Some(passphrase) = file_metadata(
        &passphrase,
        (Severity::Info, "passphrase_file_absent"),
        (Severity::Warn, "passphrase_file_not_a_readable_file"),
        &mut issues,
    ) {
        // The refusals of the passphrase readers, from metadata alone.
        if passphrase.mode() & 0o077 != 0 || !owned_by_caller(&passphrase) {
            issues.push((Severity::Warn, "passphrase_file_permissions"));
        }
        if passphrase.mode() & 0o400 == 0 {
            issues.push((Severity::Warn, "passphrase_file_not_readable"));
        }
        if passphrase.nlink() != 1 {
            issues.push((Severity::Warn, "passphrase_file_hard_link"));
        }
        if passphrase.len() > (MAX_PASSPHRASE_BYTES + 2) as u64 {
            issues.push((Severity::Warn, "passphrase_file_size"));
        }
    }
    let remediation = format!(
        "restore the vault file from backup, make it and the passphrase file owner-only (`chmod 600 '{}'`, `chmod 600 '{}'`) and remove group/other write access from its directory",
        command_path(&path),
        command_path(&passphrase)
    );
    file_result(
        CHECK_VAULT,
        "vault file",
        &path,
        issues,
        meta.as_ref(),
        remediation,
    )
}

/// Enrollment token file metadata; the token is never read.
fn check_owner_auth(db: &Path, database: &DatabaseAccess) -> DoctorCheck {
    let detail = match recorded_step(CHECK_OWNER_AUTH, db, database, "owner_authentication") {
        Ok(Some(detail)) => detail,
        Ok(None) => {
            return not_recorded(
                CHECK_OWNER_AUTH,
                "no owner authentication is recorded by setup",
            );
        }
        Err(result) => return *result,
    };
    let Some(path) = recorded_path(&detail["file"]) else {
        return record_invalid(CHECK_OWNER_AUTH, db);
    };
    let mut issues = Issues::new();
    let meta = file_metadata(
        &path,
        (Severity::Warn, "missing"),
        (Severity::Fail, "not_a_readable_file"),
        &mut issues,
    );
    if let Some(meta) = &meta {
        if meta.len() < MIN_ENROLLMENT_TOKEN_BYTES as u64
            || meta.len() > MAX_ENROLLMENT_TOKEN_READ_BYTES
        {
            issues.push((Severity::Fail, "size"));
        }
        if meta.mode() & 0o400 == 0 {
            issues.push((Severity::Fail, "not_readable"));
        }
        if meta.mode() & 0o077 != 0 {
            issues.push((Severity::Warn, "permissions"));
        }
        if !owned_by_caller(meta) {
            issues.push((Severity::Warn, "owner"));
        }
        if meta.nlink() > 1 {
            issues.push((Severity::Warn, "hard_link"));
        }
    }
    let shown = command_path(&path);
    let remediation = format!(
        "make the file owner-only (`chmod 600 '{shown}'`); to replace a missing or invalid file, move it away and run `impkeeper enrollment issue --token-file '{shown}'`"
    );
    file_result(
        CHECK_OWNER_AUTH,
        "enrollment token file",
        &path,
        issues,
        meta.as_ref(),
        remediation,
    )
}

/// What the setup record says about the provider route.
enum RecordedRoute {
    NotRecorded,
    Invalid,
    File(PathBuf),
}

fn recorded_route(
    id: &'static str,
    db: &Path,
    database: &DatabaseAccess,
) -> Result<RecordedRoute, Box<DoctorCheck>> {
    let Some(detail) = recorded_step(id, db, database, "projects")? else {
        return Ok(RecordedRoute::NotRecorded);
    };
    if !detail.is_object() {
        return Ok(RecordedRoute::Invalid);
    }
    Ok(match detail.get("provider") {
        None => RecordedRoute::NotRecorded,
        Some(provider) => recorded_path(&provider["route_file"])
            .map_or(RecordedRoute::Invalid, RecordedRoute::File),
    })
}

/// Parses the route file that setup recorded, if it is a regular file.
fn read_route(path: &Path) -> Option<ProviderRouteConfig> {
    parse_provider_route(path, "service").ok()
}

/// The recorded route file and the metadata of the files it names.
fn check_provider_routes(db: &Path, database: &DatabaseAccess) -> DoctorCheck {
    let path = match recorded_route(CHECK_PROVIDER_ROUTES, db, database) {
        Ok(RecordedRoute::File(path)) => path,
        Ok(RecordedRoute::NotRecorded) => {
            return not_recorded(
                CHECK_PROVIDER_ROUTES,
                "no provider route is recorded by setup",
            );
        }
        Ok(RecordedRoute::Invalid) => return record_invalid(CHECK_PROVIDER_ROUTES, db),
        Err(result) => return *result,
    };
    let mut issues = Issues::new();
    let meta = file_metadata(
        &path,
        (Severity::Fail, "missing"),
        (Severity::Fail, "not_a_readable_file"),
        &mut issues,
    );
    if let Some(meta) = &meta {
        if meta.mode() & 0o077 != 0 || !owned_by_caller(meta) {
            issues.push((Severity::Warn, "permissions"));
        }
        match read_route(&path) {
            None => issues.push((Severity::Fail, "route_invalid")),
            Some(config) => {
                // Stands in for the opening test of `load_provider_route`.
                let readable = |file: &Path| {
                    fs::symlink_metadata(file)
                        .is_ok_and(|meta| meta.is_file() && meta.mode() & 0o400 != 0)
                };
                for field in missing_route_references(&config, readable) {
                    issues.push((Severity::Fail, field));
                }
                if validate_provider_route_paths(&config, db, "service").is_err() {
                    issues.push((Severity::Fail, "paths_not_distinct"));
                }
            }
        }
    }
    let remediation = format!(
        "restore the provider route file and the files it names (the issues list the fields), keep it owner-only (`chmod 600 '{}'`); `impkeeper setup` never replaces a route file",
        command_path(&path)
    );
    file_result(
        CHECK_PROVIDER_ROUTES,
        "provider route",
        &path,
        issues,
        meta.as_ref(),
        remediation,
    )
}

/// Operator consent for every model of the recorded route, read from the
/// capability registry without migrating it.
fn check_provider_consent(db: &Path, database: &DatabaseAccess) -> DoctorCheck {
    let path = match recorded_route(CHECK_PROVIDER_CONSENT, db, database) {
        Ok(RecordedRoute::File(path)) => path,
        Ok(RecordedRoute::NotRecorded) => {
            return not_recorded(
                CHECK_PROVIDER_CONSENT,
                "no provider route is recorded by setup",
            );
        }
        Ok(RecordedRoute::Invalid) => return record_invalid(CHECK_PROVIDER_CONSENT, db),
        Err(result) => return *result,
    };
    let Some(config) = read_route(&path) else {
        return with_remediation(
            check(
                CHECK_PROVIDER_CONSENT,
                Severity::Fail,
                "consent cannot be checked without a valid provider route",
                json!({"reason": "route_unreadable"}),
            ),
            "repair the provider route reported by `doctor.provider_routes`",
        );
    };
    let registry_path = command_path(&config.capability_db);
    let records = CapabilityRegistry::open_read_only(&config.capability_db, Arc::new(SystemClock))
        .and_then(|registry| registry.consent_overview());
    let records = match records {
        Ok(records) => records,
        Err(RegistryError::Migration(message)) if message == "registry schema is not current" => {
            // Not `impkeeper migrate`: it switches the file to WAL, which the
            // read-only registry opener refuses.
            return with_remediation(
                check(
                    CHECK_PROVIDER_CONSENT,
                    Severity::Warn,
                    "the capability registry schema is not current",
                    json!({"reason": "registry_schema"}),
                ),
                format!(
                    "start `impkeeper serve` or `impkeeper run` with `--provider-route '{}'`, which updates an older registry and keeps its journal mode; a schema newer than this binary needs a newer binary",
                    command_path(&path)
                ),
            );
        }
        Err(_) => {
            return with_remediation(
                check(
                    CHECK_PROVIDER_CONSENT,
                    Severity::Fail,
                    "the capability registry is not readable",
                    json!({"reason": "registry_unreadable"}),
                ),
                "restore the capability registry named by the provider route from backup",
            );
        }
    };
    let failover = config.failover.iter().flat_map(|failover| &failover.routes);
    let models: Vec<(&str, &str, &str)> = std::iter::once((
        config.account_id.as_str(),
        config.model.as_str(),
        config.model_version.as_str(),
    ))
    .chain(failover.map(|route| {
        (
            route.account_id.as_str(),
            route.model.as_str(),
            route.model_version.as_str(),
        )
    }))
    .collect();
    let consented = models
        .iter()
        .filter(|(account, model, version)| {
            records.iter().any(|record| {
                record.provider == ProviderKind::OpenAiCompatible
                    && record.account_id == *account
                    && record.model_id == *model
                    && record.model_version == *version
                    && record.catalogued
                    && record.consent == Some(ConsentDecision::Enabled)
            })
        })
        .count();
    let detail = json!({
        "state": "recorded",
        "models": models.len(),
        "consented": consented,
    });
    if consented == models.len() {
        return check(
            CHECK_PROVIDER_CONSENT,
            Severity::Ok,
            "operator consent is recorded for every route model",
            detail,
        );
    }
    with_remediation(
        check(
            CHECK_PROVIDER_CONSENT,
            Severity::Warn,
            format!(
                "operator consent is missing for {} of {} route model(s)",
                models.len() - consented,
                models.len()
            ),
            detail,
        ),
        format!(
            "review with `impkeeper provider-consent list --capability-db '{registry_path}'`; consent is an operator decision (`impkeeper provider-consent grant`)"
        ),
    )
}

/// The durable global stop state.
fn check_emergency_stop(db: &Path, database: &DatabaseAccess) -> DoctorCheck {
    let state = match database.connection() {
        Some(conn) => read_emergency_stop_state(conn)
            .and_then(|state| {
                let expected = state.is_none()
                    && table_exists(conn, "schema_migrations")?
                    && schema_migration_versions(conn)?.contains(&EMERGENCY_STOP_MIGRATION);
                Ok((state, expected))
            })
            .map_err(|_| "unreadable"),
        None => Err(database.reason().unwrap_or("unreadable")),
    };
    match state {
        Ok((Some(state), _)) if state.active => with_remediation(
            check(
                CHECK_EMERGENCY_STOP,
                Severity::Warn,
                "the emergency stop is active",
                json!({"state": "active", "stop_epoch": state.stop_epoch}),
            ),
            "review the stop report in the live view of the local service; only the owner releases the stop, and only when it is safe",
        ),
        Ok((Some(state), _)) => check(
            CHECK_EMERGENCY_STOP,
            Severity::Ok,
            "the emergency stop is not active",
            json!({"state": "released", "stop_epoch": state.stop_epoch}),
        ),
        Ok((None, false)) => with_remediation(
            check(
                CHECK_EMERGENCY_STOP,
                Severity::Warn,
                "the database predates the emergency stop",
                json!({"state": "unavailable"}),
            ),
            format!("run `impkeeper migrate --db '{}'`", command_path(db)),
        ),
        Ok((None, true)) => with_remediation(
            check(
                CHECK_EMERGENCY_STOP,
                Severity::Fail,
                "emergency-stop tables are missing",
                json!({"reason": "table_missing"}),
            ),
            database_remediation("unreadable", db),
        ),
        Err(reason) => with_remediation(
            check(
                CHECK_EMERGENCY_STOP,
                Severity::Fail,
                "the emergency stop state is not readable",
                json!({"reason": reason}),
            ),
            database_remediation(reason, db),
        ),
    }
}

fn latest_schema_version(conn: &Connection) -> Result<i64, rusqlite::Error> {
    if !table_exists(conn, "schema_migrations")? {
        return Ok(0);
    }
    Ok(schema_migration_versions(conn)?
        .into_iter()
        .max()
        .unwrap_or(0))
}

/// Stored extension installs, cache renditions and lockfile revisions
/// (`doctor.extension_integrity`, doctor contract v1 check 14).
fn check_extension_integrity(db: &Path, database: &DatabaseAccess) -> DoctorCheck {
    let conn = match database.connection() {
        Some(conn) => conn,
        None => {
            let reason = database.reason().unwrap_or("unreadable");
            return with_remediation(
                check(
                    CHECK_EXTENSION_INTEGRITY,
                    Severity::Fail,
                    "extension records are not readable",
                    json!({"reason": reason}),
                ),
                database_remediation(reason, db),
            );
        }
    };
    let latest = match latest_schema_version(conn) {
        Ok(latest) => latest,
        Err(_) => {
            return with_remediation(
                check(
                    CHECK_EXTENSION_INTEGRITY,
                    Severity::Fail,
                    "the extension schema state could not be inspected",
                    json!({"reason": "unreadable"}),
                ),
                database_remediation("unreadable", db),
            );
        }
    };
    if latest < EXTENSION_REGISTRY_MIGRATION {
        return check(
            CHECK_EXTENSION_INTEGRITY,
            Severity::Info,
            "the database predates the extension registry",
            json!({"state": "not_recorded"}),
        );
    }
    let mut required = vec!["extension_installs", "extension_files"];
    if latest >= EXTENSION_LOCKFILE_MIGRATION {
        required.extend([
            "extension_cache_entries",
            "extension_cache_files",
            "extension_lock_revisions",
        ]);
    }
    let mut missing = Vec::new();
    for table in required {
        match table_exists(conn, table) {
            Ok(true) => {}
            Ok(false) => missing.push(table),
            Err(_) => {
                return with_remediation(
                    check(
                        CHECK_EXTENSION_INTEGRITY,
                        Severity::Fail,
                        "extension tables could not be inspected",
                        json!({"reason": "unreadable"}),
                    ),
                    database_remediation("unreadable", db),
                );
            }
        }
    }
    if !missing.is_empty() {
        return with_remediation(
            check(
                CHECK_EXTENSION_INTEGRITY,
                Severity::Fail,
                "extension tables are missing",
                json!({"reason": "table_missing", "missing_tables": missing}),
            ),
            RESTORE_INSTALLATION,
        );
    }
    // A database recorded at schema 26 has the extension registry but not the
    // migration-27 cache and lockfile tables; verify installs only there.
    let lock_and_cache = latest >= EXTENSION_LOCKFILE_MIGRATION;
    let verification = match impkeeper_storage::extensions::verify_extension_records_read_only(
        conn,
        lock_and_cache,
    ) {
        Ok(verification) => verification,
        Err(_) => {
            return with_remediation(
                check(
                    CHECK_EXTENSION_INTEGRITY,
                    Severity::Fail,
                    "extension records could not be verified",
                    json!({"reason": "unreadable"}),
                ),
                database_remediation("unreadable", db),
            );
        }
    };
    let detail = json!({
        "installs": verification.installs,
        "cache_entries": verification.cache_entries,
        "lock_revisions": verification.lock_revisions,
        "issue_count": verification.issue_count,
        "issues": verification.issues,
        "subjects": verification.subjects,
    });
    if verification.issue_count == 0 {
        return check(
            CHECK_EXTENSION_INTEGRITY,
            Severity::Ok,
            format!(
                "extension records match their stored digests (package `integrity_digest` is not recomputed; {} install(s), {} cached package(s), {} lock revision(s))",
                verification.installs, verification.cache_entries, verification.lock_revisions
            ),
            detail,
        );
    }
    with_remediation(
        check(
            CHECK_EXTENSION_INTEGRITY,
            Severity::Fail,
            format!(
                "{} extension record issue(s) found",
                verification.issue_count
            ),
            detail,
        ),
        "restore the installation database from backup; stored extension records must match their digests (`extension_integrity_mismatch` refuses a tampered package)",
    )
}

/// The FTS5 `events_fts` index and the read-only knowledge schema state
/// (`doctor.fts5`, doctor contract v1 check 15).
fn check_fts5(db: &Path, database: &DatabaseAccess) -> DoctorCheck {
    let conn = match database.connection() {
        Some(conn) => conn,
        None => {
            let reason = database.reason().unwrap_or("unreadable");
            return with_remediation(
                check(
                    CHECK_FTS5,
                    Severity::Fail,
                    "the FTS5 index is not readable",
                    json!({"reason": reason}),
                ),
                database_remediation(reason, db),
            );
        }
    };
    let restore = "restore the installation database from backup and verify it with `impkeeper audit-verify --db <path>`; no index rebuild exists";
    let read_failure = |message: &str| {
        with_remediation(
            check(
                CHECK_FTS5,
                Severity::Fail,
                message,
                json!({"reason": "unreadable"}),
            ),
            database_remediation("unreadable", db),
        )
    };
    let latest = match latest_schema_version(conn) {
        Ok(latest) => latest,
        Err(_) => return read_failure("the FTS5 index state could not be inspected"),
    };
    let definition: Option<String> = match conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'events_fts'",
            [],
            |row| row.get(0),
        )
        .optional()
    {
        Ok(definition) => definition,
        Err(_) => return read_failure("the FTS5 index state could not be inspected"),
    };
    let Some(definition) = definition else {
        // On a migrated database `impkeeper migrate --db <path>` skips every
        // version already recorded in `schema_migrations`, so it cannot
        // recreate `events_fts`; only an unmigrated database (migration 1 not
        // recorded) is repaired by migrating.
        let recorded = match migration_recorded(conn, EVENTS_FTS_MIGRATION) {
            Ok(recorded) => recorded,
            Err(_) => return read_failure("the FTS5 index state could not be inspected"),
        };
        let remediation = if recorded {
            restore.to_string()
        } else {
            format!(
                "{RESTORE_INSTALLATION} or, for a database that was never migrated, run `impkeeper migrate --db '{}'`",
                command_path(db)
            )
        };
        return with_remediation(
            check(
                CHECK_FTS5,
                Severity::Fail,
                "the events_fts full-text index is missing",
                json!({"reason": "table_missing"}),
            ),
            remediation,
        );
    };
    if !definition.to_ascii_lowercase().contains("using fts5") {
        return with_remediation(
            check(
                CHECK_FTS5,
                Severity::Fail,
                "the events_fts index is not an FTS5 virtual table",
                json!({"reason": "not_fts5"}),
            ),
            restore,
        );
    }
    let mut missing_shadow = Vec::new();
    for table in FTS5_SHADOW_TABLES {
        match table_exists(conn, table) {
            Ok(true) => {}
            Ok(false) => missing_shadow.push(table),
            Err(_) => return read_failure("the FTS5 index state could not be inspected"),
        }
    }
    if !missing_shadow.is_empty() {
        return with_remediation(
            check(
                CHECK_FTS5,
                Severity::Fail,
                "the events_fts index is incomplete",
                json!({"reason": "shadow_tables_missing", "missing_tables": missing_shadow}),
            ),
            restore,
        );
    }
    // `events_fts.rowid` is `events.seq` (`crates/impkeeper-storage/src/db.rs`),
    // so the index is compared by rowid, not by row count.
    let counts = conn.query_row(
        "SELECT (SELECT COUNT(*) FROM events),
                (SELECT COUNT(*) FROM events_fts),
                (SELECT COUNT(*) FROM events e
                  WHERE NOT EXISTS (SELECT 1 FROM events_fts f WHERE f.rowid = e.seq)),
                (SELECT COUNT(*) FROM events_fts f
                  WHERE NOT EXISTS (SELECT 1 FROM events e WHERE e.seq = f.rowid))",
        [],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ))
        },
    );
    let (events, indexed, missing_index_rows, extra_index_rows) = match counts {
        Ok(counts) => counts,
        Err(_) => return read_failure("the FTS5 event index could not be counted"),
    };
    if missing_index_rows != 0 || extra_index_rows != 0 {
        return with_remediation(
            check(
                CHECK_FTS5,
                Severity::Fail,
                format!(
                    "the events_fts index rowids do not match the {events} event(s) ({missing_index_rows} unindexed event(s), {extra_index_rows} extra index row(s))"
                ),
                json!({
                    "reason": "row_mismatch",
                    "events": events,
                    "indexed_events": indexed,
                    "missing_index_rows": missing_index_rows,
                    "extra_index_rows": extra_index_rows,
                }),
            ),
            restore,
        );
    }
    let knowledge_schema = if latest < KNOWLEDGE_SCHEMA_MIGRATION {
        "not_current"
    } else {
        match impkeeper_storage::knowledge::schema_state_read_only(conn) {
            Ok(true) => "exact",
            Ok(false) => {
                // Migrations 21-25 create all 13 knowledge tables
                // unconditionally, so none present at schema 50 or later means
                // the tables were dropped; the runtime schema guard refuses
                // that state with `knowledge_schema`.
                return with_remediation(
                    check(
                        CHECK_FTS5,
                        Severity::Fail,
                        "the knowledge schema tables are absent",
                        json!({
                            "reason": "knowledge_schema",
                            "events": events,
                            "indexed_events": indexed,
                        }),
                    ),
                    "restore the installation database from backup; the knowledge schema guard refuses a database whose knowledge tables are absent (`knowledge_schema`)",
                );
            }
            Err(_) => {
                return with_remediation(
                    check(
                        CHECK_FTS5,
                        Severity::Fail,
                        "the knowledge schema is partial or drifted",
                        json!({
                            "reason": "knowledge_schema",
                            "events": events,
                            "indexed_events": indexed,
                        }),
                    ),
                    "restore the installation database from backup; the knowledge schema guard refuses a partial or drifted schema (`knowledge_schema`)",
                );
            }
        }
    };
    check(
        CHECK_FTS5,
        Severity::Ok,
        format!("the events_fts index rowids match all {events} event(s)"),
        json!({
            "events": events,
            "indexed_events": indexed,
            "knowledge_schema": knowledge_schema,
        }),
    )
}

/// Stored extension worker-run and MCP server records
/// (`doctor.workers_mcp`, doctor contract v1 check 16).
fn check_workers_mcp(db: &Path, database: &DatabaseAccess) -> DoctorCheck {
    let conn = match database.connection() {
        Some(conn) => conn,
        None => {
            let reason = database.reason().unwrap_or("unreadable");
            return with_remediation(
                check(
                    CHECK_WORKERS_MCP,
                    Severity::Fail,
                    "extension worker and MCP records are not readable",
                    json!({"reason": reason}),
                ),
                database_remediation(reason, db),
            );
        }
    };
    let latest = match latest_schema_version(conn) {
        Ok(latest) => latest,
        Err(_) => {
            return with_remediation(
                check(
                    CHECK_WORKERS_MCP,
                    Severity::Fail,
                    "the extension worker and MCP schema state could not be inspected",
                    json!({"reason": "unreadable"}),
                ),
                database_remediation("unreadable", db),
            );
        }
    };
    if latest < EXTENSION_WORKERS_MIGRATION {
        return check(
            CHECK_WORKERS_MCP,
            Severity::Info,
            "the database predates extension worker and MCP records",
            json!({"state": "not_recorded"}),
        );
    }
    let mut missing = Vec::new();
    for table in [
        "extension_worker_runs",
        "extension_mcp_servers",
        "extension_mcp_health_checks",
        "extension_mcp_calls",
    ] {
        match table_exists(conn, table) {
            Ok(true) => {}
            Ok(false) => missing.push(table),
            Err(_) => {
                return with_remediation(
                    check(
                        CHECK_WORKERS_MCP,
                        Severity::Fail,
                        "extension worker and MCP tables could not be inspected",
                        json!({"reason": "unreadable"}),
                    ),
                    database_remediation("unreadable", db),
                );
            }
        }
    }
    if !missing.is_empty() {
        return with_remediation(
            check(
                CHECK_WORKERS_MCP,
                Severity::Fail,
                "extension worker and MCP tables are missing",
                json!({"reason": "table_missing", "missing_tables": missing}),
            ),
            RESTORE_INSTALLATION,
        );
    }
    let verification =
        match impkeeper_storage::extensions::verify_extension_workers_mcp_read_only(conn) {
            Ok(verification) => verification,
            Err(_) => {
                return with_remediation(
                    check(
                        CHECK_WORKERS_MCP,
                        Severity::Fail,
                        "extension worker and MCP records could not be verified",
                        json!({"reason": "unreadable"}),
                    ),
                    database_remediation("unreadable", db),
                );
            }
        };
    let detail = json!({
        "worker_runs": verification.worker_runs,
        "mcp_servers": verification.mcp_servers,
        "registered_servers": verification.registered_servers,
        "issue_count": verification.issue_count,
        "issues": verification.issues,
        "subjects": verification.subjects,
    });
    if verification.issue_count == 0 {
        return check(
            CHECK_WORKERS_MCP,
            Severity::Ok,
            format!(
                "extension worker and MCP records are consistent ({} worker run(s), {} registered MCP server(s))",
                verification.worker_runs, verification.registered_servers
            ),
            detail,
        );
    }
    with_remediation(
        check(
            CHECK_WORKERS_MCP,
            Severity::Fail,
            format!(
                "{} extension worker or MCP record issue(s) found",
                verification.issue_count
            ),
            detail,
        ),
        "restore the installation database from backup; worker and MCP records must match the installed manifest and file inventory (the runtime refuses mismatches with `extension_worker_*` and `extension_mcp_*` labels)",
    )
}

/// Local asset request paths referenced by `index.html` (`src`/`href`
/// attributes); external, data and fragment references are ignored. The scan
/// is a text heuristic, not an HTML parser: an attribute match counts only at
/// an attribute boundary (start of the text, whitespace or `<`), so names that
/// merely end in the searched name (`data-href`, `xlink:href`) are ignored;
/// text inside inline scripts or comments is not told apart from markup.
fn index_asset_references(index: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(index);
    let bytes = text.as_bytes();
    let mut references = Vec::new();
    for (attribute, quote) in [
        ("src=\"", '"'),
        ("href=\"", '"'),
        ("src='", '\''),
        ("href='", '\''),
    ] {
        let mut offset = 0usize;
        while let Some(relative) = text[offset..].find(attribute) {
            let start = offset + relative;
            let boundary =
                start == 0 || matches!(bytes[start - 1], b' ' | b'\t' | b'\n' | b'\r' | b'<');
            let value_start = start + attribute.len();
            let Some(end_offset) = text[value_start..].find(quote) else {
                break;
            };
            if boundary
                && let Some(path) = local_asset_path(&text[value_start..value_start + end_offset])
            {
                references.push(path);
            }
            offset = value_start + end_offset + 1;
        }
    }
    references.sort();
    references.dedup();
    references
}

fn local_asset_path(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty()
        || value.starts_with('#')
        || value.starts_with("data:")
        || value.starts_with("http://")
        || value.starts_with("https://")
        || value.starts_with("//")
        || value.starts_with("mailto:")
        || value.starts_with("javascript:")
    {
        return None;
    }
    let without_suffix = value.split(['#', '?']).next().unwrap_or(value);
    let cleaned = without_suffix
        .strip_prefix("./")
        .or_else(|| without_suffix.strip_prefix('/'))
        .unwrap_or(without_suffix);
    if cleaned.is_empty() {
        return None;
    }
    Some(format!("/{cleaned}"))
}

/// Served web UI bundle validity and the assets referenced by its index page
/// (`doctor.asset_compatibility`, doctor contract v1 check 17). No bundle
/// contract version exists, so no version compatibility is claimed.
fn check_asset_compatibility(ui_dir: Option<&Path>) -> DoctorCheck {
    let Some(dir) = ui_dir else {
        return check(
            CHECK_ASSET_COMPATIBILITY,
            Severity::Info,
            "no web UI bundle directory given; asset compatibility check skipped",
            json!({"ui_dir": Value::Null, "assets_checked": 0}),
        );
    };
    let shown = dir.display().to_string();
    let rebuild = "rebuild the web UI bundle (`cd ui && npm run build`) and pass its directory with `--ui-dir` and `impkeeper serve --api-ui-dir`";
    if !dir.is_dir() {
        return with_remediation(
            check(
                CHECK_ASSET_COMPATIBILITY,
                Severity::Fail,
                "the web UI bundle directory is unavailable",
                json!({"reason": "ui_dir_missing", "ui_dir": shown}),
            ),
            rebuild,
        );
    }
    let bundle = match WebUiBundle::load(dir) {
        Ok(bundle) => bundle,
        Err(_) => {
            return with_remediation(
                check(
                    CHECK_ASSET_COMPATIBILITY,
                    Severity::Fail,
                    "the web UI bundle would be refused by `impkeeper serve --api-ui-dir`",
                    json!({"reason": "bundle_invalid", "ui_dir": shown}),
                ),
                format!(
                    "{rebuild}; the bundle must be a real directory of regular files with allowed names, no symlinks and an index.html"
                ),
            );
        }
    };
    let Some(index) = bundle.index_html() else {
        return with_remediation(
            check(
                CHECK_ASSET_COMPATIBILITY,
                Severity::Fail,
                "the web UI bundle has no index page",
                json!({"reason": "bundle_invalid", "ui_dir": shown}),
            ),
            rebuild,
        );
    };
    let references = index_asset_references(index);
    let checked = references.len();
    let missing: Vec<String> = references
        .into_iter()
        .filter(|path| !bundle.has_asset(path))
        .collect();
    if !missing.is_empty() {
        let shown_missing: Vec<String> = missing
            .iter()
            .take(MAX_ASSET_MISSING_PATHS)
            .cloned()
            .collect();
        return with_remediation(
            check(
                CHECK_ASSET_COMPATIBILITY,
                Severity::Fail,
                format!(
                    "the web UI bundle is missing {} asset(s) referenced by index.html",
                    missing.len()
                ),
                json!({
                    "reason": "asset_missing",
                    "ui_dir": shown,
                    "assets_checked": checked,
                    "missing": shown_missing,
                }),
            ),
            "rebuild the web UI bundle (`cd ui && npm run build`) so index.html and its assets match, then pass the rebuilt directory with `--ui-dir`",
        );
    }
    check(
        CHECK_ASSET_COMPATIBILITY,
        Severity::Ok,
        format!(
            "web UI bundle loads under the serve rules and {checked} referenced asset(s) are present"
        ),
        json!({"ui_dir": shown, "assets_checked": checked}),
    )
}

fn build_report(args: &DoctorArgs, checks: Vec<DoctorCheck>) -> DoctorReport {
    let mut summary = DoctorSummary {
        ok: 0,
        info: 0,
        warn: 0,
        fail: 0,
    };
    for entry in &checks {
        match entry.severity {
            Severity::Ok => summary.ok += 1,
            Severity::Info => summary.info += 1,
            Severity::Warn => summary.warn += 1,
            Severity::Fail => summary.fail += 1,
        }
    }
    let passed = summary.fail == 0 && (!args.strict || summary.warn == 0);
    DoctorReport {
        contract_version: DOCTOR_CONTRACT_VERSION,
        strict: args.strict,
        passed,
        summary,
        checks,
    }
}

fn render_human(report: &DoctorReport) -> String {
    let mut lines = vec![format!(
        "impkeeper doctor (contract v{})",
        report.contract_version
    )];
    for entry in &report.checks {
        lines.push(format!(
            "{} {} {}",
            entry.severity.as_str(),
            entry.id,
            entry.message
        ));
        if let Some(remediation) = &entry.remediation {
            lines.push(format!("     remediation: {remediation}"));
        }
    }
    lines.push(format!(
        "summary: ok={} info={} warn={} fail={} strict={} {}",
        report.summary.ok,
        report.summary.info,
        report.summary.warn,
        report.summary.fail,
        report.strict,
        if report.passed { "passed" } else { "failed" }
    ));
    lines.join("\n")
}

fn default_data_dir(db: &Path) -> PathBuf {
    db.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The full report for `args`, read-only.
fn run_checks(args: &DoctorArgs) -> DoctorReport {
    let data_dir = args
        .data_dir
        .clone()
        .unwrap_or_else(|| default_data_dir(&args.db));
    let database = open_read_only_database(&args.db, &data_dir);
    let mut checks = vec![check_binary_version(), check_data_directory(&data_dir)];
    checks.push(check_schema_migrations(&args.db, &database));
    checks.push(check_sqlite_integrity(&args.db, &database));
    checks.push(check_audit_chain(&args.db, &database));
    let setup = check_setup(&args.db, &database);
    let installation = [
        check_vault(&args.db, &database),
        check_owner_auth(&args.db, &database),
        check_provider_routes(&args.db, &database),
        check_provider_consent(&args.db, &database),
        check_emergency_stop(&args.db, &database),
        check_extension_integrity(&args.db, &database),
        check_fts5(&args.db, &database),
        check_workers_mcp(&args.db, &database),
    ];
    // Release a pending-WAL snapshot before the canary scan walks the data
    // directory, and keep the documented check order.
    drop(database);
    checks.push(check_live_call_guard());
    checks.push(check_canary_scan(&data_dir, &args.canary));
    checks.push(setup);
    checks.extend(installation);
    checks.push(check_asset_compatibility(args.ui_dir.as_deref()));
    build_report(args, checks)
}

/// The default run that ends `impkeeper setup` (Q299): no canaries, not strict.
pub fn closing_report(db: &Path) -> DoctorReport {
    run_checks(&DoctorArgs {
        db: db.to_path_buf(),
        data_dir: None,
        ui_dir: None,
        json: true,
        strict: false,
        canary: Vec::new(),
    })
}

pub fn doctor_command(args: &DoctorArgs) -> ExitCode {
    let report = run_checks(args);
    if args.json {
        match serde_json::to_string(&report) {
            Ok(line) => println!("{line}"),
            Err(_) => {
                eprintln!("error: doctor report serialization failed");
                return ExitCode::from(1);
            }
        }
    } else {
        println!("{}", render_human(&report));
    }
    if report.passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_database_snapshot_directory_is_owner_only() {
        let data = tempfile::tempdir().expect("data directory");
        let db = data.path().join("state.sqlite");
        let writer = Connection::open(&db).expect("database");
        writer
            .execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE t (x);")
            .expect("pending WAL");
        // SAFETY: umask only swaps the process file mode mask.
        let previous = unsafe { libc::umask(0o022) };
        let access = open_read_only_database(&db, data.path());
        // SAFETY: as above, restoring the previous mask.
        unsafe { libc::umask(previous) };
        let DatabaseAccess::Open(ReadOnlyConnection {
            _snapshot: Some(snapshot),
            ..
        }) = access
        else {
            panic!("expected a snapshot of the pending WAL");
        };
        let mode = fs::metadata(snapshot.path())
            .expect("snapshot directory")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
