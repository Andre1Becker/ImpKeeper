//! WP09 slice 1: durable extension registry, permission reviews, scoped
//! activation of declarative skills, the metadata-only lazy catalog, the
//! instruction loader, the exposure projection and an append-only audit.
//!
//! Every API is an explicit trusted-host call, is schema-26 gated (failing
//! closed with `extension_schema` on older, partial or drifted schemas) and
//! never spawns a process, opens a network connection, reads package files or
//! calls a provider, model, worker or MCP server. Installation records
//! identity, integrity, inventory and requested permissions as
//! `installed_disabled` and grants nothing. Reviews and activations are
//! separate, authorized steps. Every state change commits in one immediate
//! transaction together with its audit row, and every query is keyed by the
//! calling project so a project can never read or modify another project's
//! rows.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_extensions::{
    ActivationState, Availability, CatalogCandidate, CatalogEntry, CatalogFilter, CatalogMetadata,
    ExposureProjection, ExtensionError, ExtensionType, FileEntry, FileKind, InstallScope,
    InstallState, Manifest, OriginKind, PackageSnapshot, ScopeContext, ScopeKind, ScopeRef,
    ScopeRule, SemVer, canonical_json, check_activation_allowed, compute_permission_digest,
    estimate_tokens, filter_catalog, is_extension_id, is_host_token, parse_manifest,
    parse_manifest_value, project_exposure, resolve_availability, split_skill_md,
    validate_activation_scope, validate_package,
};

use crate::db::Database;
use crate::error::StorageError;
use crate::orchestrator::table_exists;

pub const EXTENSION_SCHEMA_REASON: &str = "extension_schema";
pub const EXTENSION_TABLES: [&str; 5] = [
    "extension_installs",
    "extension_files",
    "extension_reviews",
    "extension_activations",
    "extension_audit",
];
pub const MAX_EXTENSION_LIST: u32 = 256;
pub const MAX_EXTENSION_ACTOR_CHARS: usize = 128;
pub const MAX_EXTENSION_PROJECT_CHARS: usize = 64;
pub const MAX_EXTENSION_APPROVAL_REF_CHARS: usize = 128;

const _: () = assert!(
    synapbench_extensions::SUPPORTED_EXTENSION_CONTRACT_VERSION
        == synapbench_core::EXTENSION_CONTRACT_VERSION
);

const INSTALL_COLUMNS: [&str; 15] = [
    "install_seq",
    "install_scope",
    "project_id",
    "extension_id",
    "version",
    "extension_type",
    "integrity_digest",
    "permission_digest",
    "origin_kind",
    "state",
    "manifest_json",
    "instruction_body",
    "file_count",
    "installed_by",
    "installed_at",
];
const FILE_COLUMNS: [&str; 5] = ["install_seq", "path", "size_bytes", "sha256", "kind"];
const REVIEW_COLUMNS: [&str; 6] = [
    "project_id",
    "install_seq",
    "permission_digest",
    "approval_ref",
    "reviewed_by",
    "reviewed_at",
];
const ACTIVATION_COLUMNS: [&str; 9] = [
    "project_id",
    "install_seq",
    "scope_kind",
    "scope_id",
    "state",
    "approval_ref",
    "updated_by",
    "created_at",
    "updated_at",
];
const AUDIT_COLUMNS: [&str; 11] = [
    "audit_seq",
    "project_id",
    "install_scope",
    "extension_id",
    "version",
    "decision",
    "reason",
    "scope_kind",
    "scope_id",
    "actor",
    "created_at",
];
const AUDIT_TRIGGER: &str = "extension_audit_no_update";

fn ext_error(label: &'static str) -> StorageError {
    StorageError::Extension(label)
}

fn pure_error(error: ExtensionError) -> StorageError {
    StorageError::Extension(error.label())
}

fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>, StorageError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let columns: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(columns)
}

pub(crate) fn has_extension_schema(conn: &Connection) -> Result<bool, StorageError> {
    let mut present = 0usize;
    for table in EXTENSION_TABLES {
        if table_exists(conn, table)? {
            present += 1;
        }
    }
    let version: i64 = if table_exists(conn, "schema_migrations")? {
        conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?
    } else {
        0
    };
    if version < 26 {
        return if present == 0 {
            Ok(false)
        } else {
            Err(ext_error(EXTENSION_SCHEMA_REASON))
        };
    }
    if present == 0 {
        return Ok(false);
    }
    if present != EXTENSION_TABLES.len() {
        return Err(ext_error(EXTENSION_SCHEMA_REASON));
    }
    let expected: [(&str, &[&str]); 5] = [
        (EXTENSION_TABLES[0], &INSTALL_COLUMNS),
        (EXTENSION_TABLES[1], &FILE_COLUMNS),
        (EXTENSION_TABLES[2], &REVIEW_COLUMNS),
        (EXTENSION_TABLES[3], &ACTIVATION_COLUMNS),
        (EXTENSION_TABLES[4], &AUDIT_COLUMNS),
    ];
    for (table, columns) in expected {
        if table_columns(conn, table)? != columns {
            return Err(ext_error(EXTENSION_SCHEMA_REASON));
        }
    }
    let trigger: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master
         WHERE type = 'trigger' AND name = ?1 AND tbl_name = 'extension_audit')",
        params![AUDIT_TRIGGER],
        |row| row.get(0),
    )?;
    if !trigger {
        return Err(ext_error(EXTENSION_SCHEMA_REASON));
    }
    Ok(true)
}

