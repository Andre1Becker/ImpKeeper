//! WP10 fixture-backed per-project telemetry retention policy command
//! (`synapbench retention-policy`, telemetry contract 3). Explicit operator
//! actions only: `--set`, `--clear` or `--show`; it never creates or migrates a
//! database, never deletes events and never runs on a schedule or in the
//! background. Policy set/clear append one metadata-only `policy_change` audit
//! row before the policy mutation and verify the audit hash chain.

use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{ArgGroup, Args};
use serde_json::{Value, json};
use synapbench_core::TELEMETRY_CONTRACT_VERSION;
use synapbench_core::clock::{Clock, SystemClock};
use synapbench_core::telemetry::{
    MAX_TELEMETRY_CORRELATION_CHARS, MAX_TELEMETRY_RETENTION_AGE_SECONDS, TelemetryRetentionPolicy,
    valid_telemetry_token,
};
use synapbench_security::audit::{AuditAction, AuditInput, AuditLog};
use synapbench_storage::{Database, StorageError};

pub const EXIT_FAILURE: u8 = 1;

#[derive(Debug, Args)]
#[command(group(
    ArgGroup::new("policy_action")
        .required(true)
        .multiple(false)
        .args(["set", "clear", "show"])
))]
pub struct RetentionPolicyArgs {
    /// Existing SQLite database (read-only for `--show`; written only by `--set`/`--clear`).
    #[arg(long)]
    pub db: PathBuf,
    /// Project that owns the retention policy.
    #[arg(long)]
    pub project: String,
    /// Set the project retention policy to this maximum event age in seconds (1..=315_360_000).
    #[arg(long, allow_hyphen_values = true)]
    pub set: Option<i64>,
    /// Clear the stored project retention policy.
    #[arg(long)]
    pub clear: bool,
    /// Show the stored project retention policy (read-only).
    #[arg(long)]
    pub show: bool,
    /// Print the compact versioned JSON record instead of human text.
    #[arg(long)]
    pub json: bool,
}

enum PolicyAction {
    Set(u64),
    Clear,
    Show,
}

fn fail(label: &str) -> ExitCode {
    eprintln!("error: {label}");
    ExitCode::from(EXIT_FAILURE)
}

/// Maps a storage error to its fixed telemetry failure label.
pub(crate) fn storage_label(error: &StorageError) -> &'static str {
    match error {
        StorageError::Quota(label) => label,
        StorageError::TaskNotFound { .. } => "task_not_found",
        StorageError::ProjectMismatch { .. } => "project_mismatch",
        StorageError::Sqlite(sqlite) => {
            if matches!(
                sqlite.sqlite_error_code(),
                Some(rusqlite::ErrorCode::NotADatabase)
            ) {
                "telemetry_database"
            } else {
                "telemetry_payload"
            }
        }
        _ => "telemetry_payload",
    }
}

/// Appends one metadata-only audit row to an existing database's append-only
/// `audit_log` chain and verifies the chain. Any open, append or verification
/// failure returns `Err(())`, which the CLI maps to `telemetry_audit`; the
/// caller performs the policy mutation or event deletion only after `Ok(())`.
pub(crate) fn append_audit_row(db_path: &Path, input: AuditInput) -> Result<(), ()> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let audit = AuditLog::open_existing(db_path, clock).map_err(|_| ())?;
    audit.append(input).map_err(|_| ())?;
    audit.verify_chain().map_err(|_| ())?;
    Ok(())
}

fn policy_payload(project_id: &str, policy: Option<&TelemetryRetentionPolicy>) -> Value {
    let policy_value = match policy {
        Some(policy) => json!({
            "max_event_age_seconds": policy.max_event_age_seconds,
            "policy_version": policy.policy_version,
            "updated_at": policy.updated_at,
        }),
        None => Value::Null,
    };
    json!({
        "contract_version": TELEMETRY_CONTRACT_VERSION,
        "project_id": project_id,
        "policy": policy_value,
    })
}

fn render_policy(project_id: &str, policy: Option<&TelemetryRetentionPolicy>) -> String {
    let mut out = String::new();
    out.push_str("synapbench retention policy (telemetry contract ");
    out.push_str(&TELEMETRY_CONTRACT_VERSION.to_string());
    out.push_str(")\n");
    out.push_str(&format!("project: {project_id}\n"));
    match policy {
        Some(policy) => {
            out.push_str(&format!(
                "max_event_age_seconds: {}\n",
                policy.max_event_age_seconds
            ));
            out.push_str(&format!("policy_version: {}\n", policy.policy_version));
            out.push_str(&format!("updated_at: {}\n", policy.updated_at));
        }
        None => out.push_str("policy: none\n"),
    }
    out
}

