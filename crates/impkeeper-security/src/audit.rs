use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::Redactor;
use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use thiserror::Error;

pub const AUDIT_SCHEMA_VERSION: u32 = 1;
pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Debug, Error)]
pub enum AuditError {
    #[error("audit storage error: {0}")]
    Storage(#[from] rusqlite::Error),
    #[error("audit entry contains a secret or forbidden field")]
    SecretInEntry,
    #[error("audit chain integrity check failed at seq {0}")]
    ChainBroken(i64),
    #[error("audit log is append-only")]
    AppendOnly,
    #[error("audit log table is missing")]
    MissingAuditTable,
    #[error("audit entry serialization failed")]
    Serialization,
    #[error("audit log is unavailable after an earlier failure")]
    Poisoned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditAction {
    AuthSuccess,
    AuthFailure,
    SessionRevoked,
    Enrollment,
    GrantCreated,
    GrantRevoked,
    ApprovalRequested,
    ApprovalDecided,
    CredentialUse,
    CredentialDenied,
    TargetChecked,
    BlockedAction,
    SandboxViolation,
    BrowserSession,
    RemoteSession,
    PolicyChange,
    TelemetryPrune,
    VaultUnlocked,
    VaultLocked,
    VaultRotated,
}

impl AuditAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuthSuccess => "auth_success",
            Self::AuthFailure => "auth_failure",
            Self::SessionRevoked => "session_revoked",
            Self::Enrollment => "enrollment",
            Self::GrantCreated => "grant_created",
            Self::GrantRevoked => "grant_revoked",
            Self::ApprovalRequested => "approval_requested",
            Self::ApprovalDecided => "approval_decided",
            Self::CredentialUse => "credential_use",
            Self::CredentialDenied => "credential_denied",
            Self::TargetChecked => "target_checked",
            Self::BlockedAction => "blocked_action",
            Self::SandboxViolation => "sandbox_violation",
            Self::BrowserSession => "browser_session",
            Self::RemoteSession => "remote_session",
            Self::PolicyChange => "policy_change",
            Self::TelemetryPrune => "telemetry_prune",
            Self::VaultUnlocked => "vault_unlocked",
            Self::VaultLocked => "vault_locked",
            Self::VaultRotated => "vault_rotated",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub seq: i64,
    pub project_id: Option<String>,
    pub actor: String,
    pub action: String,
    pub target: String,
    pub outcome: String,
    pub detail: Value,
    pub created_at: i64,
    pub prev_hash: String,
    pub hash: String,
    pub schema_version: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditInput {
    pub project_id: Option<String>,
    pub actor: String,
    pub action: AuditAction,
    pub target: String,
    pub outcome: String,
    pub detail: Value,
}

const FORBIDDEN_KEYS: &[&str] = &[
    "secret",
    "password",
    "passphrase",
    "token",
    "cookie",
    "authorization",
    "api_key",
    "credential_value",
];

fn contains_forbidden_key(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(k, v)| {
            let lower = k.to_ascii_lowercase();
            FORBIDDEN_KEYS
                .iter()
                .any(|bad| lower == *bad || lower.ends_with(&format!("_{bad}")))
                || contains_forbidden_key(v)
        }),
        Value::Array(items) => items.iter().any(contains_forbidden_key),
        _ => false,
    }
}

fn chain_hash(
    prev_hash: &str,
    input: &AuditInput,
    action: &str,
    detail_json: &str,
    created_at: i64,
) -> Result<String, AuditError> {
    let material = serde_json::json!({
        "prev_hash": prev_hash,
        "project_id": input.project_id,
        "actor": input.actor,
        "action": action,
        "target": input.target,
        "outcome": input.outcome,
        "detail_json": detail_json,
        "created_at": created_at,
        "schema_version": AUDIT_SCHEMA_VERSION,
    });
    let bytes = serde_json::to_vec(&material).map_err(|_| AuditError::Serialization)?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}

pub struct AuditLog {
    conn: Mutex<Connection>,
    clock: Arc<dyn Clock>,
    forbidden_values: BTreeSet<String>,
}

