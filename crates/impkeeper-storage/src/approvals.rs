//! Durable WP02 approval store over the registered schema-33 `approvals`
//! table. Every mutation is an explicit trusted-host call that validates the
//! record bounds and requires the configured payload redactor to leave the
//! full record unchanged before any SQL write; the read APIs (`get`/`list`)
//! take no redactor and only decode persisted rows (malformed rows fail closed
//! with the fixed `approval_invalid` label). Mutations are atomic across
//! connections and processes: `insert` allocates the creation sequence and
//! writes it inside one `BEGIN IMMEDIATE` transaction, and `update` is a
//! status-preconditioned compare-and-set that fails closed with
//! `approval_status_conflict` on a stale read. An old, partial or drifted
//! schema fails closed with the fixed `approval_store_schema` label. Rows
//! carry no secret values and are never backfilled by an upgrade.

use std::path::Path;
use std::time::Duration;

use impkeeper_core::redaction::PayloadRedactor;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::Value;

use crate::error::StorageError;
use crate::orchestrator::table_exists;

/// Fixed fail-closed schema label for the durable approval store.
pub const APPROVALS_SCHEMA_REASON: &str = "approval_store_schema";
/// Fixed fail-closed redaction label for a refused approval record.
pub const APPROVALS_REDACTION_LABEL: &str = "approval_redaction";
/// Fixed fail-closed validation label for an invalid approval record.
pub const APPROVALS_INVALID_LABEL: &str = "approval_invalid";
/// Fixed fail-closed label for a compare-and-set update whose expected status
/// no longer matches the stored row (a concurrent decision or consumption won).
pub const APPROVALS_CONFLICT_LABEL: &str = "approval_status_conflict";

pub const MAX_APPROVAL_ID_CHARS: usize = 64;
pub const MAX_APPROVAL_TOKEN_CHARS: usize = 128;
pub const MAX_APPROVAL_TARGET_CHARS: usize = 1024;
pub const MAX_APPROVAL_PARAMETERS_BYTES: usize = 65_536;
pub const MAX_APPROVAL_CREDENTIAL_SCOPE_BYTES: usize = 4_096;
pub const MAX_APPROVAL_CREDENTIAL_SCOPE_ITEMS: usize = 32;
pub const MAX_APPROVAL_ACTOR_CHARS: usize = 128;
pub const MAX_APPROVAL_REASON_CHARS: usize = 64;

const APPROVALS_SCHEMA_VERSION: i64 = 33;
/// Exact `approvals` column contract: `(name, type, NOT NULL, primary key)`.
const APPROVAL_COLUMN_SPECS: [(&str, &str, bool, i64); 22] = [
    ("seq", "INTEGER", false, 1),
    ("id", "TEXT", true, 0),
    ("project_id", "TEXT", true, 0),
    ("task_id", "TEXT", true, 0),
    ("tool", "TEXT", true, 0),
    ("operation", "TEXT", true, 0),
    ("target", "TEXT", true, 0),
    ("parameters_json", "TEXT", true, 0),
    ("credential_scope_json", "TEXT", true, 0),
    ("risk", "TEXT", true, 0),
    ("scope_hash", "TEXT", true, 0),
    ("status", "TEXT", true, 0),
    ("one_time", "INTEGER", true, 0),
    ("created_at", "INTEGER", true, 0),
    ("expires_at", "INTEGER", false, 0),
    ("decided_at", "INTEGER", false, 0),
    ("decided_by", "TEXT", false, 0),
    ("high_assurance", "INTEGER", true, 0),
    ("invalidated_at", "INTEGER", false, 0),
    ("invalidated_reason", "TEXT", false, 0),
    ("consumed_at", "INTEGER", false, 0),
    ("expired_at", "INTEGER", false, 0),
];
const RISK_LABELS: [&str; 5] = [
    "R0Observe",
    "R1Low",
    "R2Modify",
    "R3Sensitive",
    "R4Critical",
];

fn approvals_error(label: &'static str) -> StorageError {
    StorageError::Approval(label)
}