pub fn retention_policy_command(args: &RetentionPolicyArgs) -> ExitCode {
    // Read order: identity, --set bounds, database, schema, stored policy,
    // audit append (set/clear only), mutation, output. `--set` and `--clear`
    // run the file, schema and stored-policy checks on a read-only connection
    // and open the existing database read-write only after those checks pass,
    // so a refused call or a clear-when-absent leaves the file untouched.
    if !valid_telemetry_token(&args.project, MAX_TELEMETRY_CORRELATION_CHARS) {
        return fail("telemetry_identity");
    }
    let action = match (args.set, args.clear, args.show) {
        (Some(age), false, false) => {
            if age < 1 || age > MAX_TELEMETRY_RETENTION_AGE_SECONDS as i64 {
                return fail("telemetry_limit");
            }
            PolicyAction::Set(age as u64)
        }
        (None, true, false) => PolicyAction::Clear,
        (None, false, true) => PolicyAction::Show,
        _ => return fail("telemetry_identity"),
    };
    if !args.db.is_file() {
        return fail("telemetry_database");
    }
    let stored = {
        let read_only = match Database::open_read_only(&args.db) {
            Ok(db) => db,
            Err(_) => return fail("telemetry_database"),
        };
        if let Err(error) = read_only.require_telemetry_schema() {
            return fail(storage_label(&error));
        }
        match read_only.telemetry_retention_policy(&args.project) {
            Ok(policy) => policy,
            Err(error) => return fail(storage_label(&error)),
        }
    };
    let resulting = match action {
        PolicyAction::Show => stored,
        PolicyAction::Set(age) => {
            let next_version = match &stored {
                Some(policy) => match policy.policy_version.checked_add(1) {
                    Some(version) => version,
                    None => return fail("telemetry_policy"),
                },
                None => 1,
            };
            let mut db = match Database::open(&args.db) {
                Ok(db) => db,
                Err(_) => return fail("telemetry_database"),
            };
            if let Err(error) = db.require_telemetry_schema() {
                return fail(storage_label(&error));
            }
            let audit = AuditInput {
                project_id: Some(args.project.clone()),
                actor: "operator".to_string(),
                action: AuditAction::PolicyChange,
                target: "telemetry_retention_policy".to_string(),
                outcome: "set".to_string(),
                detail: json!({
                    "max_event_age_seconds": age,
                    "policy_version": next_version,
                }),
            };
            if append_audit_row(&args.db, audit).is_err() {
                return fail("telemetry_audit");
            }
            let now = SystemClock.now_unix_seconds();
            match db.set_telemetry_retention_policy(&args.project, age, now) {
                Ok(policy) => Some(policy),
                Err(error) => return fail(storage_label(&error)),
            }
        }
        PolicyAction::Clear => match stored {
            Some(policy) => {
                let mut db = match Database::open(&args.db) {
                    Ok(db) => db,
                    Err(_) => return fail("telemetry_database"),
                };
                if let Err(error) = db.require_telemetry_schema() {
                    return fail(storage_label(&error));
                }
                let audit = AuditInput {
                    project_id: Some(args.project.clone()),
                    actor: "operator".to_string(),
                    action: AuditAction::PolicyChange,
                    target: "telemetry_retention_policy".to_string(),
                    outcome: "cleared".to_string(),
                    detail: json!({ "policy_version": policy.policy_version }),
                };
                if append_audit_row(&args.db, audit).is_err() {
                    return fail("telemetry_audit");
                }
                match db.clear_telemetry_retention_policy(&args.project) {
                    Ok(_) => None,
                    Err(error) => return fail(storage_label(&error)),
                }
            }
            None => None,
        },
    };
    if args.json {
        match serde_json::to_string(&policy_payload(&args.project, resulting.as_ref())) {
            Ok(text) => println!("{text}"),
            Err(_) => return fail("telemetry_payload"),
        }
    } else {
        print!("{}", render_policy(&args.project, resulting.as_ref()));
    }
    ExitCode::SUCCESS
}