impl AuditLog {
    pub fn open(path: &Path, clock: Arc<dyn Clock>) -> Result<Self, AuditError> {
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::default() | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        conn.busy_timeout(Duration::from_secs(5))?;
        impkeeper_storage::migrations::apply(&mut conn, clock.as_ref())
            .map_err(|_| AuditError::AppendOnly)?;
        Ok(Self {
            conn: Mutex::new(conn),
            clock,
            forbidden_values: BTreeSet::new(),
        })
    }

    /// Register secret values that must never be written into an audit entry.
    pub fn deny_secret_value(&mut self, secret: impl Into<String>) {
        let secret = secret.into();
        if !secret.is_empty() {
            self.forbidden_values.insert(secret);
        }
    }

    /// Opens an existing audit database read-write without creating or
    /// migrating it. Used by CLI commands that append metadata-only audit rows
    /// to an existing database after their own fail-closed schema guard passed;
    /// a missing `audit_log` table fails closed with `MissingAuditTable`.
    pub fn open_existing(path: &Path, clock: Arc<dyn Clock>) -> Result<Self, AuditError> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        conn.busy_timeout(Duration::from_secs(5))?;
        let audit_tables: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'audit_log'",
            [],
            |row| row.get(0),
        )?;
        if audit_tables != 1 {
            return Err(AuditError::MissingAuditTable);
        }
        Ok(Self {
            conn: Mutex::new(conn),
            clock,
            forbidden_values: BTreeSet::new(),
        })
    }

    pub fn append(&self, input: AuditInput) -> Result<AuditEntry, AuditError> {
        self.append_excluding(input, &[])
    }

    /// Adds per-append redaction checks without retaining copies of secrets.
    pub fn append_excluding(
        &self,
        input: AuditInput,
        excluded: &[&str],
    ) -> Result<AuditEntry, AuditError> {
        self.append_checked(input, excluded, false, false, None)
    }

    /// Check the decrypted credential and its encodings without retaining them
    /// in this log. The broker target, unlike the outcome label, is caller data.
    pub(crate) fn append_with_credential_denylist(
        &self,
        input: AuditInput,
        credential: &Redactor,
    ) -> Result<AuditEntry, AuditError> {
        self.append_checked(input, &[], false, true, Some(credential))
    }

    /// Like [`Self::append_excluding`], but verifies the whole hash chain inside
    /// the same immediate transaction that reads the head and appends. A broken
    /// chain returns `ChainBroken` and writes nothing. This is the admission
    /// check for operator commands whose destination mutation follows the
    /// append; it detects accidental or partial corruption, not an attacker who
    /// can rewrite the whole database. It costs one full-chain scan per call,
    /// so general appenders keep the head-only path.
    ///
    /// Per-append `excluded` values are checked against caller-supplied fields
    /// (`project_id`, `actor` and `detail`), not against the fixed `action`,
    /// `outcome` or `target` literals. Values registered with
    /// [`Self::deny_secret_value`] remain checked against every field.
    pub fn append_verified_excluding(
        &self,
        input: AuditInput,
        excluded: &[&str],
    ) -> Result<AuditEntry, AuditError> {
        self.append_checked(input, excluded, true, false, None)
    }

    /// Like [`Self::append_verified_excluding`], but also checks the `target`
    /// field against `excluded` for callers whose target is caller-supplied
    /// rather than a fixed label.
    pub fn append_verified_excluding_with_caller_target(
        &self,
        input: AuditInput,
        excluded: &[&str],
    ) -> Result<AuditEntry, AuditError> {
        self.append_checked(input, excluded, true, true, None)
    }

    fn append_checked(
        &self,
        input: AuditInput,
        excluded: &[&str],
        verify_chain: bool,
        caller_target: bool,
        credential: Option<&Redactor>,
    ) -> Result<AuditEntry, AuditError> {
        fn contains(value: &Value, matches: &impl Fn(&str) -> bool) -> bool {
            match value {
                Value::String(text) => matches(text),
                Value::Array(items) => items.iter().any(|item| contains(item, matches)),
                Value::Object(fields) => fields
                    .iter()
                    .any(|(key, item)| matches(key) || contains(item, matches)),
                _ => false,
            }
        }
        let action = input.action.as_str();
        let project_id = input.project_id.as_deref().unwrap_or_default();
        let forbidden_hit = self
            .forbidden_values
            .iter()
            .filter(|secret| !secret.is_empty())
            .any(|secret| {
                [
                    project_id,
                    input.actor.as_str(),
                    input.target.as_str(),
                    input.outcome.as_str(),
                    action,
                ]
                .iter()
                .any(|field| field.contains(secret.as_str()))
                    || contains(&input.detail, &|text| text.contains(secret.as_str()))
            });
        let matches_excluded = |text: &str| {
            credential.is_some_and(|redactor| redactor.contains_secret(text))
                || excluded
                    .iter()
                    .any(|secret| !secret.is_empty() && text.contains(secret))
        };
        let excluded_hit = (caller_target && matches_excluded(&input.target))
            || matches_excluded(project_id)
            || matches_excluded(&input.actor)
            || contains(&input.detail, &matches_excluded);
        if contains_forbidden_key(&input.detail) || forbidden_hit || excluded_hit {
            return Err(AuditError::SecretInEntry);
        }
        let detail_json =
            serde_json::to_string(&input.detail).map_err(|_| AuditError::Serialization)?;
        if matches_excluded(&detail_json)
            || self
                .forbidden_values
                .iter()
                .any(|secret| !secret.is_empty() && detail_json.contains(secret))
        {
            return Err(AuditError::SecretInEntry);
        }
        // Appends run inside callers that hold their own locks, so a poisoned
        // connection is an error here rather than a second panic.
        let mut conn = self.conn.lock().map_err(|_| AuditError::Poisoned)?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if verify_chain {
            verify_entries_in(&tx)?;
        }
        let prev_hash: String = {
            let mut stmt = tx.prepare("SELECT hash FROM audit_log ORDER BY seq DESC LIMIT 1")?;
            let mut rows = stmt.query([])?;
            match rows.next()? {
                Some(row) => row.get::<_, String>(0)?,
                None => GENESIS_HASH.to_string(),
            }
        };
        let created_at = self.clock.now_unix_seconds();
        let hash = chain_hash(&prev_hash, &input, action, &detail_json, created_at)?;
        tx.execute(
            "INSERT INTO audit_log
             (project_id, actor, action, target, outcome, detail_json, created_at, prev_hash, hash, schema_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                input.project_id,
                input.actor,
                action,
                input.target,
                input.outcome,
                detail_json,
                created_at,
                prev_hash,
                hash,
                AUDIT_SCHEMA_VERSION,
            ],
        )?;
        let seq = tx.last_insert_rowid();
        tx.commit()?;
        Ok(AuditEntry {
            seq,
            project_id: input.project_id,
            actor: input.actor,
            action: action.to_string(),
            target: input.target,
            outcome: input.outcome,
            detail: input.detail,
            created_at,
            prev_hash,
            hash,
            schema_version: AUDIT_SCHEMA_VERSION,
        })
    }

    /// Append-only API intentionally has no update or delete methods.
    pub fn verify_chain(&self) -> Result<Vec<AuditEntry>, AuditError> {
        let conn = self.conn.lock().expect("audit connection lock");
        verify_entries_in(&conn)
    }

    pub fn entries(&self) -> Result<Vec<AuditEntry>, AuditError> {
        let conn = self.conn.lock().expect("audit connection lock");
        entries_in(&conn)
    }

    pub fn head_hash(&self) -> Result<String, AuditError> {
        let entries = self.entries()?;
        Ok(entries
            .last()
            .map(|e| e.hash.clone())
            .unwrap_or_else(|| GENESIS_HASH.to_string()))
    }

    /// Safe export: refuses to export a broken chain.
    pub fn export_verified(&self) -> Result<Vec<u8>, AuditError> {
        let entries = self.verify_chain()?;
        let manifest = serde_json::json!({
            "schema_version": AUDIT_SCHEMA_VERSION,
            "count": entries.len(),
            "head_hash": entries.last().map(|e| e.hash.clone()).unwrap_or_else(|| GENESIS_HASH.to_string()),
            "entries": entries,
        });
        serde_json::to_vec(&manifest).map_err(|_| AuditError::Serialization)
    }

    /// Test/diagnostic helper: directly access the connection to prove that
    /// triggers and chain verification reject out-of-band tampering.
    pub fn raw_connection(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().expect("audit connection lock")
    }
}