/// True only when the registered schema version and the exact `approvals`
/// table contract are present: the same column order, names, declared types,
/// `NOT NULL` flags and primary key, plus the `STRICT` table flag. A legacy
/// schema without the table reports `false`; a partial or drifted schema
/// (including a permissive table with the same column names) fails closed
/// with the fixed label.
pub fn has_approvals_schema(conn: &Connection) -> Result<bool, StorageError> {
    let version: i64 = if table_exists(conn, "schema_migrations")? {
        conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?
    } else {
        0
    };
    let present = table_exists(conn, "approvals")?;
    if version < APPROVALS_SCHEMA_VERSION {
        return if present {
            Err(approvals_error(APPROVALS_SCHEMA_REASON))
        } else {
            Ok(false)
        };
    }
    if !present {
        return Err(approvals_error(APPROVALS_SCHEMA_REASON));
    }
    let mut stmt = conn.prepare("PRAGMA table_info(approvals)")?;
    let columns: Vec<(String, String, i64, i64)> = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(5)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if columns.len() != APPROVAL_COLUMN_SPECS.len()
        || columns.iter().zip(APPROVAL_COLUMN_SPECS.iter()).any(
            |((name, kind, notnull, pk), (want_name, want_kind, want_notnull, want_pk))| {
                name != want_name
                    || !kind.eq_ignore_ascii_case(want_kind)
                    || *notnull != i64::from(*want_notnull)
                    || *pk != *want_pk
            },
        )
    {
        return Err(approvals_error(APPROVALS_SCHEMA_REASON));
    }
    let sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'approvals'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let Some(sql) = sql else {
        return Err(approvals_error(APPROVALS_SCHEMA_REASON));
    };
    let trimmed = sql.trim_end();
    let Some((_, suffix)) = trimmed.rsplit_once(')') else {
        return Err(approvals_error(APPROVALS_SCHEMA_REASON));
    };
    if !suffix.trim().eq_ignore_ascii_case("STRICT") {
        return Err(approvals_error(APPROVALS_SCHEMA_REASON));
    }
    // The unique `id` constraint and the two named lookup indexes are part of
    // the contract as well: a hand-crafted table with the right columns but
    // without them would allow duplicate ids and unindexed scans.
    let mut index_stmt = conn.prepare("PRAGMA index_list(approvals)")?;
    let indexes: Vec<(String, i64)> = index_stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(1)?, row.get::<_, i64>(2)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let has_named = |name: &str| indexes.iter().any(|(index_name, _)| index_name == name);
    if !has_named("approvals_scope_hash_idx") || !has_named("approvals_status_idx") {
        return Err(approvals_error(APPROVALS_SCHEMA_REASON));
    }
    let mut unique_id = false;
    for (index_name, unique) in &indexes {
        if *unique == 0 {
            continue;
        }
        let escaped = index_name.replace('\'', "''");
        let mut info = conn.prepare(&format!("PRAGMA index_info('{escaped}')"))?;
        let columns: Vec<String> = info
            .query_map([], |row| row.get::<_, String>(2))?
            .collect::<Result<Vec<_>, _>>()?;
        if columns.len() == 1 && columns[0] == "id" {
            unique_id = true;
            break;
        }
    }
    if !unique_id {
        return Err(approvals_error(APPROVALS_SCHEMA_REASON));
    }
    Ok(true)
}

fn require_approvals_schema(conn: &Connection) -> Result<(), StorageError> {
    if !has_approvals_schema(conn)? {
        return Err(approvals_error(APPROVALS_SCHEMA_REASON));
    }
    Ok(())
}

/// Explicit approval status and detail fields persisted as columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalRecordStatus {
    Pending,
    Approved {
        decided_by: String,
        decided_at: i64,
        high_assurance: bool,
    },
    Denied {
        decided_at: i64,
    },
    Invalidated {
        at: i64,
        reason: String,
    },
    Consumed {
        at: i64,
    },
    Expired {
        at: i64,
    },
}

/// One persisted approval record bound to its canonical scope fields.
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalRecord {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub tool: String,
    pub operation: String,
    pub target: String,
    pub parameters: Value,
    pub credential_scope: Vec<String>,
    pub risk: String,
    pub scope_hash: String,
    pub status: ApprovalRecordStatus,
    pub one_time: bool,
    pub created_at: i64,
    pub expires_at: Option<i64>,
}

fn valid_token(value: &str, min: usize, max: usize) -> bool {
    value.len() >= min
        && value.len() <= max
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

fn valid_target(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_APPROVAL_TARGET_CHARS
        && !value.chars().any(char::is_control)
        && value.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'/' | b'@' | b'+' | b'-')
        })
}