fn require_extension_schema(conn: &Connection) -> Result<(), StorageError> {
    if !has_extension_schema(conn)? {
        return Err(ext_error(EXTENSION_SCHEMA_REASON));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Validation helpers
// ---------------------------------------------------------------------------

fn validate_project(project_id: &str) -> Result<(), StorageError> {
    if !is_host_token(project_id, MAX_EXTENSION_PROJECT_CHARS) || project_id == "global" {
        return Err(ext_error("extension_identity"));
    }
    Ok(())
}

fn validate_actor(actor: &str) -> Result<(), StorageError> {
    if !is_host_token(actor, MAX_EXTENSION_ACTOR_CHARS) {
        return Err(ext_error("extension_identity"));
    }
    Ok(())
}

fn validate_approval_ref(value: &str) -> Result<(), StorageError> {
    if !is_host_token(value, MAX_EXTENSION_APPROVAL_REF_CHARS) {
        return Err(ext_error("extension_approval_ref"));
    }
    Ok(())
}

fn validate_key(key: &ExtensionKey<'_>) -> Result<(), StorageError> {
    if !is_extension_id(key.extension_id) {
        return Err(ext_error("extension_identity"));
    }
    match SemVer::parse(key.version) {
        Ok(version) if version.to_string() == key.version => Ok(()),
        _ => Err(ext_error("extension_identity")),
    }
}

fn validate_context(context: &ScopeContext) -> Result<(), StorageError> {
    context.validate().map_err(pure_error)
}

fn redact_unchanged(
    redactor: &dyn PayloadRedactor,
    payload: &Value,
    label: &'static str,
) -> Result<(), StorageError> {
    let redacted = redactor.redact(payload).map_err(|_| ext_error(label))?;
    if &redacted != payload {
        return Err(ext_error(label));
    }
    Ok(())
}

fn limit_ok(limit: u32) -> Result<(), StorageError> {
    if limit == 0 || limit > MAX_EXTENSION_LIST {
        return Err(ext_error("extension_limit"));
    }
    Ok(())
}

fn project_key(scope: InstallScope, project_id: &str) -> String {
    match scope {
        InstallScope::Global => String::new(),
        InstallScope::Project => project_id.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Public request and record types
// ---------------------------------------------------------------------------

/// Where an extension package is installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallTarget<'a> {
    /// Global install: never active in any project until that project
    /// activates it.
    Global,
    /// Install owned by one project; invisible to every other project.
    Project(&'a str),
}

/// Identity of an install as seen by a calling project. A project install can
/// only be addressed by its own project; a global install by any project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtensionKey<'a> {
    pub scope: InstallScope,
    pub extension_id: &'a str,
    pub version: &'a str,
}

pub struct ExtensionInstallRequest<'a> {
    pub target: InstallTarget<'a>,
    pub snapshot: &'a PackageSnapshot,
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionInstallRecord {
    pub install_scope: InstallScope,
    /// Owning project; empty for global installs.
    pub project_id: String,
    pub extension_id: String,
    pub version: String,
    pub extension_type: ExtensionType,
    pub integrity_digest: String,
    pub permission_digest: String,
    pub origin: OriginKind,
    pub state: InstallState,
    pub file_count: u32,
    pub installed_by: String,
    pub installed_at: i64,
    /// Stored (redacted) manifest including the requested permissions.
    pub manifest: Manifest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionInstallOutcome {
    pub record: ExtensionInstallRecord,
    /// True when an identical package (same digest) was already installed.
    pub already_installed: bool,
}

pub struct ExtensionReviewRequest<'a> {
    pub project_id: &'a str,
    pub key: ExtensionKey<'a>,
    /// The permission-set digest the reviewer approved.
    pub permission_digest: &'a str,
    pub approval_ref: &'a str,
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionReviewRecord {
    pub project_id: String,
    pub install_scope: InstallScope,
    pub extension_id: String,
    pub version: String,
    pub permission_digest: String,
    pub approval_ref: String,
    pub reviewed_by: String,
    pub reviewed_at: i64,
}

pub struct ExtensionActivationRequest<'a> {
    pub project_id: &'a str,
    pub key: ExtensionKey<'a>,
    pub scope: ScopeRef,
    /// `None` fails closed with `extension_activation_unauthorized`.
    pub approval_ref: Option<&'a str>,
    pub actor: &'a str,
}

/// Deactivation and revocation request.
pub struct ExtensionScopeChange<'a> {
    pub project_id: &'a str,
    pub key: ExtensionKey<'a>,
    pub scope: ScopeRef,
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionActivationRecord {
    pub project_id: String,
    pub install_scope: InstallScope,
    pub extension_id: String,
    pub version: String,
    pub scope: ScopeRef,
    pub state: ActivationState,
    pub approval_ref: Option<String>,
    pub updated_by: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionInstructions {
    pub extension_id: String,
    pub version: String,
    pub install_scope: InstallScope,
    /// Markdown after the frontmatter fence. Data only; never executed.
    pub instructions: String,
    pub estimated_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionAuditRecord {
    pub audit_seq: i64,
    pub project_id: String,
    pub install_scope: InstallScope,
    pub extension_id: String,
    pub version: String,
    pub decision: String,
    pub reason: String,
    pub scope_kind: String,
    pub scope_id: String,
    pub actor: String,
    pub created_at: i64,
}

pub struct ExtensionProjectDeletion<'a> {
    pub project_id: &'a str,
    pub actor: &'a str,
    /// `None` fails closed with `extension_delete_authorization_required`.
    pub approval_ref: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionDeletionOutcome {
    pub project_id: String,
    pub removed_installs: usize,
    pub removed_files: usize,
    pub removed_reviews: usize,
    pub removed_activations: usize,
    pub removed_audit: usize,
}

// ---------------------------------------------------------------------------
// Row decoding
// ---------------------------------------------------------------------------

struct InstallRow {
    install_seq: i64,
    record: ExtensionInstallRecord,
    instruction_bytes: usize,
}

const INSTALL_SELECT: &str = "SELECT install_seq, install_scope, project_id, extension_id, version,
        extension_type, integrity_digest, permission_digest, origin_kind, state, manifest_json,
        file_count, installed_by, installed_at, length(CAST(instruction_body AS BLOB))
     FROM extension_installs";

type RawInstall = (
    i64,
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
    String,
    i64,
    i64,
);

fn raw_install(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawInstall> {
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
    ))
}

fn payload_error() -> StorageError {
    ext_error("extension_payload")
}

fn decode_install(raw: RawInstall) -> Result<InstallRow, StorageError> {
    let (
        install_seq,
        scope_label,
        project_id,
        extension_id,
        version,
        type_label,
        integrity_digest,
        permission_digest,
        origin_label,
        state_label,
        manifest_json,
        file_count,
        installed_by,
        installed_at,
        instruction_bytes,
    ) = raw;
    let install_scope = InstallScope::from_label(&scope_label).ok_or_else(payload_error)?;
    let manifest = parse_manifest(&manifest_json).map_err(|_| payload_error())?;
    let extension_type = ExtensionType::from_label(&type_label).ok_or_else(payload_error)?;
    let origin = OriginKind::from_label(&origin_label).ok_or_else(payload_error)?;
    let state = InstallState::from_label(&state_label).ok_or_else(payload_error)?;
    if manifest.id != extension_id
        || manifest.version.to_string() != version
        || manifest.extension_type != extension_type
        || manifest.origin != origin
        || compute_permission_digest(&manifest) != permission_digest
        || (install_scope == InstallScope::Global) != project_id.is_empty()
    {
        return Err(payload_error());
    }
    Ok(InstallRow {
        install_seq,
        instruction_bytes: usize::try_from(instruction_bytes).map_err(|_| payload_error())?,
        record: ExtensionInstallRecord {
            install_scope,
            project_id,
            extension_id,
            version,
            extension_type,
            integrity_digest,
            permission_digest,
            origin,
            state,
            file_count: u32::try_from(file_count).map_err(|_| payload_error())?,
            installed_by,
            installed_at,
            manifest,
        },
    })
}

fn load_install(
    conn: &Connection,
    project_id: &str,
    key: &ExtensionKey<'_>,
) -> Result<Option<InstallRow>, StorageError> {
    let owner = project_key(key.scope, project_id);
    let raw = conn
        .query_row(
            &format!(
                "{INSTALL_SELECT}
                 WHERE install_scope = ?1 AND project_id = ?2 AND extension_id = ?3 AND version = ?4"
            ),
            params![key.scope.as_str(), owner, key.extension_id, key.version],
            raw_install,
        )
        .optional()?;
    raw.map(decode_install).transpose()
}

fn require_install(
    conn: &Connection,
    project_id: &str,
    key: &ExtensionKey<'_>,
) -> Result<InstallRow, StorageError> {
    load_install(conn, project_id, key)?.ok_or_else(|| ext_error("extension_not_found"))
}

fn visible_installs(conn: &Connection, project_id: &str) -> Result<Vec<InstallRow>, StorageError> {
    let mut stmt = conn.prepare(&format!(
        "{INSTALL_SELECT}
         WHERE (install_scope = 'project' AND project_id = ?1) OR install_scope = 'global'
         ORDER BY install_seq ASC"
    ))?;
    let raws = stmt
        .query_map(params![project_id], raw_install)?
        .collect::<Result<Vec<_>, _>>()?;
    raws.into_iter().map(decode_install).collect()
}

fn decode_scope_rule(kind: &str, id: String, state: &str) -> Result<ScopeRule, StorageError> {
    let kind = ScopeKind::from_label(kind).ok_or_else(payload_error)?;
    let state = ActivationState::from_label(state).ok_or_else(payload_error)?;
    Ok(ScopeRule {
        scope: ScopeRef { kind, id },
        state,
    })
}

fn install_rules(
    conn: &Connection,
    project_id: &str,
    install_seq: i64,
) -> Result<Vec<ScopeRule>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT scope_kind, scope_id, state FROM extension_activations
         WHERE project_id = ?1 AND install_seq = ?2
         ORDER BY scope_kind, scope_id",
    )?;
    let rows = stmt
        .query_map(params![project_id, install_seq], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(kind, id, state)| decode_scope_rule(&kind, id, &state))
        .collect()
}

fn all_project_rules(
    conn: &Connection,
    project_id: &str,
) -> Result<BTreeMap<i64, Vec<ScopeRule>>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT install_seq, scope_kind, scope_id, state FROM extension_activations
         WHERE project_id = ?1 ORDER BY install_seq, scope_kind, scope_id",
    )?;
    let rows = stmt
        .query_map(params![project_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut map: BTreeMap<i64, Vec<ScopeRule>> = BTreeMap::new();
    for (seq, kind, id, state) in rows {
        map.entry(seq)
            .or_default()
            .push(decode_scope_rule(&kind, id, &state)?);
    }
    Ok(map)
}

struct RawActivation {
    project_id: String,
    kind: String,
    id: String,
    state: String,
    approval_ref: Option<String>,
    updated_by: String,
    created_at: i64,
    updated_at: i64,
}

fn decode_activation(
    install: &ExtensionInstallRecord,
    raw: RawActivation,
) -> Result<ExtensionActivationRecord, StorageError> {
    let rule = decode_scope_rule(&raw.kind, raw.id, &raw.state)?;
    Ok(ExtensionActivationRecord {
        project_id: raw.project_id,
        install_scope: install.install_scope,
        extension_id: install.extension_id.clone(),
        version: install.version.clone(),
        scope: rule.scope,
        state: rule.state,
        approval_ref: raw.approval_ref,
        updated_by: raw.updated_by,
        created_at: raw.created_at,
        updated_at: raw.updated_at,
    })
}

fn raw_activation(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawActivation> {
    Ok(RawActivation {
        project_id: row.get(0)?,
        kind: row.get(1)?,
        id: row.get(2)?,
        state: row.get(3)?,
        approval_ref: row.get(4)?,
        updated_by: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

const ACTIVATION_SELECT: &str = "SELECT project_id, scope_kind, scope_id, state, approval_ref,
        updated_by, created_at, updated_at FROM extension_activations";

fn load_activation(
    conn: &Connection,
    project_id: &str,
    install: &InstallRow,
    scope: &ScopeRef,
) -> Result<Option<ExtensionActivationRecord>, StorageError> {
    let raw = conn
        .query_row(
            &format!(
                "{ACTIVATION_SELECT}
                 WHERE project_id = ?1 AND install_seq = ?2 AND scope_kind = ?3 AND scope_id = ?4"
            ),
            params![
                project_id,
                install.install_seq,
                scope.kind.as_str(),
                scope.id
            ],
            raw_activation,
        )
        .optional()?;
    raw.map(|raw| decode_activation(&install.record, raw))
        .transpose()
}

// ---------------------------------------------------------------------------
// Audit
// ---------------------------------------------------------------------------

struct AuditEntry<'a> {
    project_id: &'a str,
    install_scope: InstallScope,
    extension_id: &'a str,
    version: &'a str,
    decision: &'static str,
    reason: &'a str,
    scope_kind: &'a str,
    scope_id: &'a str,
    actor: &'a str,
    now: i64,
}

fn insert_audit(tx: &Transaction<'_>, entry: &AuditEntry<'_>) -> Result<(), StorageError> {
    tx.execute(
        "INSERT INTO extension_audit
            (project_id, install_scope, extension_id, version, decision, reason,
             scope_kind, scope_id, actor, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            entry.project_id,
            entry.install_scope.as_str(),
            entry.extension_id,
            entry.version,
            entry.decision,
            entry.reason,
            entry.scope_kind,
            entry.scope_id,
            entry.actor,
            entry.now,
        ],
    )?;
    Ok(())
}

/// Records a refusal against a visible install and commits it, then returns
/// the refusal label as the call's error.
fn refuse<T>(
    tx: Transaction<'_>,
    project_id: &str,
    install: &ExtensionInstallRecord,
    scope: Option<&ScopeRef>,
    actor: &str,
    now: i64,
    label: &'static str,
) -> Result<T, StorageError> {
    insert_audit(
        &tx,
        &AuditEntry {
            project_id,
            install_scope: install.install_scope,
            extension_id: &install.extension_id,
            version: &install.version,
            decision: "refusal",
            reason: label,
            scope_kind: scope.map(|s| s.kind.as_str()).unwrap_or(""),
            scope_id: scope.map(|s| s.id.as_str()).unwrap_or(""),
            actor,
            now,
        },
    )?;
    tx.commit()?;
    Err(ext_error(label))
}

fn decode_audit(row: &rusqlite::Row<'_>) -> Result<ExtensionAuditRecord, StorageError> {
    let scope_label: String = row.get(2)?;
    Ok(ExtensionAuditRecord {
        audit_seq: row.get(0)?,
        project_id: row.get(1)?,
        install_scope: InstallScope::from_label(&scope_label).ok_or_else(payload_error)?,
        extension_id: row.get(3)?,
        version: row.get(4)?,
        decision: row.get(5)?,
        reason: row.get(6)?,
        scope_kind: row.get(7)?,
        scope_id: row.get(8)?,
        actor: row.get(9)?,
        created_at: row.get(10)?,
    })
}

const AUDIT_SELECT: &str = "SELECT audit_seq, project_id, install_scope, extension_id, version,
        decision, reason, scope_kind, scope_id, actor, created_at FROM extension_audit";

fn list_audit(
    conn: &Connection,
    owner: &str,
    after_seq: i64,
    limit: u32,
) -> Result<Vec<ExtensionAuditRecord>, StorageError> {
    if after_seq < 0 {
        return Err(ext_error("extension_limit"));
    }
    limit_ok(limit)?;
    let mut stmt = conn.prepare(&format!(
        "{AUDIT_SELECT} WHERE project_id = ?1 AND audit_seq > ?2 ORDER BY audit_seq ASC LIMIT ?3"
    ))?;
    let mut rows = stmt.query(params![owner, after_seq, i64::from(limit)])?;
    let mut records = Vec::new();
    while let Some(row) = rows.next()? {
        records.push(decode_audit(row)?);
    }
    Ok(records)
}

fn load_review(
    conn: &Connection,
    project_id: &str,
    install: &InstallRow,
) -> Result<Option<ExtensionReviewRecord>, StorageError> {
    let raw = conn
        .query_row(
            "SELECT permission_digest, approval_ref, reviewed_by, reviewed_at
             FROM extension_reviews WHERE project_id = ?1 AND install_seq = ?2",
            params![project_id, install.install_seq],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            },
        )
        .optional()?;
    Ok(raw.map(
        |(permission_digest, approval_ref, reviewed_by, reviewed_at)| ExtensionReviewRecord {
            project_id: project_id.to_string(),
            install_scope: install.record.install_scope,
            extension_id: install.record.extension_id.clone(),
            version: install.record.version.clone(),
            permission_digest,
            approval_ref,
            reviewed_by,
            reviewed_at,
        },
    ))
}

fn validate_filter(filter: &CatalogFilter) -> Result<(), StorageError> {
    if filter.requested_names.len() > 32
        || filter
            .requested_names
            .iter()
            .any(|name| !is_extension_id(name))
    {
        return Err(ext_error("extension_filter"));
    }
    for value in [&filter.language, &filter.phase, &filter.role]
        .into_iter()
        .flatten()
    {
        if !synapbench_extensions::is_name_token(value) {
            return Err(ext_error("extension_filter"));
        }
    }
    Ok(())
}

fn candidates(
    conn: &Connection,
    context: &ScopeContext,
) -> Result<Vec<CatalogCandidate>, StorageError> {
    let installs = visible_installs(conn, &context.project_id)?;
    let rules = all_project_rules(conn, &context.project_id)?;
    let empty = Vec::new();
    Ok(installs
        .into_iter()
        .map(|install| {
            let availability =
                resolve_availability(rules.get(&install.install_seq).unwrap_or(&empty), context);
            CatalogCandidate {
                metadata: CatalogMetadata::from_manifest(
                    &install.record.manifest,
                    install.record.install_scope,
                    install.instruction_bytes,
                ),
                state: install.record.state,
                availability,
            }
        })
        .collect())
}

impl Database {
    /// True when the schema-26 extension tables are present and exact.
    pub fn has_extension_schema(&self) -> Result<bool, StorageError> {
        has_extension_schema(&self.conn)
    }

    /// Records a validated package snapshot as `installed_disabled`. Nothing is
    /// executed, read from disk or granted. Re-installing an identical package
    /// is idempotent; the same identity with a different digest fails with
    /// `extension_integrity_conflict`.
    pub fn install_extension_package(
        &mut self,
        request: &ExtensionInstallRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionInstallOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        let (install_scope, owner) = match request.target {
            InstallTarget::Global => (InstallScope::Global, ""),
            InstallTarget::Project(project_id) => {
                validate_project(project_id)?;
                (InstallScope::Project, project_id)
            }
        };
        validate_actor(request.actor)?;
        let validated = validate_package(request.snapshot).map_err(pure_error)?;
        let manifest = &validated.snapshot.manifest;
        let files: Vec<&FileEntry> = {
            let mut sorted: Vec<&FileEntry> = validated.snapshot.files.iter().collect();
            sorted.sort_by(|a, b| a.path.cmp(&b.path));
            sorted
        };

        // Identity and token fields must survive redaction unchanged; the
        // free-text fields are stored in their redacted rendition.
        let mut identity_manifest = manifest.to_value();
        if let Some(map) = identity_manifest.as_object_mut() {
            for key in ["name", "description", "license"] {
                map.remove(key);
            }
        }
        let identity = json!({
            "project_id": owner,
            "install_scope": install_scope.as_str(),
            "actor": request.actor,
            "integrity_digest": validated.integrity_digest,
            "permission_digest": validated.permission_digest,
            "manifest": identity_manifest,
            "files": files.iter().map(|file| json!({
                "path": file.path,
                "size": file.size,
                "sha256": file.sha256,
                "kind": file.kind.as_str(),
            })).collect::<Vec<_>>(),
        });
        redact_unchanged(redactor, &identity, "extension_redaction")?;
        let text = json!({
            "name": manifest.name,
            "description": manifest.description,
            "license": manifest.license,
            "instruction_body": validated.snapshot.skill_md,
        });
        let redacted = redactor
            .redact(&text)
            .map_err(|_| ext_error("extension_redaction"))?;
        let redacted_field = |key: &str| -> Result<String, StorageError> {
            redacted
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| ext_error("extension_redaction"))
        };
        if redacted.as_object().map(|map| map.len()) != Some(4) {
            return Err(ext_error("extension_redaction"));
        }
        let mut stored_manifest = manifest.clone();
        stored_manifest.name = redacted_field("name")?;
        stored_manifest.description = redacted_field("description")?;
        stored_manifest.license = redacted_field("license")?;
        let stored_body = redacted_field("instruction_body")?;
        let stored_manifest = parse_manifest_value(&stored_manifest.to_value())
            .map_err(|_| ext_error("extension_redaction"))?;
        if stored_body.len() > synapbench_extensions::MAX_BODY_BYTES
            || (stored_body.is_empty() != validated.snapshot.skill_md.is_empty())
        {
            return Err(ext_error("extension_redaction"));
        }
        if !stored_body.is_empty() {
            // The stored rendition must still parse as a strict SKILL.md and
            // keep the frontmatter identity bound to the stored manifest.
            let Ok((frontmatter, _)) = synapbench_extensions::parse_skill_md(&stored_body) else {
                return Err(ext_error("extension_redaction"));
            };
            let version_text = stored_manifest.version.to_string();
            if frontmatter.name != stored_manifest.id
                || frontmatter
                    .version
                    .as_deref()
                    .is_some_and(|version| version != version_text)
            {
                return Err(ext_error("extension_redaction"));
            }
        }
        let manifest_json = canonical_json(&stored_manifest.to_value());

        let now = clock.now_unix_seconds();
        let key = ExtensionKey {
            scope: install_scope,
            extension_id: &manifest.id,
            version: &manifest.version.to_string(),
        };
        let version = manifest.version.to_string();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(existing) = load_install(&tx, owner, &key)? {
            if existing.record.integrity_digest == validated.integrity_digest {
                return Ok(ExtensionInstallOutcome {
                    record: existing.record,
                    already_installed: true,
                });
            }
            return refuse(
                tx,
                owner,
                &existing.record,
                None,
                request.actor,
                now,
                "extension_integrity_conflict",
            );
        }
        tx.execute(
            "INSERT INTO extension_installs
                (install_scope, project_id, extension_id, version, extension_type,
                 integrity_digest, permission_digest, origin_kind, state, manifest_json,
                 instruction_body, file_count, installed_by, installed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'installed_disabled', ?9, ?10, ?11, ?12, ?13)",
            params![
                install_scope.as_str(),
                owner,
                manifest.id,
                version,
                manifest.extension_type.as_str(),
                validated.integrity_digest,
                validated.permission_digest,
                manifest.origin.as_str(),
                manifest_json,
                stored_body,
                files.len() as i64,
                request.actor,
                now,
            ],
        )?;
        let install_seq = tx.last_insert_rowid();
        for file in &files {
            tx.execute(
                "INSERT INTO extension_files (install_seq, path, size_bytes, sha256, kind)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    install_seq,
                    file.path,
                    i64::try_from(file.size).map_err(|_| payload_error())?,
                    file.sha256,
                    file.kind.as_str(),
                ],
            )?;
        }
        insert_audit(
            &tx,
            &AuditEntry {
                project_id: owner,
                install_scope,
                extension_id: &manifest.id,
                version: &version,
                decision: "install",
                reason: "ok",
                scope_kind: "",
                scope_id: "",
                actor: request.actor,
                now,
            },
        )?;
        let record = require_install(&tx, owner, &key)?.record;
        tx.commit()?;
        Ok(ExtensionInstallOutcome {
            record,
            already_installed: false,
        })
    }

    /// Reads one install visible to the calling project (its own project
    /// install or a global install); anything else is `extension_not_found`.
    pub fn get_extension_install(
        &self,
        project_id: &str,
        key: &ExtensionKey<'_>,
    ) -> Result<ExtensionInstallRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        validate_key(key)?;
        Ok(require_install(&self.conn, project_id, key)?.record)
    }

    /// Bounded listing (1..=256) of the installs visible to the project:
    /// its own installs and global installs, ascending by install order.
    pub fn list_extension_installs(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionInstallRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        limit_ok(limit)?;
        let mut installs = visible_installs(&self.conn, project_id)?;
        installs.truncate(limit as usize);
        Ok(installs.into_iter().map(|install| install.record).collect())
    }

    /// Inventory metadata of one visible install (never file content).
    pub fn list_extension_files(
        &self,
        project_id: &str,
        key: &ExtensionKey<'_>,
    ) -> Result<Vec<FileEntry>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        validate_key(key)?;
        let install = require_install(&self.conn, project_id, key)?;
        let mut stmt = self.conn.prepare(
            "SELECT path, size_bytes, sha256, kind FROM extension_files
             WHERE install_seq = ?1 ORDER BY path ASC",
        )?;
        let rows = stmt
            .query_map(params![install.install_seq], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(path, size, sha256, kind)| {
                Ok(FileEntry {
                    path,
                    size: u64::try_from(size).map_err(|_| payload_error())?,
                    sha256,
                    kind: FileKind::from_label(&kind).ok_or_else(payload_error)?,
                })
            })
            .collect()
    }

    /// Records a permission review bound to the install and its exact
    /// permission-set digest. A request is not a grant: the review only makes
    /// activation possible.
    pub fn review_extension_permissions(
        &mut self,
        request: &ExtensionReviewRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionReviewRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_key(&request.key)?;
        validate_actor(request.actor)?;
        validate_approval_ref(request.approval_ref)?;
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "extension_id": request.key.extension_id,
                "version": request.key.version,
                "install_scope": request.key.scope.as_str(),
                "permission_digest": request.permission_digest,
                "approval_ref": request.approval_ref,
                "actor": request.actor,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let install = require_install(&tx, request.project_id, &request.key)?;
        if install.record.state == InstallState::Disabled {
            return refuse(
                tx,
                request.project_id,
                &install.record,
                None,
                request.actor,
                now,
                "extension_install_disabled",
            );
        }
        if request.permission_digest != install.record.permission_digest {
            return refuse(
                tx,
                request.project_id,
                &install.record,
                None,
                request.actor,
                now,
                "extension_review_mismatch",
            );
        }
        if let Some(existing) = load_review(&tx, request.project_id, &install)? {
            return Ok(existing);
        }
        tx.execute(
            "INSERT INTO extension_reviews
                (project_id, install_seq, permission_digest, approval_ref, reviewed_by, reviewed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                request.project_id,
                install.install_seq,
                install.record.permission_digest,
                request.approval_ref,
                request.actor,
                now,
            ],
        )?;
        insert_audit(
            &tx,
            &AuditEntry {
                project_id: request.project_id,
                install_scope: install.record.install_scope,
                extension_id: &install.record.extension_id,
                version: &install.record.version,
                decision: "review",
                reason: "ok",
                scope_kind: "",
                scope_id: "",
                actor: request.actor,
                now,
            },
        )?;
        let record = load_review(&tx, request.project_id, &install)?.ok_or_else(payload_error)?;
        tx.commit()?;
        Ok(record)
    }

    /// Reads the calling project's review of a visible install, if any.
    pub fn get_extension_review(
        &self,
        project_id: &str,
        key: &ExtensionKey<'_>,
    ) -> Result<Option<ExtensionReviewRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        validate_key(key)?;
        let install = require_install(&self.conn, project_id, key)?;
        load_review(&self.conn, project_id, &install)
    }

    /// Activates a declarative skill at one scope of the calling project.
    /// Requires an approval reference and a review matching the install's
    /// permission-set digest; refuses executable types and any scope a
    /// broader restriction already covers.
    pub fn activate_extension(
        &mut self,
        request: &ExtensionActivationRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionActivationRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_key(&request.key)?;
        validate_actor(request.actor)?;
        validate_activation_scope(&request.scope, request.project_id).map_err(pure_error)?;
        if let Some(approval_ref) = request.approval_ref {
            validate_approval_ref(approval_ref)?;
        }
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "extension_id": request.key.extension_id,
                "version": request.key.version,
                "install_scope": request.key.scope.as_str(),
                "scope_kind": request.scope.kind.as_str(),
                "scope_id": request.scope.id,
                "approval_ref": request.approval_ref,
                "actor": request.actor,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let project_id = request.project_id;
        let scope = &request.scope;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let install = require_install(&tx, project_id, &request.key)?;
        let refusal = |tx: Transaction<'_>, label: &'static str| {
            refuse::<ExtensionActivationRecord>(
                tx,
                project_id,
                &install.record,
                Some(scope),
                request.actor,
                now,
                label,
            )
        };
        if install.record.state == InstallState::Disabled {
            return refusal(tx, "extension_install_disabled");
        }
        if !install.record.extension_type.is_activatable() {
            return refusal(tx, "extension_executable_unsupported");
        }
        let Some(approval_ref) = request.approval_ref else {
            return refusal(tx, "extension_activation_unauthorized");
        };
        match load_review(&tx, project_id, &install)? {
            Some(review) if review.permission_digest == install.record.permission_digest => {}
            _ => return refusal(tx, "extension_permission_unreviewed"),
        }
        let rules = install_rules(&tx, project_id, install.install_seq)?;
        if check_activation_allowed(&rules, scope, project_id).is_err() {
            return refusal(tx, "extension_scope_restricted");
        }
        let existing = load_activation(&tx, project_id, &install, scope)?;
        if let Some(existing) = &existing
            && existing.state == ActivationState::Active
        {
            return Ok(existing.clone());
        }
        // Any active version of the same extension id in the project conflicts,
        // whatever scope row it was activated at: two versions of one id must
        // never be active (or exposed) together in the same project.
        let conflicting: bool = tx.query_row(
            "SELECT EXISTS (
                SELECT 1 FROM extension_activations a
                JOIN extension_installs i ON i.install_seq = a.install_seq
                WHERE a.project_id = ?1
                  AND a.state = 'active' AND i.extension_id = ?2 AND a.install_seq <> ?3)",
            params![project_id, install.record.extension_id, install.install_seq,],
            |row| row.get(0),
        )?;
        if conflicting {
            return refusal(tx, "extension_version_conflict");
        }
        if existing.is_some() {
            tx.execute(
                "UPDATE extension_activations
                 SET state = 'active', approval_ref = ?5, updated_by = ?6, updated_at = ?7
                 WHERE project_id = ?1 AND install_seq = ?2 AND scope_kind = ?3 AND scope_id = ?4",
                params![
                    project_id,
                    install.install_seq,
                    scope.kind.as_str(),
                    scope.id,
                    approval_ref,
                    request.actor,
                    now,
                ],
            )?;
        } else {
            tx.execute(
                "INSERT INTO extension_activations
                    (project_id, install_seq, scope_kind, scope_id, state, approval_ref,
                     updated_by, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 'active', ?5, ?6, ?7, ?7)",
                params![
                    project_id,
                    install.install_seq,
                    scope.kind.as_str(),
                    scope.id,
                    approval_ref,
                    request.actor,
                    now,
                ],
            )?;
        }
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope: install.record.install_scope,
                extension_id: &install.record.extension_id,
                version: &install.record.version,
                decision: "activate",
                reason: "ok",
                scope_kind: scope.kind.as_str(),
                scope_id: &scope.id,
                actor: request.actor,
                now,
            },
        )?;
        let record =
            load_activation(&tx, project_id, &install, scope)?.ok_or_else(payload_error)?;
        tx.commit()?;
        Ok(record)
    }

    /// Withdraws the activation at one scope. Idempotent: an already
    /// deactivated or revoked scope is returned unchanged; a scope that never
    /// had an activation is `extension_activation_not_found`.
    pub fn deactivate_extension(
        &mut self,
        change: &ExtensionScopeChange<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionActivationRecord, StorageError> {
        self.change_scope_state(change, ActivationState::Deactivated, clock, redactor)
    }

    /// Records an explicit restriction at one scope. A revoked scope denies
    /// the extension for that scope and everything narrower, cannot be
    /// re-activated in this slice and is idempotent. Revoking a scope that
    /// never had an activation creates the restriction.
    pub fn revoke_extension(
        &mut self,
        change: &ExtensionScopeChange<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionActivationRecord, StorageError> {
        self.change_scope_state(change, ActivationState::Revoked, clock, redactor)
    }

    fn change_scope_state(
        &mut self,
        change: &ExtensionScopeChange<'_>,
        target: ActivationState,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionActivationRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(change.project_id)?;
        validate_key(&change.key)?;
        validate_actor(change.actor)?;
        validate_activation_scope(&change.scope, change.project_id).map_err(pure_error)?;
        redact_unchanged(
            redactor,
            &json!({
                "project_id": change.project_id,
                "extension_id": change.key.extension_id,
                "version": change.key.version,
                "install_scope": change.key.scope.as_str(),
                "scope_kind": change.scope.kind.as_str(),
                "scope_id": change.scope.id,
                "actor": change.actor,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let project_id = change.project_id;
        let scope = &change.scope;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let install = require_install(&tx, project_id, &change.key)?;
        let existing = load_activation(&tx, project_id, &install, scope)?;
        let decision = match target {
            ActivationState::Revoked => "revoke",
            _ => "deactivate",
        };
        match (&existing, target) {
            (Some(row), ActivationState::Revoked) if row.state == ActivationState::Revoked => {
                return Ok(row.clone());
            }
            (Some(row), ActivationState::Deactivated) if row.state != ActivationState::Active => {
                return Ok(row.clone());
            }
            (None, ActivationState::Deactivated) => {
                return Err(ext_error("extension_activation_not_found"));
            }
            _ => {}
        }
        if existing.is_some() {
            tx.execute(
                "UPDATE extension_activations
                 SET state = ?5, updated_by = ?6, updated_at = ?7
                 WHERE project_id = ?1 AND install_seq = ?2 AND scope_kind = ?3 AND scope_id = ?4",
                params![
                    project_id,
                    install.install_seq,
                    scope.kind.as_str(),
                    scope.id,
                    target.as_str(),
                    change.actor,
                    now,
                ],
            )?;
        } else {
            tx.execute(
                "INSERT INTO extension_activations
                    (project_id, install_seq, scope_kind, scope_id, state, approval_ref,
                     updated_by, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?7)",
                params![
                    project_id,
                    install.install_seq,
                    scope.kind.as_str(),
                    scope.id,
                    target.as_str(),
                    change.actor,
                    now,
                ],
            )?;
        }
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope: install.record.install_scope,
                extension_id: &install.record.extension_id,
                version: &install.record.version,
                decision,
                reason: "ok",
                scope_kind: scope.kind.as_str(),
                scope_id: &scope.id,
                actor: change.actor,
                now,
            },
        )?;
        let record =
            load_activation(&tx, project_id, &install, scope)?.ok_or_else(payload_error)?;
        tx.commit()?;
        Ok(record)
    }

    /// Bounded listing (1..=256) of the calling project's activation rows.
    pub fn list_extension_activations(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionActivationRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        limit_ok(limit)?;
        let installs: BTreeMap<i64, InstallRow> = visible_installs(&self.conn, project_id)?
            .into_iter()
            .map(|install| (install.install_seq, install))
            .collect();
        let mut stmt = self.conn.prepare(
            "SELECT install_seq, project_id, scope_kind, scope_id, state, approval_ref,
                    updated_by, created_at, updated_at
             FROM extension_activations WHERE project_id = ?1
             ORDER BY install_seq ASC, scope_kind ASC, scope_id ASC LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![project_id, i64::from(limit)], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    RawActivation {
                        project_id: row.get(1)?,
                        kind: row.get(2)?,
                        id: row.get(3)?,
                        state: row.get(4)?,
                        approval_ref: row.get(5)?,
                        updated_by: row.get(6)?,
                        created_at: row.get(7)?,
                        updated_at: row.get(8)?,
                    },
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(seq, raw)| {
                let install = installs.get(&seq).ok_or_else(payload_error)?;
                decode_activation(&install.record, raw)
            })
            .collect()
    }

    /// Metadata-only lazy catalog for a request context: no bodies, no
    /// manifests, no file inventory; each entry carries its availability for
    /// the context and estimated context overhead. Reads every install
    /// visible to the project (uncapped).
    pub fn list_extension_catalog(
        &self,
        context: &ScopeContext,
        filter: &CatalogFilter,
    ) -> Result<Vec<CatalogEntry>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_context(context)?;
        validate_filter(filter)?;
        Ok(filter_catalog(&candidates(&self.conn, context)?, filter))
    }

    /// Projection of the extensions that may reach model context for the
    /// request: active in scope, relevant, activatable. Empty when nothing is
    /// installed or active.
    pub fn extension_exposure(
        &self,
        context: &ScopeContext,
        filter: &CatalogFilter,
    ) -> Result<ExposureProjection, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_context(context)?;
        validate_filter(filter)?;
        Ok(project_exposure(&candidates(&self.conn, context)?, filter))
    }

    /// Returns the instruction body of an install only when an active,
    /// in-scope activation covers the request context; otherwise
    /// `extension_not_active`. The load is audited without the body.
    pub fn load_extension_instructions(
        &mut self,
        context: &ScopeContext,
        key: &ExtensionKey<'_>,
        actor: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionInstructions, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_context(context)?;
        validate_key(key)?;
        validate_actor(actor)?;
        redact_unchanged(
            redactor,
            &json!({
                "project_id": context.project_id,
                "extension_id": key.extension_id,
                "version": key.version,
                "install_scope": key.scope.as_str(),
                "agent_id": context.agent_id,
                "workflow_id": context.workflow_id,
                "task_id": context.task_id,
                "session_id": context.session_id,
                "request_id": context.request_id,
                "actor": actor,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let project_id = context.project_id.as_str();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let install = require_install(&tx, project_id, key)?;
        let rules = install_rules(&tx, project_id, install.install_seq)?;
        let availability = resolve_availability(&rules, context);
        if availability != Availability::Active
            || install.record.state == InstallState::Disabled
            || !install.record.extension_type.is_activatable()
        {
            return refuse(
                tx,
                project_id,
                &install.record,
                None,
                actor,
                now,
                "extension_not_active",
            );
        }
        let stored: String = tx.query_row(
            "SELECT instruction_body FROM extension_installs WHERE install_seq = ?1",
            params![install.install_seq],
            |row| row.get(0),
        )?;
        let (_, body) = split_skill_md(&stored).map_err(|_| payload_error())?;
        let instructions = body.to_string();
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope: install.record.install_scope,
                extension_id: &install.record.extension_id,
                version: &install.record.version,
                decision: "load",
                reason: "ok",
                scope_kind: "",
                scope_id: "",
                actor,
                now,
            },
        )?;
        tx.commit()?;
        Ok(ExtensionInstructions {
            extension_id: install.record.extension_id,
            version: install.record.version,
            install_scope: install.record.install_scope,
            estimated_tokens: estimate_tokens(instructions.len()),
            instructions,
        })
    }

    /// Bounded ascending audit page of the calling project (1..=256).
    pub fn list_extension_audit(
        &self,
        project_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<ExtensionAuditRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        list_audit(&self.conn, project_id, after_seq, limit)
    }

    /// Bounded ascending audit page of host-level (global install) decisions.
    pub fn list_extension_host_audit(
        &self,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<ExtensionAuditRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        list_audit(&self.conn, "", after_seq, limit)
    }

    /// Deletes one project's extension rows (its installs, inventories,
    /// reviews, activations and audit rows) in one immediate transaction.
    /// Global installs and every other project stay untouched.
    pub fn delete_project_extensions(
        &mut self,
        request: &ExtensionProjectDeletion<'_>,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionDeletionOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_actor(request.actor)?;
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "actor": request.actor,
                "approval_ref": request.approval_ref,
            }),
            "extension_redaction",
        )?;
        let Some(approval_ref) = request.approval_ref else {
            return Err(ext_error("extension_delete_authorization_required"));
        };
        validate_approval_ref(approval_ref)
            .map_err(|_| ext_error("extension_delete_authorization_required"))?;
        let project_id = request.project_id;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed_reviews = tx.execute(
            "DELETE FROM extension_reviews WHERE project_id = ?1",
            params![project_id],
        )?;
        let removed_activations = tx.execute(
            "DELETE FROM extension_activations WHERE project_id = ?1",
            params![project_id],
        )?;
        let removed_files = tx.execute(
            "DELETE FROM extension_files WHERE install_seq IN (
                SELECT install_seq FROM extension_installs
                WHERE install_scope = 'project' AND project_id = ?1)",
            params![project_id],
        )?;
        let removed_installs = tx.execute(
            "DELETE FROM extension_installs WHERE install_scope = 'project' AND project_id = ?1",
            params![project_id],
        )?;
        let removed_audit = tx.execute(
            "DELETE FROM extension_audit WHERE project_id = ?1",
            params![project_id],
        )?;
        tx.commit()?;
        Ok(ExtensionDeletionOutcome {
            project_id: project_id.to_string(),
            removed_installs,
            removed_files,
            removed_reviews,
            removed_activations,
            removed_audit,
        })
    }
}