fn entries_in(conn: &Connection) -> Result<Vec<AuditEntry>, AuditError> {
    let mut stmt = conn.prepare(
        "SELECT seq, project_id, actor, action, target, outcome, detail_json, created_at, prev_hash, hash, schema_version
         FROM audit_log ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        let detail_json: String = row.get(6)?;
        let detail: Value = serde_json::from_str(&detail_json).unwrap_or(Value::Null);
        Ok(AuditEntry {
            seq: row.get(0)?,
            project_id: row.get(1)?,
            actor: row.get(2)?,
            action: row.get(3)?,
            target: row.get(4)?,
            outcome: row.get(5)?,
            detail,
            created_at: row.get(7)?,
            prev_hash: row.get(8)?,
            hash: row.get(9)?,
            schema_version: row.get(10)?,
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

fn verify_entries_in(conn: &Connection) -> Result<Vec<AuditEntry>, AuditError> {
    let entries = entries_in(conn)?;
    let mut expected_prev = GENESIS_HASH.to_string();
    for entry in &entries {
        if entry.prev_hash != expected_prev {
            return Err(AuditError::ChainBroken(entry.seq));
        }
        let detail_json =
            serde_json::to_string(&entry.detail).map_err(|_| AuditError::Serialization)?;
        let material = serde_json::json!({
            "prev_hash": entry.prev_hash,
            "project_id": entry.project_id,
            "actor": entry.actor,
            "action": entry.action,
            "target": entry.target,
            "outcome": entry.outcome,
            "detail_json": detail_json,
            "created_at": entry.created_at,
            "schema_version": entry.schema_version,
        });
        let bytes = serde_json::to_vec(&material).map_err(|_| AuditError::Serialization)?;
        let recomputed = hex::encode(Sha256::digest(&bytes));
        if recomputed != entry.hash {
            return Err(AuditError::ChainBroken(entry.seq));
        }
        expected_prev = entry.hash.clone();
    }
    Ok(entries)
}

/// Verify the audit hash chain over an existing connection without creating,
/// migrating or writing anything. Used by the read-only installation doctor
/// (Round 23, doctor contract v1); `AuditLog::open` applies migrations and is
/// therefore not read-only.
pub fn verify_chain_read_only(conn: &Connection) -> Result<Vec<AuditEntry>, AuditError> {
    verify_entries_in(conn)
}

/// Model/tool code has no update/delete entry point; attempts are explicit
/// errors recorded by callers.
pub fn reject_audit_mutation() -> Result<(), AuditError> {
    Err(AuditError::AppendOnly)
}

#[cfg(test)]
mod tests {
    use super::*;
    use impkeeper_core::clock::FixedClock;
    use serde_json::json;

    fn input(action: AuditAction) -> AuditInput {
        AuditInput {
            project_id: Some("project-a".into()),
            actor: "runtime".into(),
            action,
            target: "api.allowed.test".into(),
            outcome: "allowed".into(),
            detail: json!({"risk": "R2", "credential_ref": "provider-key"}),
        }
    }

    #[test]
    fn chain_verifies_blocks_secrets_and_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.db");
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        let audit = AuditLog::open(&path, clock.clone()).unwrap();
        let mut audit = audit;
        audit.deny_secret_value("CANARY_SECRET_B_1");
        audit.append(input(AuditAction::AuthSuccess)).unwrap();
        audit.append(input(AuditAction::CredentialUse)).unwrap();

        let secret_attempt = AuditInput {
            project_id: Some("project-a".into()),
            actor: "runtime".into(),
            action: AuditAction::BlockedAction,
            target: "api.allowed.test".into(),
            outcome: "denied".into(),
            detail: json!({"reason": "token CANARY_SECRET_B_1"}),
        };
        assert!(matches!(
            audit.append(secret_attempt),
            Err(AuditError::SecretInEntry)
        ));

        let key_attempt = AuditInput {
            detail: json!({"secret": "hidden"}),
            ..input(AuditAction::BlockedAction)
        };
        assert!(matches!(
            audit.append(key_attempt),
            Err(AuditError::SecretInEntry)
        ));

        let head = audit.head_hash().unwrap();
        assert_ne!(head, GENESIS_HASH);
        drop(audit);

        let reopened = AuditLog::open(&path, clock).unwrap();
        let entries = reopened.verify_chain().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(reopened.head_hash().unwrap(), head);
        assert_eq!(entries[1].prev_hash, entries[0].hash);
        let export = reopened.export_verified().unwrap();
        let manifest: Value = serde_json::from_slice(&export).unwrap();
        assert_eq!(manifest["count"], 2);
        assert!(!String::from_utf8_lossy(&export).contains("CANARY_SECRET_B_1"));
    }

    #[test]
    fn secret_only_in_project_id_is_refused_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.db");
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        let mut audit = AuditLog::open(&path, clock).unwrap();
        audit.deny_secret_value("PROJECT_ID_SECRET_1");
        audit.append(input(AuditAction::AuthSuccess)).unwrap();
        let before = audit.entries().unwrap().len();
        let attempt = AuditInput {
            project_id: Some("project PROJECT_ID_SECRET_1".into()),
            ..input(AuditAction::BlockedAction)
        };
        assert!(matches!(
            audit.append(attempt),
            Err(AuditError::SecretInEntry)
        ));
        assert_eq!(audit.entries().unwrap().len(), before);
    }

    #[test]
    fn excluded_values_skip_fixed_audit_literals_and_check_caller_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.db");
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        let audit = AuditLog::open(&path, clock).unwrap();
        let input = AuditInput {
            project_id: Some("project-a".into()),
            actor: "owner".into(),
            action: AuditAction::PolicyChange,
            target: "vault".into(),
            outcome: "intent".into(),
            detail: json!({"change": "requested"}),
        };
        let excluded = ["intent", "vault", "policy_change"];
        let entry = audit
            .append_verified_excluding(input.clone(), &excluded)
            .unwrap();
        assert_eq!(entry.outcome, "intent");
        for (label, attempt) in [
            (
                "project_id",
                AuditInput {
                    project_id: Some("project-intent".into()),
                    ..input.clone()
                },
            ),
            (
                "actor",
                AuditInput {
                    actor: "owner-vault".into(),
                    ..input.clone()
                },
            ),
            (
                "detail",
                AuditInput {
                    detail: json!({"note": "the intent value"}),
                    ..input.clone()
                },
            ),
        ] {
            assert!(
                matches!(
                    audit.append_verified_excluding(attempt, &excluded),
                    Err(AuditError::SecretInEntry)
                ),
                "{label} must be refused"
            );
        }
        let caller_target = AuditInput {
            target: "intent-target".into(),
            ..input
        };
        // Fixed-literal mode ignores the target; the caller-target variant checks it.
        audit
            .append_verified_excluding(caller_target.clone(), &excluded)
            .unwrap();
        assert!(matches!(
            audit.append_verified_excluding_with_caller_target(caller_target, &excluded),
            Err(AuditError::SecretInEntry)
        ));
        assert_eq!(audit.entries().unwrap().len(), 2);
    }

    #[test]
    fn update_and_delete_are_denied_by_triggers_and_mutation_api_is_absent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.db");
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        let audit = AuditLog::open(&path, clock).unwrap();
        audit.append(input(AuditAction::AuthSuccess)).unwrap();
        let update = audit.raw_connection().execute(
            "UPDATE audit_log SET outcome = 'tampered' WHERE seq = 1",
            [],
        );
        assert!(update.is_err());
        let delete = audit
            .raw_connection()
            .execute("DELETE FROM audit_log WHERE seq = 1", []);
        assert!(delete.is_err());
        assert!(matches!(
            reject_audit_mutation(),
            Err(AuditError::AppendOnly)
        ));
        assert_eq!(audit.entries().unwrap().len(), 1);
    }

    #[test]
    fn verified_append_refuses_a_broken_chain_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.db");
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        let audit = AuditLog::open(&path, clock).unwrap();
        audit
            .append_verified_excluding(input(AuditAction::AuthSuccess), &[])
            .unwrap();
        audit
            .append_verified_excluding(input(AuditAction::PolicyChange), &[])
            .unwrap();
        {
            let conn = audit.raw_connection();
            conn.execute("DROP TRIGGER audit_log_no_update", [])
                .unwrap();
            conn.execute(
                "UPDATE audit_log SET outcome = 'tampered' WHERE seq = 1",
                [],
            )
            .unwrap();
        }
        // The plain append trusts the head and still succeeds; the verified
        // path refuses and leaves the row count unchanged.
        assert!(matches!(
            audit.append_verified_excluding(input(AuditAction::PolicyChange), &[]),
            Err(AuditError::ChainBroken(1))
        ));
        assert_eq!(audit.entries().unwrap().len(), 2);
        audit.append(input(AuditAction::PolicyChange)).unwrap();
        assert_eq!(audit.entries().unwrap().len(), 3);
    }

    #[test]
    fn out_of_band_tampering_is_detected_by_hash_chain() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.db");
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        {
            let audit = AuditLog::open(&path, clock.clone()).unwrap();
            audit.append(input(AuditAction::AuthSuccess)).unwrap();
            audit.append(input(AuditAction::CredentialUse)).unwrap();
            audit.append(input(AuditAction::PolicyChange)).unwrap();
        }
        // Simulate a local admin who drops the trigger and edits a row.
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute("DROP TRIGGER audit_log_no_update", [])
                .unwrap();
            conn.execute(
                "UPDATE audit_log SET outcome = 'tampered' WHERE seq = 2",
                [],
            )
            .unwrap();
        }
        let audit = AuditLog::open(&path, clock).unwrap();
        assert!(matches!(
            audit.verify_chain(),
            Err(AuditError::ChainBroken(2))
        ));
        assert!(audit.export_verified().is_err());
    }

    #[test]
    fn removing_a_row_is_detected_by_chain_gap() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.db");
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        {
            let audit = AuditLog::open(&path, clock.clone()).unwrap();
            audit.append(input(AuditAction::AuthSuccess)).unwrap();
            audit.append(input(AuditAction::CredentialUse)).unwrap();
            audit.append(input(AuditAction::PolicyChange)).unwrap();
        }
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute("DROP TRIGGER audit_log_no_delete", [])
                .unwrap();
            conn.execute("DELETE FROM audit_log WHERE seq = 2", [])
                .unwrap();
        }
        let audit = AuditLog::open(&path, clock).unwrap();
        assert!(matches!(
            audit.verify_chain(),
            Err(AuditError::ChainBroken(3))
        ));
    }

    #[test]
    fn blocked_actions_and_policy_changes_are_recorded_secret_free() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.db");
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        let audit = AuditLog::open(&path, clock).unwrap();
        audit.append(input(AuditAction::BlockedAction)).unwrap();
        audit.append(input(AuditAction::SandboxViolation)).unwrap();
        audit.append(input(AuditAction::BrowserSession)).unwrap();
        audit.append(input(AuditAction::RemoteSession)).unwrap();
        audit.append(input(AuditAction::ApprovalDecided)).unwrap();
        audit.append(input(AuditAction::GrantRevoked)).unwrap();
        audit.append(input(AuditAction::PolicyChange)).unwrap();
        let entries = audit.verify_chain().unwrap();
        assert_eq!(entries.len(), 7);
        assert!(
            entries
                .iter()
                .all(|e| e.detail.get("credential_ref").is_some())
        );
    }

    #[test]
    fn telemetry_prune_action_and_existing_database_open_behave() {
        assert_eq!(AuditAction::TelemetryPrune.as_str(), "telemetry_prune");
        let dir = tempfile::tempdir().unwrap();
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));

        // An existing SQLite file without the audit table is refused fail-closed
        // and is not migrated; a missing file is never created.
        let unrelated = dir.path().join("unrelated.db");
        {
            let conn = Connection::open(&unrelated).unwrap();
            conn.execute("CREATE TABLE unrelated (id INTEGER)", [])
                .unwrap();
        }
        assert!(matches!(
            AuditLog::open_existing(&unrelated, clock.clone()),
            Err(AuditError::MissingAuditTable)
        ));
        let conn = Connection::open(&unrelated).unwrap();
        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tables, 1);
        drop(conn);
        let missing = dir.path().join("missing.db");
        assert!(AuditLog::open_existing(&missing, clock.clone()).is_err());
        assert!(!missing.exists());

        // On a migrated database the existing-database open appends and the
        // chain verifies.
        let migrated = dir.path().join("migrated.db");
        {
            let audit = AuditLog::open(&migrated, clock.clone()).unwrap();
            audit.append(input(AuditAction::AuthSuccess)).unwrap();
        }
        let audit = AuditLog::open_existing(&migrated, clock).unwrap();
        audit
            .append(AuditInput {
                project_id: Some("project-a".into()),
                actor: "operator".into(),
                action: AuditAction::TelemetryPrune,
                target: "task-1".into(),
                outcome: "confirmed".into(),
                detail: json!({
                    "before_unix_seconds": 50,
                    "eligible_events": 2,
                    "eligible_cost_evidence": 1,
                    "cutoff_seq": 7
                }),
            })
            .unwrap();
        let entries = audit.verify_chain().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].action, "telemetry_prune");
        assert_eq!(entries[1].prev_hash, entries[0].hash);
    }
    #[test]
    fn concurrent_connections_serialize_audit_head_read_and_insert() {
        use std::sync::Barrier;
        struct PausedClock {
            arrived: Arc<Barrier>,
            resume: Arc<Barrier>,
        }
        impl Clock for PausedClock {
            fn now_unix_seconds(&self) -> i64 {
                self.arrived.wait();
                self.resume.wait();
                1
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.sqlite");
        let clock = Arc::new(FixedClock::new(1));
        drop(AuditLog::open(&path, clock.clone()).unwrap());
        let arrived = Arc::new(Barrier::new(2));
        let resume = Arc::new(Barrier::new(2));
        let first = AuditLog::open_existing(
            &path,
            Arc::new(PausedClock {
                arrived: arrived.clone(),
                resume: resume.clone(),
            }),
        )
        .unwrap();
        let second = AuditLog::open_existing(&path, clock).unwrap();
        let mut probe = Connection::open(&path).unwrap();
        probe.busy_timeout(Duration::ZERO).unwrap();
        let input = |actor: &str| AuditInput {
            project_id: None,
            actor: actor.into(),
            action: AuditAction::PolicyChange,
            target: "fixture".into(),
            outcome: "intent".into(),
            detail: serde_json::json!({}),
        };
        std::thread::scope(|scope| {
            let first = scope.spawn(|| first.append(input("first")));
            arrived.wait();
            let lock_probe =
                probe.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate);
            let locked = matches!(lock_probe, Err(rusqlite::Error::SqliteFailure(error, _)) if error.code == rusqlite::ErrorCode::DatabaseBusy);
            drop(lock_probe);
            let next = scope.spawn(|| second.append(input("second")));
            resume.wait();
            let first = first.join().unwrap().unwrap();
            let next = next.join().unwrap().unwrap();
            assert!(locked, "head read must be under a SQLite write reservation");
            assert_eq!(next.prev_hash, first.hash);
            assert_eq!(second.verify_chain().unwrap(), vec![first, next]);
        });
    }
}