fn valid_scope_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn valid_reason(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_APPROVAL_REASON_CHARS
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

fn validation_error() -> StorageError {
    approvals_error(APPROVALS_INVALID_LABEL)
}

fn validate_approval_record(record: &ApprovalRecord) -> Result<(), StorageError> {
    if !valid_token(&record.id, 1, MAX_APPROVAL_ID_CHARS)
        || !valid_token(&record.project_id, 1, MAX_APPROVAL_TOKEN_CHARS)
        || !valid_token(&record.task_id, 0, MAX_APPROVAL_TOKEN_CHARS)
        || !valid_token(&record.tool, 1, MAX_APPROVAL_TOKEN_CHARS)
        || !valid_token(&record.operation, 1, MAX_APPROVAL_TOKEN_CHARS)
        || !valid_target(&record.target)
        || !RISK_LABELS.contains(&record.risk.as_str())
        || !valid_scope_hash(&record.scope_hash)
        || record.created_at < 0
        || record.expires_at.is_some_and(|expires_at| expires_at < 0)
    {
        return Err(validation_error());
    }
    let parameters = serde_json::to_string(&record.parameters).map_err(|_| validation_error())?;
    if parameters.len() < 2 || parameters.len() > MAX_APPROVAL_PARAMETERS_BYTES {
        return Err(validation_error());
    }
    if record.credential_scope.len() > MAX_APPROVAL_CREDENTIAL_SCOPE_ITEMS
        || record
            .credential_scope
            .iter()
            .any(|item| !valid_token(item, 1, MAX_APPROVAL_TOKEN_CHARS))
    {
        return Err(validation_error());
    }
    let credential_scope =
        serde_json::to_string(&record.credential_scope).map_err(|_| validation_error())?;
    if credential_scope.len() > MAX_APPROVAL_CREDENTIAL_SCOPE_BYTES {
        return Err(validation_error());
    }
    match &record.status {
        ApprovalRecordStatus::Pending => {}
        ApprovalRecordStatus::Approved {
            decided_by,
            decided_at,
            ..
        } => {
            if !valid_token(decided_by, 1, MAX_APPROVAL_ACTOR_CHARS) || *decided_at < 0 {
                return Err(validation_error());
            }
        }
        ApprovalRecordStatus::Denied { decided_at } => {
            if *decided_at < 0 {
                return Err(validation_error());
            }
        }
        ApprovalRecordStatus::Invalidated { at, reason } => {
            if *at < 0 || !valid_reason(reason) {
                return Err(validation_error());
            }
        }
        ApprovalRecordStatus::Consumed { at } | ApprovalRecordStatus::Expired { at } => {
            if *at < 0 {
                return Err(validation_error());
            }
        }
    }
    Ok(())
}

fn status_label(status: &ApprovalRecordStatus) -> &'static str {
    match status {
        ApprovalRecordStatus::Pending => "pending",
        ApprovalRecordStatus::Approved { .. } => "approved",
        ApprovalRecordStatus::Denied { .. } => "denied",
        ApprovalRecordStatus::Invalidated { .. } => "invalidated",
        ApprovalRecordStatus::Consumed { .. } => "consumed",
        ApprovalRecordStatus::Expired { .. } => "expired",
    }
}

/// Fail-closed redaction: the configured payload redactor must leave every
/// persisted field unchanged. A scope, parameter, target, credential scope or
/// actor containing a registered secret is refused before any SQL write.
fn require_approval_redaction_unchanged(
    record: &ApprovalRecord,
    redactor: &dyn PayloadRedactor,
) -> Result<(), StorageError> {
    let status_tag = status_label(&record.status);
    let decided_by = match &record.status {
        ApprovalRecordStatus::Approved { decided_by, .. } => Some(decided_by.clone()),
        _ => None,
    };
    let invalidated_reason = match &record.status {
        ApprovalRecordStatus::Invalidated { reason, .. } => Some(reason.clone()),
        _ => None,
    };
    let value = serde_json::json!({
        "id": record.id,
        "project_id": record.project_id,
        "task_id": record.task_id,
        "tool": record.tool,
        "operation": record.operation,
        "target": record.target,
        "parameters": record.parameters,
        "credential_scope": record.credential_scope,
        "risk": record.risk,
        "scope_hash": record.scope_hash,
        "status": status_tag,
        "decided_by": decided_by,
        "invalidated_reason": invalidated_reason,
    });
    let redacted = redactor
        .redact(&value)
        .map_err(|_| approvals_error(APPROVALS_REDACTION_LABEL))?;
    if redacted != value {
        return Err(approvals_error(APPROVALS_REDACTION_LABEL));
    }
    Ok(())
}

type ApprovalRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    i64,
    Option<i64>,
    Option<i64>,
    Option<String>,
    i64,
    Option<i64>,
    Option<String>,
    Option<i64>,
    Option<i64>,
);

fn row_to_record(row: ApprovalRow) -> Result<ApprovalRecord, StorageError> {
    let (
        id,
        project_id,
        task_id,
        tool,
        operation,
        target,
        parameters_json,
        credential_scope_json,
        risk,
        scope_hash,
        status,
        one_time,
        created_at,
        expires_at,
        decided_at,
        decided_by,
        high_assurance,
        invalidated_at,
        invalidated_reason,
        consumed_at,
        expired_at,
    ) = row;
    let parameters: Value =
        serde_json::from_str(&parameters_json).map_err(|_| validation_error())?;
    let credential_scope: Vec<String> =
        serde_json::from_str(&credential_scope_json).map_err(|_| validation_error())?;
    let status = match status.as_str() {
        "pending" => ApprovalRecordStatus::Pending,
        "approved" => ApprovalRecordStatus::Approved {
            decided_by: decided_by.ok_or_else(validation_error)?,
            decided_at: decided_at.ok_or_else(validation_error)?,
            high_assurance: high_assurance != 0,
        },
        "denied" => ApprovalRecordStatus::Denied {
            decided_at: decided_at.ok_or_else(validation_error)?,
        },
        "invalidated" => ApprovalRecordStatus::Invalidated {
            at: invalidated_at.ok_or_else(validation_error)?,
            reason: invalidated_reason.ok_or_else(validation_error)?,
        },
        "consumed" => ApprovalRecordStatus::Consumed {
            at: consumed_at.ok_or_else(validation_error)?,
        },
        "expired" => ApprovalRecordStatus::Expired {
            at: expired_at.ok_or_else(validation_error)?,
        },
        _ => return Err(validation_error()),
    };
    Ok(ApprovalRecord {
        id,
        project_id,
        task_id,
        tool,
        operation,
        target,
        parameters,
        credential_scope,
        risk,
        scope_hash,
        status,
        one_time: one_time != 0,
        created_at,
        expires_at,
    })
}

type StatusColumns = (
    String,
    Option<i64>,
    Option<String>,
    i64,
    Option<i64>,
    Option<String>,
    Option<i64>,
    Option<i64>,
);

fn status_columns(status: &ApprovalRecordStatus) -> StatusColumns {
    match status {
        ApprovalRecordStatus::Pending => {
            ("pending".to_string(), None, None, 0, None, None, None, None)
        }
        ApprovalRecordStatus::Approved {
            decided_by,
            decided_at,
            high_assurance,
        } => (
            "approved".to_string(),
            Some(*decided_at),
            Some(decided_by.clone()),
            i64::from(*high_assurance),
            None,
            None,
            None,
            None,
        ),
        ApprovalRecordStatus::Denied { decided_at } => (
            "denied".to_string(),
            Some(*decided_at),
            None,
            0,
            None,
            None,
            None,
            None,
        ),
        ApprovalRecordStatus::Invalidated { at, reason } => (
            "invalidated".to_string(),
            None,
            None,
            0,
            Some(*at),
            Some(reason.clone()),
            None,
            None,
        ),
        ApprovalRecordStatus::Consumed { at } => (
            "consumed".to_string(),
            None,
            None,
            0,
            None,
            None,
            Some(*at),
            None,
        ),
        ApprovalRecordStatus::Expired { at } => (
            "expired".to_string(),
            None,
            None,
            0,
            None,
            None,
            None,
            Some(*at),
        ),
    }
}

/// Transaction-scoped read of one approval record. Used by the durable store
/// and by the impact-budget admission transaction, which must observe and
/// transition the approval atomically with the task and ledger writes.
pub(crate) fn get_approval_record_tx(
    conn: &Connection,
    id: &str,
) -> Result<Option<ApprovalRecord>, StorageError> {
    require_approvals_schema(conn)?;
    let row = conn
        .query_row(
            "SELECT id, project_id, task_id, tool, operation, target,
                    parameters_json, credential_scope_json, risk, scope_hash,
                    status, one_time, created_at, expires_at,
                    decided_at, decided_by, high_assurance, invalidated_at,
                    invalidated_reason, consumed_at, expired_at
             FROM approvals WHERE id = ?1",
            params![id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(9)?,
                    row.get(10)?,
                    row.get(11)?,
                    row.get(12)?,
                    row.get(13)?,
                    row.get(14)?,
                    row.get(15)?,
                    row.get(16)?,
                    row.get(17)?,
                    row.get(18)?,
                    row.get(19)?,
                    row.get(20)?,
                ))
            },
        )
        .optional()?;
    row.map(row_to_record).transpose()
}

/// Transaction-scoped insert of one validated and redaction-checked pending
/// approval record inside the caller's `BEGIN IMMEDIATE` transaction. The
/// creation sequence is allocated and the id derived (`approval-NNNNNN`)
/// exactly like [`DurableApprovalStore::insert`].
pub(crate) fn insert_pending_approval_tx(
    conn: &Connection,
    record: &ApprovalRecord,
    redactor: &dyn PayloadRedactor,
) -> Result<String, StorageError> {
    require_approvals_schema(conn)?;
    validate_approval_record(record)?;
    require_approval_redaction_unchanged(record, redactor)?;
    let parameters = serde_json::to_string(&record.parameters)
        .map_err(|_| approvals_error(APPROVALS_INVALID_LABEL))?;
    let credential_scope = serde_json::to_string(&record.credential_scope)
        .map_err(|_| approvals_error(APPROVALS_INVALID_LABEL))?;
    let (
        status,
        decided_at,
        decided_by,
        high_assurance,
        invalidated_at,
        invalidated_reason,
        consumed_at,
        expired_at,
    ) = status_columns(&record.status);
    let next: i64 = conn.query_row(
        "SELECT COALESCE(MAX(seq), 0) + 1 FROM approvals",
        [],
        |row| row.get(0),
    )?;
    let id = format!("approval-{next:06}");
    conn.execute(
        "INSERT INTO approvals (
            seq, id, project_id, task_id, tool, operation, target,
            parameters_json, credential_scope_json, risk, scope_hash,
            status, one_time, created_at, expires_at, decided_at, decided_by,
            high_assurance, invalidated_at, invalidated_reason, consumed_at,
            expired_at
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
            ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22
        )",
        params![
            next,
            id,
            record.project_id,
            record.task_id,
            record.tool,
            record.operation,
            record.target,
            parameters,
            credential_scope,
            record.risk,
            record.scope_hash,
            status,
            i64::from(record.one_time),
            record.created_at,
            record.expires_at,
            decided_at,
            decided_by,
            high_assurance,
            invalidated_at,
            invalidated_reason,
            consumed_at,
            expired_at
        ],
    )?;
    Ok(id)
}

/// Transaction-scoped status-preconditioned compare-and-set of one approval
/// record, byte-compatible with [`DurableApprovalStore::update`].
pub(crate) fn update_approval_record_tx(
    conn: &Connection,
    expected_status: &ApprovalRecordStatus,
    record: &ApprovalRecord,
    redactor: &dyn PayloadRedactor,
) -> Result<(), StorageError> {
    require_approvals_schema(conn)?;
    validate_approval_record(record)?;
    require_approval_redaction_unchanged(record, redactor)?;
    let (
        status,
        decided_at,
        decided_by,
        high_assurance,
        invalidated_at,
        invalidated_reason,
        consumed_at,
        expired_at,
    ) = status_columns(&record.status);
    let changed = conn.execute(
        "UPDATE approvals SET
            status = ?1, one_time = ?2, expires_at = ?3, decided_at = ?4,
            decided_by = ?5, high_assurance = ?6, invalidated_at = ?7,
            invalidated_reason = ?8, consumed_at = ?9, expired_at = ?10
         WHERE id = ?11 AND status = ?12",
        params![
            status,
            i64::from(record.one_time),
            record.expires_at,
            decided_at,
            decided_by,
            high_assurance,
            invalidated_at,
            invalidated_reason,
            consumed_at,
            expired_at,
            record.id,
            status_label(expected_status)
        ],
    )?;
    if changed != 1 {
        let current: Option<String> = conn
            .query_row(
                "SELECT status FROM approvals WHERE id = ?1",
                params![record.id],
                |row| row.get(0),
            )
            .optional()?;
        return Err(approvals_error(match current {
            None => APPROVALS_INVALID_LABEL,
            Some(_) => APPROVALS_CONFLICT_LABEL,
        }));
    }
    Ok(())
}

/// SQLite-backed durable approval store over one connection to the migrated
/// orchestrator database. Every mutation is atomic across connections and
/// processes: `insert` runs its sequence allocation and row write in one
/// `BEGIN IMMEDIATE` transaction, and `update` is a status-preconditioned
/// compare-and-set update. The caller's store mutex still serializes one
/// process's store instance.
pub struct DurableApprovalStore {
    conn: Connection,
}

impl DurableApprovalStore {
    /// Open one connection to an already migrated database without creating a
    /// file, and fail closed on a missing, old, partial or drifted approval
    /// store schema. `busy_timeout` is set before any journal or synchronous
    /// pragma so a contended database waits instead of failing immediately.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        require_approvals_schema(&conn)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        Ok(Self { conn })
    }

    fn immediate_transaction<T>(
        &mut self,
        body: impl FnOnce(&Connection) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        match body(&self.conn) {
            Ok(value) => match self.conn.execute_batch("COMMIT") {
                Ok(()) => Ok(value),
                Err(error) => {
                    let _ = self.conn.execute_batch("ROLLBACK");
                    Err(error.into())
                }
            },
            Err(error) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(error)
            }
        }
    }

    /// Emergency-stop activation watermark of the database that holds these
    /// approvals (ADR 0160); `None` before any stop.
    pub fn emergency_authority_watermark(&self) -> Result<Option<i64>, StorageError> {
        crate::emergency_stop::authority_watermark_conn(&self.conn)
    }

    /// Next store-generated approval id (`approval-NNNNNN`) continuing after
    /// the highest persisted creation sequence.
    pub fn next_approval_id(&mut self) -> Result<String, StorageError> {
        require_approvals_schema(&self.conn)?;
        let next: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM approvals",
            [],
            |row| row.get(0),
        )?;
        Ok(format!("approval-{next:06}"))
    }

    /// Insert one validated and redaction-checked record and return the
    /// store-assigned id. The creation sequence is allocated, the id derived
    /// from it (`approval-NNNNNN`) and the row written inside one `BEGIN
    /// IMMEDIATE` transaction, so concurrent connections or processes cannot
    /// allocate the same sequence or id.
    pub fn insert(
        &mut self,
        record: &ApprovalRecord,
        redactor: &dyn PayloadRedactor,
    ) -> Result<String, StorageError> {
        require_approvals_schema(&self.conn)?;
        self.immediate_transaction(|conn| insert_pending_approval_tx(conn, record, redactor))
    }

    /// Compare-and-set one record transition from `expected_status` to the
    /// status carried by `record`. A stale expected status (another connection
    /// or process decided, consumed or expired the record first) changes no
    /// row and fails closed with `approval_status_conflict`; a missing row
    /// fails closed with `approval_invalid`.
    pub fn update(
        &mut self,
        expected_status: &ApprovalRecordStatus,
        record: &ApprovalRecord,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(), StorageError> {
        require_approvals_schema(&self.conn)?;
        update_approval_record_tx(&self.conn, expected_status, record, redactor)
    }

    pub fn get(&self, id: &str) -> Result<Option<ApprovalRecord>, StorageError> {
        require_approvals_schema(&self.conn)?;
        get_approval_record_tx(&self.conn, id)
    }

    pub fn list(&self) -> Result<Vec<ApprovalRecord>, StorageError> {
        require_approvals_schema(&self.conn)?;
        let mut stmt = self.conn.prepare(
            "SELECT id, project_id, task_id, tool, operation, target,
                    parameters_json, credential_scope_json, risk, scope_hash,
                    status, one_time, created_at, expires_at,
                    decided_at, decided_by, high_assurance, invalidated_at,
                    invalidated_reason, consumed_at, expired_at
             FROM approvals ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
                row.get(9)?,
                row.get(10)?,
                row.get(11)?,
                row.get(12)?,
                row.get(13)?,
                row.get(14)?,
                row.get(15)?,
                row.get(16)?,
                row.get(17)?,
                row.get(18)?,
                row.get(19)?,
                row.get(20)?,
            ))
        })?;
        let mut records = Vec::new();
        for row in rows {
            records.push(row_to_record(row?)?);
        }
        Ok(records)
    }
}

/// Database helper for schema checks (mirrors the activity schema probe).
impl crate::db::Database {
    pub fn has_approvals_schema(&self) -> Result<bool, StorageError> {
        has_approvals_schema(&self.conn)
    }
}
