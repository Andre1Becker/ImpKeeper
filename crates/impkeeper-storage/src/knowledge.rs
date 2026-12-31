//! WP08 slices 4–5: project-scoped knowledge records with memory kinds,
//! durable preference capture, approval-bound global promotion, sensitive-entry
//! and quarantine review, scope-keyed derived project index storage and opt-out
//! enforcement on index, rebuild and search (boundary, retention and export
//! calls live in `knowledge_boundary`; index/retrieval telemetry lives in
//! `knowledge_telemetry`).
//!
//! Every API is an explicit trusted-host call, is schema-25 gated (failing
//! closed with `knowledge_schema` on older, partial or drifted schemas) and
//! never calls a provider, model, embedding, vector or network. Search is
//! read-only; derived index entries are always rebuilt from authoritative
//! project sources and never modify user-authored knowledge records.

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_knowledge::{
    ExclusionReason, ExperienceDetails, ExperienceOutcome, IndexEntry, IndexEntryKind,
    IndexExclusion, InvalidationRecord, KnowledgeError, KnowledgeFlagRecord, KnowledgeLayer,
    KnowledgeOrigin, KnowledgeRecord, KnowledgeSource, MAX_KNOWLEDGE_APPROVAL_REF_CHARS,
    MAX_KNOWLEDGE_REPETITIONS, MAX_KNOWLEDGE_TOKEN_CHARS, MemoryKind, PreferenceAction,
    PreferenceSignal, ProjectSnapshot, RetentionClass, RootCause, SearchRequest, SearchResponse,
    SemanticScorer, Sensitivity, VerificationStatus, build_project_index, compute_invalidation,
    detect_knowledge_flags, detect_preference, experience_age_expired, experience_source_invalid,
    is_index_reference_token, is_knowledge_token, search_knowledge_with_scorer,
    validate_knowledge_record, validate_project_snapshot,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};

use crate::db::Database;
use crate::error::StorageError;
use crate::orchestrator::table_exists;
use crate::quota::validate_token;

pub const KNOWLEDGE_SCHEMA_REASON: &str = "knowledge_schema";
pub const KNOWLEDGE_TABLES: [&str; 13] = [
    "knowledge_records",
    "project_index_entries",
    "project_index_state",
    "knowledge_exclusions",
    "knowledge_deletion_log",
    "knowledge_preferences",
    "knowledge_promotion_requests",
    "knowledge_review_requests",
    "knowledge_retention_policies",
    "knowledge_boundary_settings",
    "knowledge_export_audit",
    "knowledge_index_telemetry",
    "knowledge_retrieval_telemetry",
];
const KNOWLEDGE_RECORD_COLUMNS: [&str; 21] = [
    "project_id",
    "knowledge_id",
    "layer",
    "scope_id",
    "origin",
    "title",
    "content",
    "verification",
    "confidence_percent",
    "sensitivity",
    "retention",
    "revision",
    "sources",
    "user_authored",
    "created_at",
    "updated_at",
    "expires_at",
    "memory_kind",
    "experience_outcome",
    "experience_root_cause",
    "experience_max_age_seconds",
];
const INDEX_ENTRY_COLUMNS: [&str; 19] = [
    "project_id",
    "entry_id",
    "path",
    "language",
    "kind",
    "symbol_kind",
    "symbol_name",
    "signature",
    "line",
    "imports",
    "content",
    "content_sha256",
    "revision",
    "branch",
    "worktree",
    "pending_edit",
    "is_test",
    "citation",
    "updated_at",
];
const INDEX_STATE_COLUMNS: [&str; 5] =
    ["project_id", "branch", "worktree", "revision", "updated_at"];
const EXCLUSION_COLUMNS: [&str; 6] = [
    "project_id",
    "branch",
    "worktree",
    "path",
    "reason",
    "updated_at",
];
const DELETION_LOG_COLUMNS: [&str; 6] = [
    "project_id",
    "knowledge_id",
    "layer",
    "actor",
    "authorized",
    "deleted_at",
];
const PREFERENCE_COLUMNS: [&str; 11] = [
    "project_id",
    "preference_id",
    "origin",
    "explicit",
    "text",
    "repetitions",
    "status",
    "knowledge_id",
    "promotion_request_id",
    "created_at",
    "updated_at",
];
const PROMOTION_COLUMNS: [&str; 10] = [
    "project_id",
    "request_id",
    "knowledge_id",
    "target_knowledge_id",
    "preference_id",
    "origin",
    "status",
    "approval_ref",
    "created_at",
    "decided_at",
];
const REVIEW_COLUMNS: [&str; 10] = [
    "project_id",
    "review_id",
    "target_kind",
    "knowledge_id",
    "reason",
    "status",
    "decision",
    "actor",
    "created_at",
    "decided_at",
];
const RETENTION_POLICY_COLUMNS: [&str; 5] = [
    "project_id",
    "session_ttl_seconds",
    "task_ttl_seconds",
    "project_ttl_seconds",
    "updated_at",
];
const BOUNDARY_SETTINGS_COLUMNS: [&str; 5] = [
    "project_id",
    "opted_out",
    "analytics_consent",
    "updated_by",
    "updated_at",
];
const EXPORT_AUDIT_COLUMNS: [&str; 7] = [
    "project_id",
    "export_id",
    "kind",
    "actor",
    "record_count",
    "excluded_count",
    "exported_at",
];
const INDEX_TELEMETRY_COLUMNS: [&str; 13] = [
    "project_id",
    "seq",
    "task_id",
    "branch",
    "worktree",
    "action",
    "entry_count",
    "file_count",
    "symbol_count",
    "exclusion_count",
    "invalidation_count",
    "fresh",
    "created_at",
];
const RETRIEVAL_TELEMETRY_COLUMNS: [&str; 21] = [
    "project_id",
    "seq",
    "task_id",
    "query_length",
    "kinds",
    "returned_count",
    "estimated_tokens",
    "token_budget",
    "max_results",
    "skipped_quarantined_count",
    "skipped_global_count",
    "skipped_expired_count",
    "skipped_sensitive_count",
    "skipped_restricted_count",
    "deduplicated_count",
    "budget_exhausted",
    "result_limit_reached",
    "authorized_sensitive",
    "semantic_state",
    "external_requests_issued",
    "created_at",
];
pub const MAX_KNOWLEDGE_LIST: u32 = 64;
pub const MAX_INDEX_SCOPES: usize = 64;
const MAX_KNOWLEDGE_ACTOR_CHARS: usize = 128;

fn knowledge_error(error: KnowledgeError) -> StorageError {
    StorageError::Knowledge(error.label())
}

fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>, StorageError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let columns: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(columns)
}

pub(crate) fn has_knowledge_schema(conn: &Connection) -> Result<bool, StorageError> {
    let mut present = 0usize;
    for table in KNOWLEDGE_TABLES {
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
    if version < 50 {
        return if present == 0 {
            Ok(false)
        } else {
            Err(StorageError::Knowledge(KNOWLEDGE_SCHEMA_REASON))
        };
    }
    if present == 0 {
        return Ok(false);
    }
    if present != KNOWLEDGE_TABLES.len() {
        return Err(StorageError::Knowledge(KNOWLEDGE_SCHEMA_REASON));
    }
    let expected: [(&str, &[&str]); 13] = [
        (KNOWLEDGE_TABLES[0], &KNOWLEDGE_RECORD_COLUMNS),
        (KNOWLEDGE_TABLES[1], &INDEX_ENTRY_COLUMNS),
        (KNOWLEDGE_TABLES[2], &INDEX_STATE_COLUMNS),
        (KNOWLEDGE_TABLES[3], &EXCLUSION_COLUMNS),
        (KNOWLEDGE_TABLES[4], &DELETION_LOG_COLUMNS),
        (KNOWLEDGE_TABLES[5], &PREFERENCE_COLUMNS),
        (KNOWLEDGE_TABLES[6], &PROMOTION_COLUMNS),
        (KNOWLEDGE_TABLES[7], &REVIEW_COLUMNS),
        (KNOWLEDGE_TABLES[8], &RETENTION_POLICY_COLUMNS),
        (KNOWLEDGE_TABLES[9], &BOUNDARY_SETTINGS_COLUMNS),
        (KNOWLEDGE_TABLES[10], &EXPORT_AUDIT_COLUMNS),
        (KNOWLEDGE_TABLES[11], &INDEX_TELEMETRY_COLUMNS),
        (KNOWLEDGE_TABLES[12], &RETRIEVAL_TELEMETRY_COLUMNS),
    ];
    for (table, columns) in expected {
        if table_columns(conn, table)? != columns {
            return Err(StorageError::Knowledge(KNOWLEDGE_SCHEMA_REASON));
        }
    }
    Ok(true)
}

pub(crate) fn require_knowledge_schema(conn: &Connection) -> Result<(), StorageError> {
    if !has_knowledge_schema(conn)? {
        return Err(StorageError::Knowledge(KNOWLEDGE_SCHEMA_REASON));
    }
    Ok(())
}

/// Read-only knowledge schema state for the installation doctor: `true` when
/// the exact schema-50 knowledge tables are present, `false` when none are;
/// the knowledge schema reason on a partial or drifted schema. Never writes.
pub fn schema_state_read_only(conn: &Connection) -> Result<bool, StorageError> {
    has_knowledge_schema(conn)
}

/// Reads the project's explicit opt-out setting; an absent settings row means
/// the project is not opted out. Only call after the schema gate passed.
pub(crate) fn project_opted_out(conn: &Connection, project_id: &str) -> Result<bool, StorageError> {
    let opted_out: Option<i64> = conn
        .query_row(
            "SELECT opted_out FROM knowledge_boundary_settings WHERE project_id = ?1",
            params![project_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(opted_out == Some(1))
}

pub(crate) fn validate_identity_token(
    label: &'static str,
    value: &str,
    max: usize,
) -> Result<(), StorageError> {
    validate_token(label, value, max).map_err(|_| StorageError::Knowledge(label))
}

pub(crate) fn validate_knowledge_identity(
    project_id: &str,
    knowledge_id: &str,
) -> Result<(), StorageError> {
    validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
    validate_identity_token(
        "knowledge_identity",
        knowledge_id,
        MAX_KNOWLEDGE_TOKEN_CHARS,
    )
}

pub(crate) fn redact_unchanged(
    redactor: &dyn PayloadRedactor,
    payload: &Value,
    label: &'static str,
) -> Result<(), StorageError> {
    let redacted = redactor
        .redact(payload)
        .map_err(|_| StorageError::Knowledge(label))?;
    if &redacted != payload {
        return Err(StorageError::Knowledge(label));
    }
    Ok(())
}

pub struct KnowledgeRecordDraft<'a> {
    pub project_id: &'a str,
    pub knowledge_id: &'a str,
    pub layer: KnowledgeLayer,
    pub scope_id: &'a str,
    pub origin: KnowledgeOrigin,
    pub memory_kind: MemoryKind,
    pub title: &'a str,
    pub content: &'a str,
    pub verification: VerificationStatus,
    pub confidence_percent: u8,
    pub sensitivity: Sensitivity,
    pub retention: RetentionClass,
    pub sources: Vec<KnowledgeSource>,
    pub experience: Option<ExperienceDetails>,
    pub user_authored: bool,
    pub expires_at: Option<i64>,
    pub authorized_change: bool,
}

pub struct ExperienceVerification<'a> {
    pub project_id: &'a str,
    pub knowledge_id: &'a str,
    pub decision: &'a str,
    pub evidence: Vec<KnowledgeSource>,
    pub actor: &'a str,
    pub authorized_change: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExperienceDecayOutcome {
    pub project_id: String,
    pub marked_stale: Vec<String>,
    pub source_invalidated: Vec<String>,
    pub age_expired: Vec<String>,
    pub unchanged: usize,
    pub decayed_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeDeletion {
    pub project_id: String,
    pub knowledge_id: String,
    pub layer: KnowledgeLayer,
    pub actor: String,
    pub authorized: bool,
    pub deleted_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexSnapshotOutcome {
    pub project_id: String,
    pub branch: String,
    pub worktree: String,
    pub revision: String,
    pub entry_count: usize,
    pub file_count: usize,
    pub symbol_count: usize,
    pub exclusion_count: usize,
    pub invalidation: Vec<InvalidationRecord>,
    pub unchanged_count: usize,
    pub replaced_stale: usize,
    pub indexed_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebuildOutcome {
    pub project_id: String,
    pub branch: String,
    pub worktree: String,
    pub revision: String,
    pub entry_count: usize,
    pub file_count: usize,
    pub symbol_count: usize,
    pub exclusion_count: usize,
    pub knowledge_records_preserved: usize,
    pub rebuilt_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexScopeState {
    pub project_id: String,
    pub branch: String,
    pub worktree: String,
    pub revision: String,
    pub updated_at: i64,
    pub entry_count: usize,
    pub file_count: usize,
    pub symbol_count: usize,
    pub exclusion_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreshnessOutcome {
    pub project_id: String,
    pub branch: String,
    pub worktree: String,
    pub status: &'static str,
    pub fresh: bool,
    pub invalidation: Vec<InvalidationRecord>,
    pub stale_count: usize,
    pub unchanged_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PruneOutcome {
    pub project_id: String,
    pub branch: String,
    pub worktree: String,
    pub removed_entries: usize,
    pub removed_exclusions: usize,
    pub removed_state: usize,
}

pub struct GlobalPromotionResolution<'a> {
    pub project_id: &'a str,
    pub request_id: &'a str,
    pub decision: &'a str,
    pub approval_ref: Option<&'a str>,
    pub authorized_change: bool,
}

pub struct KnowledgeReviewResolution<'a> {
    pub project_id: &'a str,
    pub review_id: &'a str,
    pub decision: &'a str,
    pub actor: &'a str,
    pub authorized: bool,
}

pub struct PreferenceCapture<'a> {
    pub project_id: &'a str,
    pub preference_id: &'a str,
    pub knowledge_id: &'a str,
    pub title: &'a str,
    pub signal: PreferenceSignal,
    pub action: PreferenceAction,
    pub promotion_request_id: Option<&'a str>,
    pub target_knowledge_id: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreferenceCaptureOutcome {
    pub project_id: String,
    pub preference_id: String,
    pub status: String,
    pub repetitions: u32,
    pub knowledge_id: Option<String>,
    pub promotion_request_id: Option<String>,
    pub wrote_knowledge_record: bool,
    pub knowledge_record: Option<KnowledgeRecord>,
    pub label: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreferenceRow {
    pub project_id: String,
    pub preference_id: String,
    pub origin: KnowledgeOrigin,
    pub explicit: bool,
    pub text: String,
    pub repetitions: u32,
    pub status: String,
    pub knowledge_id: Option<String>,
    pub promotion_request_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromotionRequestRow {
    pub project_id: String,
    pub request_id: String,
    pub knowledge_id: String,
    pub target_knowledge_id: String,
    pub preference_id: Option<String>,
    pub origin: KnowledgeOrigin,
    pub status: String,
    pub approval_ref: Option<String>,
    pub created_at: i64,
    pub decided_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromotionOutcome {
    pub project_id: String,
    pub request_id: String,
    pub status: String,
    pub approved: bool,
    pub global_knowledge_id: Option<String>,
    pub global_record: Option<KnowledgeRecord>,
    pub label: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRequestRow {
    pub project_id: String,
    pub review_id: String,
    pub target_kind: String,
    pub knowledge_id: String,
    pub reason: String,
    pub status: String,
    pub decision: Option<String>,
    pub actor: Option<String>,
    pub created_at: i64,
    pub decided_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewOutcome {
    pub project_id: String,
    pub review_id: String,
    pub target_kind: String,
    pub decision: String,
    pub status: String,
    pub record_deleted: bool,
    pub record: Option<KnowledgeRecord>,
    pub deletion: Option<KnowledgeDeletion>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarantinedRecord {
    pub record: KnowledgeRecord,
    pub reason: &'static str,
}

fn validate_reference_token(label: &'static str, value: &str) -> Result<(), StorageError> {
    if !is_index_reference_token(value, MAX_KNOWLEDGE_TOKEN_CHARS) {
        return Err(StorageError::Knowledge(label));
    }
    Ok(())
}

type KnowledgeRow = (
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
    String,
    i64,
    String,
    i64,
    i64,
    i64,
    Option<i64>,
    String,
    Option<String>,
    Option<String>,
    Option<i64>,
);

type IndexRow = (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i64>,
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    i64,
    String,
);

pub(crate) fn load_record_row(
    conn: &Connection,
    project_id: &str,
    knowledge_id: &str,
) -> Result<Option<KnowledgeRecord>, StorageError> {
    let row: Option<KnowledgeRow> = conn
        .query_row(
            "SELECT project_id, knowledge_id, layer, scope_id, origin, title, content,
                    verification, confidence_percent, sensitivity, retention, revision,
                    sources, user_authored, created_at, updated_at, expires_at, memory_kind,
                    experience_outcome, experience_root_cause, experience_max_age_seconds
             FROM knowledge_records WHERE project_id = ?1 AND knowledge_id = ?2",
            params![project_id, knowledge_id],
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
    row.map(decode_record_row).transpose()
}

pub(crate) fn decode_record_row(row: KnowledgeRow) -> Result<KnowledgeRecord, StorageError> {
    let layer = KnowledgeLayer::parse(&row.2).ok_or(StorageError::Knowledge("knowledge_stored"))?;
    let origin =
        KnowledgeOrigin::parse(&row.4).ok_or(StorageError::Knowledge("knowledge_stored"))?;
    let verification =
        VerificationStatus::parse(&row.7).ok_or(StorageError::Knowledge("knowledge_stored"))?;
    let confidence_percent =
        u8::try_from(row.8).map_err(|_| StorageError::Knowledge("knowledge_stored"))?;
    let sensitivity =
        Sensitivity::parse(&row.9).ok_or(StorageError::Knowledge("knowledge_stored"))?;
    let retention =
        RetentionClass::parse(&row.10).ok_or(StorageError::Knowledge("knowledge_stored"))?;
    let revision =
        u64::try_from(row.11).map_err(|_| StorageError::Knowledge("knowledge_stored"))?;
    let sources: Vec<KnowledgeSource> =
        serde_json::from_str(&row.12).map_err(|_| StorageError::Knowledge("knowledge_stored"))?;
    let memory_kind =
        MemoryKind::parse(&row.17).ok_or(StorageError::Knowledge("knowledge_stored"))?;
    if memory_kind != MemoryKind::Experience
        && (row.18.is_some() || row.19.is_some() || row.20.is_some())
    {
        return Err(StorageError::Knowledge("knowledge_stored"));
    }
    let experience_outcome = match row.18.as_deref() {
        Some(value) => Some(
            ExperienceOutcome::parse(value).ok_or(StorageError::Knowledge("knowledge_stored"))?,
        ),
        None => None,
    };
    let experience_root_cause = match row.19.as_deref() {
        Some(value) => {
            Some(RootCause::parse(value).ok_or(StorageError::Knowledge("knowledge_stored"))?)
        }
        None => None,
    };
    match experience_outcome {
        Some(ExperienceOutcome::RootCause) => {
            if experience_root_cause.is_none() {
                return Err(StorageError::Knowledge("knowledge_stored"));
            }
        }
        Some(_) => {
            if experience_root_cause.is_some() {
                return Err(StorageError::Knowledge("knowledge_stored"));
            }
        }
        None => {
            if experience_root_cause.is_some() {
                return Err(StorageError::Knowledge("knowledge_stored"));
            }
        }
    }
    let experience = match (experience_outcome, row.20) {
        (Some(outcome), Some(max_age_seconds)) => {
            let max_age_seconds = u32::try_from(max_age_seconds)
                .map_err(|_| StorageError::Knowledge("knowledge_stored"))?;
            Some(ExperienceDetails {
                outcome,
                root_cause: experience_root_cause,
                max_age_seconds,
            })
        }
        (None, None) => None,
        _ => return Err(StorageError::Knowledge("knowledge_stored")),
    };
    let record = KnowledgeRecord {
        project_id: row.0,
        knowledge_id: row.1,
        layer,
        scope_id: row.3,
        origin,
        memory_kind,
        title: row.5,
        content: row.6,
        verification,
        confidence_percent,
        sensitivity,
        retention,
        revision,
        sources,
        experience,
        user_authored: row.13 != 0,
        created_at: row.14,
        updated_at: row.15,
        expires_at: row.16,
    };
    if validate_knowledge_record(&record).is_err() {
        // A misplaced global-memory row (layer `global_memory` with a
        // non-global project or scope) is accepted for quarantine handling and
        // never returned by scoped search, but every other field must still be
        // valid; any other invalid stored row fails.
        let misplaced_global = record.layer == KnowledgeLayer::GlobalMemory
            && (record.project_id != "global" || record.scope_id != "global");
        if !misplaced_global {
            return Err(StorageError::Knowledge("knowledge_stored"));
        }
        let normalized = KnowledgeRecord {
            project_id: "global".to_string(),
            scope_id: "global".to_string(),
            ..record.clone()
        };
        if validate_knowledge_record(&normalized).is_err() {
            return Err(StorageError::Knowledge("knowledge_stored"));
        }
    }
    Ok(record)
}

fn load_index_entries_for_scope(
    conn: &Connection,
    project_id: &str,
    branch: &str,
    worktree: &str,
) -> Result<Vec<IndexEntry>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT project_id, entry_id, path, language, kind, symbol_kind, symbol_name,
                signature, line, imports, content, content_sha256, revision, branch,
                worktree, pending_edit, is_test, citation
         FROM project_index_entries
         WHERE project_id = ?1 AND branch = ?2 AND worktree = ?3
         ORDER BY entry_id ASC",
    )?;
    let rows: Vec<IndexRow> = stmt
        .query_map(params![project_id, branch, worktree], |row| {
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
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(decode_index_row).collect()
}

fn load_index_entries_filtered(
    conn: &Connection,
    project_id: &str,
    branch: Option<&str>,
    worktree: Option<&str>,
) -> Result<Vec<IndexEntry>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT project_id, entry_id, path, language, kind, symbol_kind, symbol_name,
                signature, line, imports, content, content_sha256, revision, branch,
                worktree, pending_edit, is_test, citation
         FROM project_index_entries
         WHERE project_id = ?1
           AND (?2 IS NULL OR branch = ?2)
           AND (?3 IS NULL OR worktree = ?3)
         ORDER BY branch ASC, worktree ASC, entry_id ASC",
    )?;
    let rows: Vec<IndexRow> = stmt
        .query_map(params![project_id, branch, worktree], |row| {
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
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(decode_index_row).collect()
}

fn active_index_scope(
    conn: &Connection,
    project_id: &str,
) -> Result<Option<(String, String)>, StorageError> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT branch, worktree FROM project_index_state
             WHERE project_id = ?1
             ORDER BY updated_at DESC, branch ASC, worktree ASC
             LIMIT 1",
            params![project_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(row)
}

fn load_index_entries_active_scope(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<IndexEntry>, StorageError> {
    match active_index_scope(conn, project_id)? {
        Some((branch, worktree)) => {
            load_index_entries_for_scope(conn, project_id, &branch, &worktree)
        }
        None => Ok(Vec::new()),
    }
}

fn decode_index_row(row: IndexRow) -> Result<IndexEntry, StorageError> {
    let stored = || StorageError::Knowledge("knowledge_stored");
    let kind = IndexEntryKind::parse(&row.4).ok_or_else(stored)?;
    let line = match row.8 {
        Some(line) => Some(u32::try_from(line).map_err(|_| stored())?),
        None => None,
    };
    let imports: Vec<String> = serde_json::from_str(&row.9).map_err(|_| stored())?;
    Ok(IndexEntry {
        project_id: row.0,
        entry_id: row.1,
        path: row.2,
        language: row.3,
        kind,
        symbol_kind: row.5,
        symbol_name: row.6,
        signature: row.7,
        line,
        imports,
        content: row.10,
        content_sha256: row.11,
        revision: row.12,
        branch: row.13,
        worktree: row.14,
        pending_edit: row.15 != 0,
        is_test: row.16 != 0,
        citation: row.17,
    })
}

fn insert_index_rows(
    tx: &rusqlite::Transaction<'_>,
    entries: &[IndexEntry],
    exclusions: &[IndexExclusion],
    snapshot: &ProjectSnapshot,
    now: i64,
) -> Result<(), StorageError> {
    {
        let mut stmt = tx.prepare(
            "INSERT INTO project_index_entries
                (project_id, entry_id, path, language, kind, symbol_kind, symbol_name,
                 signature, line, imports, content, content_sha256, revision, branch,
                 worktree, pending_edit, is_test, citation, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                     ?16, ?17, ?18, ?19)",
        )?;
        for entry in entries {
            let imports = serde_json::to_string(&entry.imports)
                .map_err(|_| StorageError::Knowledge("knowledge_input"))?;
            stmt.execute(params![
                entry.project_id,
                entry.entry_id,
                entry.path,
                entry.language,
                entry.kind.as_str(),
                entry.symbol_kind,
                entry.symbol_name,
                entry.signature,
                entry.line.map(i64::from),
                imports,
                entry.content,
                entry.content_sha256,
                entry.revision,
                entry.branch,
                entry.worktree,
                i64::from(entry.pending_edit),
                i64::from(entry.is_test),
                entry.citation,
                now,
            ])?;
        }
    }
    {
        let mut stmt = tx.prepare(
            "INSERT INTO knowledge_exclusions
                (project_id, branch, worktree, path, reason, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for exclusion in exclusions {
            stmt.execute(params![
                snapshot.project_id,
                snapshot.branch,
                snapshot.worktree,
                exclusion.path,
                exclusion.reason.as_str(),
                now
            ])?;
        }
    }
    tx.execute(
        "INSERT INTO project_index_state (project_id, branch, worktree, revision, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(project_id, branch, worktree) DO UPDATE SET
            revision = excluded.revision,
            updated_at = excluded.updated_at",
        params![
            snapshot.project_id,
            snapshot.branch,
            snapshot.worktree,
            snapshot.revision,
            now
        ],
    )?;
    Ok(())
}

fn check_index_redaction(
    redactor: &dyn PayloadRedactor,
    snapshot: &ProjectSnapshot,
    entries: &[IndexEntry],
    exclusions: &[IndexExclusion],
) -> Result<(), StorageError> {
    let metadata = json!({
        "project_id": snapshot.project_id,
        "branch": snapshot.branch,
        "worktree": snapshot.worktree,
        "revision": snapshot.revision,
        "pending_edits": snapshot.pending_edits,
        "explicit_exclusions": snapshot.explicit_exclusions,
    });
    redact_unchanged(redactor, &metadata, "knowledge_redaction")?;
    for exclusion in exclusions {
        let payload = json!({
            "path": exclusion.path,
            "reason": exclusion.reason.as_str(),
        });
        redact_unchanged(redactor, &payload, "knowledge_redaction")?;
    }
    for entry in entries {
        if entry.kind != IndexEntryKind::File {
            continue;
        }
        let payload = json!({
            "path": entry.path,
            "language": entry.language,
            "revision": entry.revision,
            "content": entry.content,
        });
        redact_unchanged(redactor, &payload, "knowledge_redaction")?;
    }
    Ok(())
}

pub(crate) fn load_all_records(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<KnowledgeRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT project_id, knowledge_id, layer, scope_id, origin, title, content,
                verification, confidence_percent, sensitivity, retention, revision,
                sources, user_authored, created_at, updated_at, expires_at, memory_kind,
                experience_outcome, experience_root_cause, experience_max_age_seconds
         FROM knowledge_records
         WHERE project_id = ?1
         ORDER BY knowledge_id ASC",
    )?;
    let rows: Vec<KnowledgeRow> = stmt
        .query_map(params![project_id], |row| {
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
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(decode_record_row).collect()
}

fn count_scope_rows(
    conn: &Connection,
    table: &str,
    project_id: &str,
    branch: &str,
    worktree: &str,
) -> Result<usize, StorageError> {
    let count: i64 = conn.query_row(
        &format!(
            "SELECT COUNT(*) FROM {table}
             WHERE project_id = ?1 AND branch = ?2 AND worktree = ?3"
        ),
        params![project_id, branch, worktree],
        |row| row.get(0),
    )?;
    usize::try_from(count).map_err(|_| StorageError::Knowledge("knowledge_stored"))
}

pub(crate) fn load_index_scope_rows(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<IndexScopeState>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT project_id, branch, worktree, revision, updated_at
         FROM project_index_state
         WHERE project_id = ?1
         ORDER BY branch ASC, worktree ASC
         LIMIT ?2",
    )?;
    let rows: Vec<(String, String, String, String, i64)> = stmt
        .query_map(params![project_id, MAX_INDEX_SCOPES as i64], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut scopes = Vec::with_capacity(rows.len());
    for (id, branch, worktree, revision, updated_at) in rows {
        let entry_count = count_scope_rows(conn, "project_index_entries", &id, &branch, &worktree)?;
        let mut stmt = conn.prepare(
            "SELECT
                 COALESCE(SUM(CASE WHEN kind = 'file' THEN 1 ELSE 0 END), 0),
                 COALESCE(SUM(CASE WHEN kind = 'symbol' THEN 1 ELSE 0 END), 0)
             FROM project_index_entries
             WHERE project_id = ?1 AND branch = ?2 AND worktree = ?3",
        )?;
        let (file_count, symbol_count): (i64, i64) = stmt
            .query_row(params![id, branch, worktree], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
        let exclusion_count =
            count_scope_rows(conn, "knowledge_exclusions", &id, &branch, &worktree)?;
        scopes.push(IndexScopeState {
            project_id: id,
            branch,
            worktree,
            revision,
            updated_at,
            entry_count,
            file_count: usize::try_from(file_count)
                .map_err(|_| StorageError::Knowledge("knowledge_stored"))?,
            symbol_count: usize::try_from(symbol_count)
                .map_err(|_| StorageError::Knowledge("knowledge_stored"))?,
            exclusion_count,
        });
    }
    Ok(scopes)
}

pub(crate) fn load_active_exclusions(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<IndexExclusion>, StorageError> {
    let Some((branch, worktree)) = active_index_scope(conn, project_id)? else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare(
        "SELECT path, reason FROM knowledge_exclusions
         WHERE project_id = ?1 AND branch = ?2 AND worktree = ?3
         ORDER BY path ASC",
    )?;
    let rows: Vec<(String, String)> = stmt
        .query_map(params![project_id, branch, worktree], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(path, reason)| {
            let reason = ExclusionReason::parse(&reason)
                .ok_or(StorageError::Knowledge("knowledge_stored"))?;
            Ok(IndexExclusion { path, reason })
        })
        .collect()
}

fn upsert_review_request_tx(
    tx: &rusqlite::Transaction<'_>,
    project_id: &str,
    review_id: &str,
    target_kind: &str,
    knowledge_id: &str,
    reason: &str,
    now: i64,
) -> Result<(), StorageError> {
    tx.execute(
        "INSERT INTO knowledge_review_requests
            (project_id, review_id, target_kind, knowledge_id, reason, status,
             decision, actor, created_at, decided_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 'pending', NULL, NULL, ?6, NULL)
         ON CONFLICT(project_id, review_id) DO UPDATE SET
            target_kind = excluded.target_kind,
            knowledge_id = excluded.knowledge_id,
            reason = excluded.reason,
            status = 'pending',
            decision = NULL,
            actor = NULL,
            created_at = CASE WHEN knowledge_review_requests.status = 'pending'
                THEN knowledge_review_requests.created_at ELSE excluded.created_at END,
            decided_at = NULL",
        params![
            project_id,
            review_id,
            target_kind,
            knowledge_id,
            reason,
            now
        ],
    )?;
    Ok(())
}

fn upsert_sensitive_review_tx(
    tx: &rusqlite::Transaction<'_>,
    record: &KnowledgeRecord,
    now: i64,
) -> Result<(), StorageError> {
    let reason = match record.sensitivity {
        Sensitivity::Sensitive => "sensitivity_sensitive",
        Sensitivity::Restricted => "sensitivity_restricted",
        _ => return Ok(()),
    };
    upsert_review_request_tx(
        tx,
        &record.project_id,
        &record.knowledge_id,
        "sensitive_entry",
        &record.knowledge_id,
        reason,
        now,
    )
}

fn write_knowledge_record_tx(
    tx: &rusqlite::Transaction<'_>,
    final_record: &KnowledgeRecord,
    authorized_change: bool,
    now: i64,
) -> Result<KnowledgeRecord, StorageError> {
    let existing = load_record_row(tx, &final_record.project_id, &final_record.knowledge_id)?;
    if let Some(existing) = &existing
        && existing.user_authored
        && !authorized_change
    {
        return Err(StorageError::Knowledge(
            "knowledge_change_authorization_required",
        ));
    }
    let (created_at, revision) = match existing {
        Some(existing) => {
            let next = i64::try_from(existing.revision)
                .ok()
                .and_then(|value| value.checked_add(1))
                .ok_or(StorageError::Knowledge("knowledge_input"))?;
            (existing.created_at, next)
        }
        None => (now, 1),
    };
    let sources_text = serde_json::to_string(&final_record.sources)
        .map_err(|_| StorageError::Knowledge("knowledge_input"))?;
    let stored = KnowledgeRecord {
        revision: u64::try_from(revision)
            .map_err(|_| StorageError::Knowledge("knowledge_stored"))?,
        created_at,
        updated_at: now,
        ..final_record.clone()
    };
    tx.execute(
        "INSERT INTO knowledge_records
            (project_id, knowledge_id, layer, scope_id, origin, title, content,
             verification, confidence_percent, sensitivity, retention, revision,
             sources, user_authored, created_at, updated_at, expires_at, memory_kind,
             experience_outcome, experience_root_cause, experience_max_age_seconds)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)
         ON CONFLICT(project_id, knowledge_id) DO UPDATE SET
            layer = excluded.layer,
            scope_id = excluded.scope_id,
            origin = excluded.origin,
            memory_kind = excluded.memory_kind,
            title = excluded.title,
            content = excluded.content,
            verification = excluded.verification,
            confidence_percent = excluded.confidence_percent,
            sensitivity = excluded.sensitivity,
            retention = excluded.retention,
            revision = excluded.revision,
            sources = excluded.sources,
            user_authored = excluded.user_authored,
            updated_at = excluded.updated_at,
            expires_at = excluded.expires_at,
            experience_outcome = excluded.experience_outcome,
            experience_root_cause = excluded.experience_root_cause,
            experience_max_age_seconds = excluded.experience_max_age_seconds",
        params![
            stored.project_id,
            stored.knowledge_id,
            stored.layer.as_str(),
            stored.scope_id,
            stored.origin.as_str(),
            stored.title,
            stored.content,
            stored.verification.as_str(),
            i64::from(stored.confidence_percent),
            stored.sensitivity.as_str(),
            stored.retention.as_str(),
            revision,
            sources_text,
            i64::from(stored.user_authored),
            created_at,
            now,
            stored.expires_at,
            stored.memory_kind.as_str(),
            stored.experience.as_ref().map(|value| value.outcome.as_str()),
            stored
                .experience
                .as_ref()
                .and_then(|value| value.root_cause)
                .map(RootCause::as_str),
            stored
                .experience
                .as_ref()
                .map(|value| i64::from(value.max_age_seconds)),
        ],
    )?;
    upsert_sensitive_review_tx(tx, &stored, now)?;
    Ok(stored)
}

type PreferenceDbRow = (
    String,
    String,
    String,
    i64,
    String,
    i64,
    String,
    Option<String>,
    Option<String>,
    i64,
    i64,
);

fn load_preference_row(
    conn: &Connection,
    project_id: &str,
    preference_id: &str,
) -> Result<Option<PreferenceRow>, StorageError> {
    let row: Option<PreferenceDbRow> = conn
        .query_row(
            "SELECT project_id, preference_id, origin, explicit, text, repetitions,
                    status, knowledge_id, promotion_request_id, created_at, updated_at
             FROM knowledge_preferences
             WHERE project_id = ?1 AND preference_id = ?2",
            params![project_id, preference_id],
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
                ))
            },
        )
        .optional()?;
    row.map(|r| {
        let origin =
            KnowledgeOrigin::parse(&r.2).ok_or(StorageError::Knowledge("knowledge_stored"))?;
        let repetitions =
            u32::try_from(r.5).map_err(|_| StorageError::Knowledge("knowledge_stored"))?;
        Ok(PreferenceRow {
            project_id: r.0,
            preference_id: r.1,
            origin,
            explicit: r.3 != 0,
            text: r.4,
            repetitions,
            status: r.6,
            knowledge_id: r.7,
            promotion_request_id: r.8,
            created_at: r.9,
            updated_at: r.10,
        })
    })
    .transpose()
}

type PromotionDbRow = (
    String,
    String,
    String,
    String,
    Option<String>,
    String,
    String,
    Option<String>,
    i64,
    Option<i64>,
);

fn load_promotion_row(
    conn: &Connection,
    project_id: &str,
    request_id: &str,
) -> Result<Option<PromotionRequestRow>, StorageError> {
    let row: Option<PromotionDbRow> = conn
        .query_row(
            "SELECT project_id, request_id, knowledge_id, target_knowledge_id,
                    preference_id, origin, status, approval_ref, created_at, decided_at
             FROM knowledge_promotion_requests
             WHERE project_id = ?1 AND request_id = ?2",
            params![project_id, request_id],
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
                ))
            },
        )
        .optional()?;
    row.map(|r| {
        let origin =
            KnowledgeOrigin::parse(&r.5).ok_or(StorageError::Knowledge("knowledge_stored"))?;
        Ok(PromotionRequestRow {
            project_id: r.0,
            request_id: r.1,
            knowledge_id: r.2,
            target_knowledge_id: r.3,
            preference_id: r.4,
            origin,
            status: r.6,
            approval_ref: r.7,
            created_at: r.8,
            decided_at: r.9,
        })
    })
    .transpose()
}

fn decode_review_row(row: ReviewDbRow) -> ReviewRequestRow {
    ReviewRequestRow {
        project_id: row.0,
        review_id: row.1,
        target_kind: row.2,
        knowledge_id: row.3,
        reason: row.4,
        status: row.5,
        decision: row.6,
        actor: row.7,
        created_at: row.8,
        decided_at: row.9,
    }
}

type ReviewDbRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    i64,
    Option<i64>,
);

fn load_review_row(
    conn: &Connection,
    project_id: &str,
    review_id: &str,
) -> Result<Option<ReviewRequestRow>, StorageError> {
    let row: Option<ReviewDbRow> = conn
        .query_row(
            "SELECT project_id, review_id, target_kind, knowledge_id, reason,
                    status, decision, actor, created_at, decided_at
             FROM knowledge_review_requests
             WHERE project_id = ?1 AND review_id = ?2",
            params![project_id, review_id],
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
                ))
            },
        )
        .optional()?;
    Ok(row.map(decode_review_row))
}

impl Database {
    pub fn has_knowledge_schema(&self) -> Result<bool, StorageError> {
        has_knowledge_schema(&self.conn)
    }

    /// Stores or replaces one knowledge record after schema, identity, scope,
    /// shape, expiry and fail-closed redaction validation in one immediate
    /// transaction. Replaces preserve `created_at` and bump `revision`.
    pub fn save_knowledge_record(
        &mut self,
        draft: &KnowledgeRecordDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<KnowledgeRecord, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_knowledge_identity(draft.project_id, draft.knowledge_id)?;
        validate_identity_token(
            "knowledge_identity",
            draft.scope_id,
            MAX_KNOWLEDGE_TOKEN_CHARS,
        )?;
        let now = clock.now_unix_seconds();
        let candidate = KnowledgeRecord {
            project_id: draft.project_id.to_string(),
            knowledge_id: draft.knowledge_id.to_string(),
            layer: draft.layer,
            scope_id: draft.scope_id.to_string(),
            origin: draft.origin,
            memory_kind: draft.memory_kind,
            title: draft.title.to_string(),
            content: draft.content.to_string(),
            verification: draft.verification,
            confidence_percent: draft.confidence_percent,
            sensitivity: draft.sensitivity,
            retention: draft.retention,
            revision: 1,
            sources: draft.sources.clone(),
            experience: draft.experience.clone(),
            user_authored: draft.user_authored,
            created_at: now,
            updated_at: now,
            expires_at: draft.expires_at,
        };
        if let Some(expires_at) = draft.expires_at
            && expires_at <= now
        {
            return Err(StorageError::Knowledge("knowledge_expiry"));
        }
        if candidate.memory_kind == MemoryKind::Experience
            && candidate.layer == KnowledgeLayer::GlobalMemory
        {
            return Err(StorageError::Knowledge(
                "knowledge_experience_project_scoped",
            ));
        }
        validate_knowledge_record(&candidate).map_err(knowledge_error)?;
        let payload = json!({
            "project_id": candidate.project_id,
            "knowledge_id": candidate.knowledge_id,
            "layer": candidate.layer.as_str(),
            "scope_id": candidate.scope_id,
            "origin": candidate.origin.as_str(),
            "memory_kind": candidate.memory_kind.as_str(),
            "verification": candidate.verification.as_str(),
            "sensitivity": candidate.sensitivity.as_str(),
            "retention": candidate.retention.as_str(),
            "user_authored": candidate.user_authored,
            "confidence_percent": candidate.confidence_percent,
            "revision": candidate.revision,
            "title": candidate.title,
            "content": candidate.content,
            "sources": candidate.sources,
            "experience_outcome": candidate
                .experience
                .as_ref()
                .map(|value| value.outcome.as_str()),
            "experience_root_cause": candidate
                .experience
                .as_ref()
                .and_then(|value| value.root_cause)
                .map(RootCause::as_str),
            "experience_max_age_seconds": candidate
                .experience
                .as_ref()
                .map(|value| i64::from(value.max_age_seconds)),
        });
        let redacted = redactor
            .redact(&payload)
            .map_err(|_| StorageError::Knowledge("knowledge_redaction"))?;
        let object = redacted
            .as_object()
            .ok_or(StorageError::Knowledge("knowledge_redaction"))?;
        for key in [
            "project_id",
            "knowledge_id",
            "layer",
            "scope_id",
            "origin",
            "memory_kind",
            "verification",
            "sensitivity",
            "retention",
            "user_authored",
            "confidence_percent",
            "revision",
            "experience_outcome",
            "experience_root_cause",
            "experience_max_age_seconds",
        ] {
            if object.get(key) != payload.get(key) {
                return Err(StorageError::Knowledge("knowledge_redaction"));
            }
        }
        let title = object
            .get("title")
            .and_then(Value::as_str)
            .ok_or(StorageError::Knowledge("knowledge_redaction"))?
            .to_string();
        let content = object
            .get("content")
            .and_then(Value::as_str)
            .ok_or(StorageError::Knowledge("knowledge_redaction"))?
            .to_string();
        let sources: Vec<KnowledgeSource> = serde_json::from_value(
            object
                .get("sources")
                .cloned()
                .ok_or(StorageError::Knowledge("knowledge_redaction"))?,
        )
        .map_err(|_| StorageError::Knowledge("knowledge_redaction"))?;
        let final_record = KnowledgeRecord {
            title,
            content,
            sources,
            ..candidate.clone()
        };
        validate_knowledge_record(&final_record)
            .map_err(|_| StorageError::Knowledge("knowledge_redaction"))?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let stored = write_knowledge_record_tx(&tx, &final_record, draft.authorized_change, now)?;
        tx.commit()?;
        Ok(stored)
    }

    pub fn get_knowledge_record(
        &self,
        project_id: &str,
        knowledge_id: &str,
    ) -> Result<KnowledgeRecord, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_knowledge_identity(project_id, knowledge_id)?;
        load_record_row(&self.conn, project_id, knowledge_id)?
            .ok_or(StorageError::Knowledge("knowledge_not_found"))
    }

    pub fn list_knowledge_records(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<KnowledgeRecord>, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
        if !(1..=MAX_KNOWLEDGE_LIST).contains(&limit) {
            return Err(StorageError::Knowledge("knowledge_input"));
        }
        let mut stmt = self.conn.prepare(
            "SELECT project_id, knowledge_id, layer, scope_id, origin, title, content,
                    verification, confidence_percent, sensitivity, retention, revision,
                    sources, user_authored, created_at, updated_at, expires_at, memory_kind,
                    experience_outcome, experience_root_cause, experience_max_age_seconds
             FROM knowledge_records
             WHERE project_id = ?1
             ORDER BY knowledge_id ASC
             LIMIT ?2",
        )?;
        let rows: Vec<KnowledgeRow> = stmt
            .query_map(params![project_id, i64::from(limit)], |row| {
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
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter().map(decode_record_row).collect()
    }

    /// Deletes one knowledge record only when authorization is granted for
    /// user-authored knowledge, appends the deletion log row and never
    /// changes derived index entries or another project's records.
    pub fn delete_knowledge_record(
        &mut self,
        project_id: &str,
        knowledge_id: &str,
        actor: &str,
        authorized: bool,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<KnowledgeDeletion, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_knowledge_identity(project_id, knowledge_id)?;
        validate_identity_token("knowledge_identity", actor, MAX_KNOWLEDGE_ACTOR_CHARS)?;
        let record = load_record_row(&self.conn, project_id, knowledge_id)?
            .ok_or(StorageError::Knowledge("knowledge_not_found"))?;
        let identity_payload = json!({
            "project_id": project_id,
            "knowledge_id": knowledge_id,
            "actor": actor,
        });
        redact_unchanged(redactor, &identity_payload, "knowledge_redaction")?;
        impkeeper_knowledge::check_knowledge_change_authorized(&record, authorized)
            .map_err(knowledge_error)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM knowledge_records WHERE project_id = ?1 AND knowledge_id = ?2",
            params![project_id, knowledge_id],
        )?;
        tx.execute(
            "INSERT INTO knowledge_deletion_log
                (project_id, knowledge_id, layer, actor, authorized, deleted_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                project_id,
                knowledge_id,
                record.layer.as_str(),
                actor,
                i64::from(authorized),
                now
            ],
        )?;
        tx.execute(
            "UPDATE knowledge_review_requests
             SET status = 'closed',
                 decision = CASE WHEN target_kind = 'sensitive_entry'
                    THEN 'delete_entry' ELSE 'deleted_misplaced' END,
                 actor = ?1,
                 decided_at = ?2
             WHERE project_id = ?3 AND review_id = ?4 AND status = 'pending'",
            params![actor, now, project_id, knowledge_id],
        )?;
        tx.commit()?;
        Ok(KnowledgeDeletion {
            project_id: project_id.to_string(),
            knowledge_id: knowledge_id.to_string(),
            layer: record.layer,
            actor: actor.to_string(),
            authorized,
            deleted_at: now,
        })
    }

    /// Verifies or contradicts an experience record with bounded evidence
    /// references, storing the new status and replacing the evidence in one
    /// immediate transaction. Leaves the record and evidence unchanged on any
    /// refusal.
    pub fn resolve_experience_verification(
        &mut self,
        verification: &ExperienceVerification<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<KnowledgeRecord, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_knowledge_identity(verification.project_id, verification.knowledge_id)?;
        validate_identity_token(
            "knowledge_identity",
            verification.actor,
            MAX_KNOWLEDGE_ACTOR_CHARS,
        )?;
        let status = match verification.decision {
            "verify" => VerificationStatus::Verified,
            "contradict" => VerificationStatus::Contradicted,
            _ => return Err(StorageError::Knowledge("knowledge_input")),
        };
        let record = load_record_row(
            &self.conn,
            verification.project_id,
            verification.knowledge_id,
        )?
        .ok_or(StorageError::Knowledge("knowledge_not_found"))?;
        if record.memory_kind != MemoryKind::Experience {
            return Err(StorageError::Knowledge("knowledge_experience_required"));
        }
        if verification.evidence.is_empty() {
            return Err(StorageError::Knowledge("knowledge_input"));
        }
        let now = clock.now_unix_seconds();
        let candidate = KnowledgeRecord {
            verification: status,
            sources: verification.evidence.clone(),
            updated_at: now,
            ..record.clone()
        };
        validate_knowledge_record(&candidate).map_err(knowledge_error)?;
        if record.user_authored && !verification.authorized_change {
            return Err(StorageError::Knowledge(
                "knowledge_change_authorization_required",
            ));
        }
        let payload = json!({
            "project_id": candidate.project_id,
            "knowledge_id": candidate.knowledge_id,
            "decision": verification.decision,
            "verification": candidate.verification.as_str(),
            "memory_kind": candidate.memory_kind.as_str(),
            "actor": verification.actor,
            "title": candidate.title,
            "content": candidate.content,
            "sources": candidate.sources,
        });
        let redacted = redactor
            .redact(&payload)
            .map_err(|_| StorageError::Knowledge("knowledge_redaction"))?;
        let object = redacted
            .as_object()
            .ok_or(StorageError::Knowledge("knowledge_redaction"))?;
        for key in [
            "project_id",
            "knowledge_id",
            "decision",
            "verification",
            "memory_kind",
            "actor",
        ] {
            if object.get(key) != payload.get(key) {
                return Err(StorageError::Knowledge("knowledge_redaction"));
            }
        }
        let title = object
            .get("title")
            .and_then(Value::as_str)
            .ok_or(StorageError::Knowledge("knowledge_redaction"))?
            .to_string();
        let content = object
            .get("content")
            .and_then(Value::as_str)
            .ok_or(StorageError::Knowledge("knowledge_redaction"))?
            .to_string();
        let sources: Vec<KnowledgeSource> = serde_json::from_value(
            object
                .get("sources")
                .cloned()
                .ok_or(StorageError::Knowledge("knowledge_redaction"))?,
        )
        .map_err(|_| StorageError::Knowledge("knowledge_redaction"))?;
        let final_record = KnowledgeRecord {
            title,
            content,
            sources,
            ..candidate
        };
        validate_knowledge_record(&final_record)
            .map_err(|_| StorageError::Knowledge("knowledge_redaction"))?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let stored =
            write_knowledge_record_tx(&tx, &final_record, verification.authorized_change, now)?;
        tx.commit()?;
        Ok(stored)
    }

    /// Marks verified experience records `stale` when a referenced source
    /// revision changed or is absent from the active index scope, or when the
    /// injected clock reaches the record's bounded configured maximum age.
    /// Leaves valid verified experience, other kinds, other projects and
    /// `global` untouched.
    pub fn apply_experience_decay(
        &mut self,
        project_id: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExperienceDecayOutcome, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
        if project_id == "global" {
            return Err(StorageError::Knowledge("knowledge_identity"));
        }
        redact_unchanged(
            redactor,
            &json!({ "project_id": project_id }),
            "knowledge_redaction",
        )?;
        let entries = load_index_entries_active_scope(&self.conn, project_id)?;
        let records = load_all_records(&self.conn, project_id)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut marked_stale = Vec::new();
        let mut source_invalidated = Vec::new();
        let mut age_expired = Vec::new();
        let mut unchanged = 0usize;
        for record in &records {
            if record.memory_kind != MemoryKind::Experience
                || record.verification != VerificationStatus::Verified
            {
                continue;
            }
            let source_invalid = experience_source_invalid(record, &entries);
            let expired = experience_age_expired(record, now);
            if !source_invalid && !expired {
                unchanged += 1;
                continue;
            }
            tx.execute(
                "UPDATE knowledge_records
                 SET verification = 'stale', revision = revision + 1, updated_at = ?1
                 WHERE project_id = ?2 AND knowledge_id = ?3",
                params![now, project_id, record.knowledge_id],
            )?;
            if source_invalid {
                source_invalidated.push(record.knowledge_id.clone());
            } else {
                age_expired.push(record.knowledge_id.clone());
            }
            marked_stale.push(record.knowledge_id.clone());
        }
        tx.commit()?;
        marked_stale.sort();
        source_invalidated.sort();
        age_expired.sort();
        Ok(ExperienceDecayOutcome {
            project_id: project_id.to_string(),
            marked_stale,
            source_invalidated,
            age_expired,
            unchanged,
            decayed_at: now,
        })
    }

    /// Incrementally reconciles the derived project index against an
    /// authoritative snapshot. Excluded content is never stored; included
    /// index content is redaction-checked fail-closed before any write.
    /// Knowledge records are never modified.
    pub fn index_project_snapshot(
        &mut self,
        snapshot: &ProjectSnapshot,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<IndexSnapshotOutcome, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_identity_token(
            "knowledge_identity",
            &snapshot.project_id,
            MAX_KNOWLEDGE_TOKEN_CHARS,
        )?;
        if project_opted_out(&self.conn, &snapshot.project_id)? {
            return Err(StorageError::Knowledge("knowledge_project_opted_out"));
        }
        let build = build_project_index(snapshot).map_err(knowledge_error)?;
        check_index_redaction(redactor, snapshot, &build.entries, &build.exclusions)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous = load_index_entries_for_scope(
            &tx,
            &snapshot.project_id,
            &snapshot.branch,
            &snapshot.worktree,
        )?;
        let invalidation = compute_invalidation(&previous, snapshot).map_err(knowledge_error)?;
        tx.execute(
            "DELETE FROM project_index_entries
             WHERE project_id = ?1 AND branch = ?2 AND worktree = ?3",
            params![snapshot.project_id, snapshot.branch, snapshot.worktree],
        )?;
        tx.execute(
            "DELETE FROM knowledge_exclusions
             WHERE project_id = ?1 AND branch = ?2 AND worktree = ?3",
            params![snapshot.project_id, snapshot.branch, snapshot.worktree],
        )?;
        insert_index_rows(&tx, &build.entries, &build.exclusions, snapshot, now)?;
        tx.commit()?;
        let file_count = build
            .entries
            .iter()
            .filter(|entry| entry.kind == IndexEntryKind::File)
            .count();
        let symbol_count = build.entries.len() - file_count;
        Ok(IndexSnapshotOutcome {
            project_id: snapshot.project_id.clone(),
            branch: snapshot.branch.clone(),
            worktree: snapshot.worktree.clone(),
            revision: snapshot.revision.clone(),
            entry_count: build.entries.len(),
            file_count,
            symbol_count,
            exclusion_count: build.exclusions.len(),
            invalidation: invalidation.records,
            unchanged_count: invalidation.unchanged_count,
            replaced_stale: invalidation.replaced_stale,
            indexed_at: now,
        })
    }

    /// Rebuilds only the derived index and exclusion state from authoritative
    /// project sources, preserving every stored knowledge record untouched.
    pub fn rebuild_project_index(
        &mut self,
        snapshot: &ProjectSnapshot,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<RebuildOutcome, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_identity_token(
            "knowledge_identity",
            &snapshot.project_id,
            MAX_KNOWLEDGE_TOKEN_CHARS,
        )?;
        if project_opted_out(&self.conn, &snapshot.project_id)? {
            return Err(StorageError::Knowledge("knowledge_project_opted_out"));
        }
        let build = build_project_index(snapshot).map_err(knowledge_error)?;
        check_index_redaction(redactor, snapshot, &build.entries, &build.exclusions)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before = load_all_records(&tx, &snapshot.project_id)?;
        tx.execute(
            "DELETE FROM project_index_entries
             WHERE project_id = ?1 AND branch = ?2 AND worktree = ?3",
            params![snapshot.project_id, snapshot.branch, snapshot.worktree],
        )?;
        tx.execute(
            "DELETE FROM knowledge_exclusions
             WHERE project_id = ?1 AND branch = ?2 AND worktree = ?3",
            params![snapshot.project_id, snapshot.branch, snapshot.worktree],
        )?;
        insert_index_rows(&tx, &build.entries, &build.exclusions, snapshot, now)?;
        let after = load_all_records(&tx, &snapshot.project_id)?;
        if before != after {
            return Err(StorageError::Knowledge("knowledge_rebuild_integrity"));
        }
        tx.commit()?;
        let file_count = build
            .entries
            .iter()
            .filter(|entry| entry.kind == IndexEntryKind::File)
            .count();
        let symbol_count = build.entries.len() - file_count;
        Ok(RebuildOutcome {
            project_id: snapshot.project_id.clone(),
            branch: snapshot.branch.clone(),
            worktree: snapshot.worktree.clone(),
            revision: snapshot.revision.clone(),
            entry_count: build.entries.len(),
            file_count,
            symbol_count,
            exclusion_count: build.exclusions.len(),
            knowledge_records_preserved: after.len(),
            rebuilt_at: now,
        })
    }

    /// Lists bounded deterministic index scopes for one project ordered by
    /// branch then worktree, with entry, file, symbol and exclusion counts.
    pub fn list_index_scopes(
        &self,
        project_id: &str,
    ) -> Result<Vec<IndexScopeState>, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
        load_index_scope_rows(&self.conn, project_id)
    }

    /// Read-only on-demand freshness check of one snapshot's scope against the
    /// stored index. Returns `fresh`, `stale` with invalidation records, or
    /// `index_missing` for an unindexed scope without writing anything.
    pub fn index_freshness(
        &self,
        snapshot: &ProjectSnapshot,
    ) -> Result<FreshnessOutcome, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_identity_token(
            "knowledge_identity",
            &snapshot.project_id,
            MAX_KNOWLEDGE_TOKEN_CHARS,
        )?;
        validate_project_snapshot(snapshot).map_err(knowledge_error)?;
        let exists: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM project_index_state
                 WHERE project_id = ?1 AND branch = ?2 AND worktree = ?3",
                params![snapshot.project_id, snapshot.branch, snapshot.worktree],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Ok(FreshnessOutcome {
                project_id: snapshot.project_id.clone(),
                branch: snapshot.branch.clone(),
                worktree: snapshot.worktree.clone(),
                status: "index_missing",
                fresh: false,
                invalidation: Vec::new(),
                stale_count: 0,
                unchanged_count: 0,
            });
        }
        let previous = load_index_entries_for_scope(
            &self.conn,
            &snapshot.project_id,
            &snapshot.branch,
            &snapshot.worktree,
        )?;
        let set = compute_invalidation(&previous, snapshot).map_err(knowledge_error)?;
        let fresh = set.records.is_empty();
        Ok(FreshnessOutcome {
            project_id: snapshot.project_id.clone(),
            branch: snapshot.branch.clone(),
            worktree: snapshot.worktree.clone(),
            status: if fresh { "fresh" } else { "stale" },
            fresh,
            stale_count: set.records.len(),
            invalidation: set.records,
            unchanged_count: set.unchanged_count,
        })
    }

    /// Removes one scope's derived index entries, exclusions and state in one
    /// immediate transaction. Knowledge records and other scopes stay
    /// untouched; an absent scope fails with `knowledge_scope_not_found`.
    pub fn prune_index_scope(
        &mut self,
        project_id: &str,
        branch: &str,
        worktree: &str,
    ) -> Result<PruneOutcome, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
        validate_reference_token("knowledge_identity", branch)?;
        validate_reference_token("knowledge_identity", worktree)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM project_index_state
                 WHERE project_id = ?1 AND branch = ?2 AND worktree = ?3",
                params![project_id, branch, worktree],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Err(StorageError::Knowledge("knowledge_scope_not_found"));
        }
        let removed_entries = tx.execute(
            "DELETE FROM project_index_entries
             WHERE project_id = ?1 AND branch = ?2 AND worktree = ?3",
            params![project_id, branch, worktree],
        )?;
        let removed_exclusions = tx.execute(
            "DELETE FROM knowledge_exclusions
             WHERE project_id = ?1 AND branch = ?2 AND worktree = ?3",
            params![project_id, branch, worktree],
        )?;
        let removed_state = tx.execute(
            "DELETE FROM project_index_state
             WHERE project_id = ?1 AND branch = ?2 AND worktree = ?3",
            params![project_id, branch, worktree],
        )?;
        tx.commit()?;
        Ok(PruneOutcome {
            project_id: project_id.to_string(),
            branch: branch.to_string(),
            worktree: worktree.to_string(),
            removed_entries,
            removed_exclusions,
            removed_state,
        })
    }

    /// Read-only scope-before-search retrieval over the project's stored index
    /// and knowledge records. Other projects' rows are never loaded, the
    /// optional semantic mode stays local and zero external requests are
    /// issued.
    pub fn search_project_knowledge(
        &self,
        request: &SearchRequest,
        changed_paths: &[String],
    ) -> Result<SearchResponse, StorageError> {
        self.search_project_knowledge_with_scorer(request, changed_paths, None)
    }

    /// Same scope-before-search retrieval with an optional injected
    /// deterministic semantic scorer. When neither branch nor worktree is
    /// requested, only the most recently indexed scope is searched (ties
    /// broken by branch then worktree ascending).
    pub fn search_project_knowledge_with_scorer(
        &self,
        request: &SearchRequest,
        changed_paths: &[String],
        semantic_scorer: Option<&dyn SemanticScorer>,
    ) -> Result<SearchResponse, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_identity_token(
            "knowledge_identity",
            &request.scope.project_id,
            MAX_KNOWLEDGE_TOKEN_CHARS,
        )?;
        if project_opted_out(&self.conn, &request.scope.project_id)? {
            return Err(StorageError::Knowledge("knowledge_project_opted_out"));
        }
        let branch = request.metadata.branch.as_deref();
        let worktree = request.metadata.worktree.as_deref();
        for value in [branch, worktree].into_iter().flatten() {
            if !is_index_reference_token(value, MAX_KNOWLEDGE_TOKEN_CHARS) {
                return Err(StorageError::Knowledge("knowledge_input"));
            }
        }
        let entries = if branch.is_some() || worktree.is_some() {
            load_index_entries_filtered(&self.conn, &request.scope.project_id, branch, worktree)?
        } else {
            load_index_entries_active_scope(&self.conn, &request.scope.project_id)?
        };
        let mut records = load_all_records(&self.conn, &request.scope.project_id)?;
        if request.include_global_memory {
            let mut global = load_all_records(&self.conn, "global")?;
            records.append(&mut global);
        }
        search_knowledge_with_scorer(&entries, &records, request, changed_paths, semantic_scorer)
            .map_err(knowledge_error)
    }

    /// Deterministic provenance/staleness/duplicate/conflict/broken-reference
    /// flags for one project's records against its current index paths.
    pub fn knowledge_flags(
        &self,
        project_id: &str,
    ) -> Result<Vec<KnowledgeFlagRecord>, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
        let records = load_all_records(&self.conn, project_id)?;
        let entries = load_index_entries_active_scope(&self.conn, project_id)?;
        let indexed_paths: Vec<String> = entries
            .into_iter()
            .filter(|entry| entry.kind == IndexEntryKind::File)
            .map(|entry| entry.path)
            .collect();
        Ok(detect_knowledge_flags(&records, &indexed_paths))
    }

    pub fn list_knowledge_exclusions(
        &self,
        project_id: &str,
    ) -> Result<Vec<IndexExclusion>, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
        load_active_exclusions(&self.conn, project_id)
    }

    /// Captures one reusable preference signal through the fixed three-action
    /// flow. Ignore writes only the preference row, Save for this project
    /// writes a project-scoped preference record, Save globally writes that
    /// record plus a pending approval-bound promotion request. Repetition
    /// increments the counter and never changes scope or auto-promotes.
    pub fn capture_preference(
        &mut self,
        capture: &PreferenceCapture<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<PreferenceCaptureOutcome, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_knowledge_identity(capture.project_id, capture.preference_id)?;
        validate_identity_token(
            "knowledge_identity",
            capture.knowledge_id,
            MAX_KNOWLEDGE_TOKEN_CHARS,
        )?;
        let save_global = capture.action == PreferenceAction::SaveGlobally;
        match (
            save_global,
            capture.promotion_request_id,
            capture.target_knowledge_id,
        ) {
            (true, Some(request_id), Some(target_id)) => {
                validate_identity_token(
                    "knowledge_identity",
                    request_id,
                    MAX_KNOWLEDGE_TOKEN_CHARS,
                )?;
                validate_identity_token(
                    "knowledge_identity",
                    target_id,
                    MAX_KNOWLEDGE_TOKEN_CHARS,
                )?;
            }
            (true, _, _) | (false, Some(_), _) | (false, _, Some(_)) => {
                return Err(StorageError::Knowledge("knowledge_input"));
            }
            (false, None, None) => {}
        }
        let decision = detect_preference(&capture.signal).map_err(knowledge_error)?;
        if !decision.detected || capture.signal.repetitions == 0 {
            return Err(StorageError::Knowledge("knowledge_input"));
        }
        let now = clock.now_unix_seconds();
        let input_origin = if capture.signal.explicit {
            KnowledgeOrigin::Explicit
        } else {
            KnowledgeOrigin::Inferred
        };
        let scope_id = format!("project:{}", capture.project_id);
        let build_candidate = |title: &str, text: &str| KnowledgeRecord {
            project_id: capture.project_id.to_string(),
            knowledge_id: capture.knowledge_id.to_string(),
            layer: KnowledgeLayer::ProjectKnowledge,
            scope_id: scope_id.clone(),
            origin: input_origin,
            memory_kind: MemoryKind::Preference,
            title: title.to_string(),
            content: text.to_string(),
            verification: VerificationStatus::Unverified,
            confidence_percent: if input_origin == KnowledgeOrigin::Explicit {
                100
            } else {
                50
            },
            sensitivity: Sensitivity::Internal,
            retention: RetentionClass::Project,
            revision: 1,
            sources: Vec::new(),
            experience: None,
            user_authored: input_origin == KnowledgeOrigin::Explicit,
            created_at: now,
            updated_at: now,
            expires_at: None,
        };
        // Validate the unredacted input first so invalid fields report
        // knowledge_input instead of being masked by a redaction change.
        validate_knowledge_record(&build_candidate(capture.title, &capture.signal.text))
            .map_err(knowledge_error)?;
        let payload = json!({
            "project_id": capture.project_id,
            "preference_id": capture.preference_id,
            "knowledge_id": capture.knowledge_id,
            "title": capture.title,
            "text": capture.signal.text.as_str(),
            "action": capture.action.as_str(),
            "explicit": capture.signal.explicit,
            "repetitions": capture.signal.repetitions,
            "origin": input_origin.as_str(),
            "promotion_request_id": capture.promotion_request_id,
            "target_knowledge_id": capture.target_knowledge_id,
        });
        let redacted = redactor
            .redact(&payload)
            .map_err(|_| StorageError::Knowledge("knowledge_redaction"))?;
        let object = redacted
            .as_object()
            .ok_or(StorageError::Knowledge("knowledge_redaction"))?;
        for key in [
            "project_id",
            "preference_id",
            "knowledge_id",
            "action",
            "explicit",
            "repetitions",
            "origin",
            "promotion_request_id",
            "target_knowledge_id",
        ] {
            if object.get(key) != payload.get(key) {
                return Err(StorageError::Knowledge("knowledge_redaction"));
            }
        }
        let title = object
            .get("title")
            .and_then(Value::as_str)
            .ok_or(StorageError::Knowledge("knowledge_redaction"))?
            .to_string();
        let text = object
            .get("text")
            .and_then(Value::as_str)
            .ok_or(StorageError::Knowledge("knowledge_redaction"))?
            .to_string();
        let text_changed = object.get("title") != payload.get("title")
            || object.get("text") != payload.get("text");
        let candidate = build_candidate(&title, &text);
        if validate_knowledge_record(&candidate).is_err() {
            return Err(StorageError::Knowledge(if text_changed {
                "knowledge_redaction"
            } else {
                "knowledge_input"
            }));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = load_preference_row(&tx, capture.project_id, capture.preference_id)?;
        let stored_repetitions = match &existing {
            Some(row) => row
                .repetitions
                .checked_add(capture.signal.repetitions)
                .filter(|value| *value <= MAX_KNOWLEDGE_REPETITIONS)
                .ok_or(StorageError::Knowledge("knowledge_input"))?,
            None => capture.signal.repetitions,
        };
        let stored_origin = match &existing {
            Some(row) if row.origin == KnowledgeOrigin::Explicit => KnowledgeOrigin::Explicit,
            _ => input_origin,
        };
        let explicit = stored_origin == KnowledgeOrigin::Explicit;
        let status;
        let mut wrote_record = false;
        let mut stored_record: Option<KnowledgeRecord> = None;
        let knowledge_out: Option<String>;
        let promotion_out: Option<String>;
        match capture.action {
            PreferenceAction::Ignore => {
                status = match &existing {
                    Some(row) if row.knowledge_id.is_some() && row.status != "ignored" => {
                        row.status.clone()
                    }
                    _ => "ignored".to_string(),
                };
                knowledge_out = existing.as_ref().and_then(|row| row.knowledge_id.clone());
                promotion_out = existing
                    .as_ref()
                    .and_then(|row| row.promotion_request_id.clone());
            }
            PreferenceAction::SaveForProject | PreferenceAction::SaveGlobally => {
                let existing_record =
                    load_record_row(&tx, capture.project_id, capture.knowledge_id)?;
                let linked = existing
                    .as_ref()
                    .is_some_and(|row| row.knowledge_id.as_deref() == Some(capture.knowledge_id));
                if let Some(record) = &existing_record
                    && record.user_authored
                    && !linked
                {
                    return Err(StorageError::Knowledge(
                        "knowledge_change_authorization_required",
                    ));
                }
                let adjusted = KnowledgeRecord {
                    origin: stored_origin,
                    confidence_percent: if explicit { 100 } else { 50 },
                    user_authored: explicit,
                    ..candidate
                };
                validate_knowledge_record(&adjusted)
                    .map_err(|_| StorageError::Knowledge("knowledge_input"))?;
                let stored = write_knowledge_record_tx(&tx, &adjusted, true, now)?;
                stored_record = Some(stored);
                wrote_record = true;
                knowledge_out = Some(capture.knowledge_id.to_string());
                if capture.action == PreferenceAction::SaveForProject {
                    status = match &existing {
                        Some(row) if row.status == "pending_global_promotion" => {
                            "pending_global_promotion".to_string()
                        }
                        _ => "saved_for_project".to_string(),
                    };
                    promotion_out = existing
                        .as_ref()
                        .and_then(|row| row.promotion_request_id.clone());
                } else {
                    let request_id = capture
                        .promotion_request_id
                        .ok_or(StorageError::Knowledge("knowledge_input"))?;
                    let target_id = capture
                        .target_knowledge_id
                        .ok_or(StorageError::Knowledge("knowledge_input"))?;
                    let existing_request = load_promotion_row(&tx, capture.project_id, request_id)?;
                    match existing_request {
                        Some(request) => {
                            if request.knowledge_id != capture.knowledge_id
                                || request.target_knowledge_id != target_id
                                || request.preference_id.as_deref() != Some(capture.preference_id)
                                || request.origin != stored_origin
                            {
                                return Err(StorageError::Knowledge("knowledge_input"));
                            }
                            status = match request.status.as_str() {
                                "approved" => "saved_globally".to_string(),
                                "declined" => "declined".to_string(),
                                _ => "pending_global_promotion".to_string(),
                            };
                        }
                        None => {
                            tx.execute(
                                "INSERT INTO knowledge_promotion_requests
                                    (project_id, request_id, knowledge_id, target_knowledge_id,
                                     preference_id, origin, status, approval_ref, created_at,
                                     decided_at)
                                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', NULL, ?7, NULL)",
                                params![
                                    capture.project_id,
                                    request_id,
                                    capture.knowledge_id,
                                    target_id,
                                    capture.preference_id,
                                    stored_origin.as_str(),
                                    now,
                                ],
                            )?;
                            status = "pending_global_promotion".to_string();
                        }
                    }
                    promotion_out = Some(request_id.to_string());
                }
            }
        }
        let created_at = existing.as_ref().map_or(now, |row| row.created_at);
        tx.execute(
            "INSERT INTO knowledge_preferences
                (project_id, preference_id, origin, explicit, text, repetitions,
                 status, knowledge_id, promotion_request_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(project_id, preference_id) DO UPDATE SET
                origin = excluded.origin,
                explicit = excluded.explicit,
                text = excluded.text,
                repetitions = excluded.repetitions,
                status = excluded.status,
                knowledge_id = excluded.knowledge_id,
                promotion_request_id = excluded.promotion_request_id,
                updated_at = excluded.updated_at",
            params![
                capture.project_id,
                capture.preference_id,
                stored_origin.as_str(),
                i64::from(explicit),
                text,
                i64::from(stored_repetitions),
                status,
                knowledge_out,
                promotion_out,
                created_at,
                now,
            ],
        )?;
        tx.commit()?;
        let label = match capture.action {
            PreferenceAction::Ignore => "preference_ignored",
            PreferenceAction::SaveForProject => "preference_saved_for_project",
            PreferenceAction::SaveGlobally => "preference_global_requested",
        };
        Ok(PreferenceCaptureOutcome {
            project_id: capture.project_id.to_string(),
            preference_id: capture.preference_id.to_string(),
            status,
            repetitions: stored_repetitions,
            knowledge_id: knowledge_out,
            promotion_request_id: promotion_out,
            wrote_knowledge_record: wrote_record,
            knowledge_record: stored_record,
            label,
        })
    }

    pub fn list_knowledge_preferences(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<PreferenceRow>, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
        if !(1..=MAX_KNOWLEDGE_LIST).contains(&limit) {
            return Err(StorageError::Knowledge("knowledge_input"));
        }
        let mut stmt = self.conn.prepare(
            "SELECT preference_id FROM knowledge_preferences
             WHERE project_id = ?1
             ORDER BY preference_id ASC
             LIMIT ?2",
        )?;
        let ids: Vec<String> = stmt
            .query_map(params![project_id, i64::from(limit)], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut rows = Vec::with_capacity(ids.len());
        for id in ids {
            let row = load_preference_row(&self.conn, project_id, &id)?
                .ok_or(StorageError::Knowledge("knowledge_stored"))?;
            rows.push(row);
        }
        Ok(rows)
    }

    pub fn list_knowledge_promotion_requests(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<PromotionRequestRow>, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
        if !(1..=MAX_KNOWLEDGE_LIST).contains(&limit) {
            return Err(StorageError::Knowledge("knowledge_input"));
        }
        let mut stmt = self.conn.prepare(
            "SELECT request_id FROM knowledge_promotion_requests
             WHERE project_id = ?1
             ORDER BY request_id ASC
             LIMIT ?2",
        )?;
        let ids: Vec<String> = stmt
            .query_map(params![project_id, i64::from(limit)], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut rows = Vec::with_capacity(ids.len());
        for id in ids {
            let row = load_promotion_row(&self.conn, project_id, &id)?
                .ok_or(StorageError::Knowledge("knowledge_stored"))?;
            rows.push(row);
        }
        Ok(rows)
    }

    /// Resolves a pending global promotion request. Approval requires a valid
    /// approval reference token, preserves the source origin and memory kind
    /// and writes the global record plus the request decision in one immediate
    /// transaction. Decline leaves every record untouched.
    pub fn resolve_global_promotion(
        &mut self,
        resolution: &GlobalPromotionResolution<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<PromotionOutcome, StorageError> {
        let GlobalPromotionResolution {
            project_id,
            request_id,
            decision,
            approval_ref,
            authorized_change,
        } = *resolution;
        require_knowledge_schema(&self.conn)?;
        validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
        validate_identity_token("knowledge_identity", request_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
        let approve = match decision {
            "approve" => true,
            "decline" => false,
            _ => return Err(StorageError::Knowledge("knowledge_input")),
        };
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let request = load_promotion_row(&tx, project_id, request_id)?
            .ok_or(StorageError::Knowledge("knowledge_promotion_not_found"))?;
        if request.status != "pending" {
            return Err(StorageError::Knowledge(
                "knowledge_promotion_already_resolved",
            ));
        }
        if !approve {
            if approval_ref.is_some() {
                return Err(StorageError::Knowledge("knowledge_input"));
            }
            tx.execute(
                "UPDATE knowledge_promotion_requests
                 SET status = 'declined', approval_ref = NULL, decided_at = ?1
                 WHERE project_id = ?2 AND request_id = ?3",
                params![now, project_id, request_id],
            )?;
            if let Some(preference_id) = &request.preference_id {
                tx.execute(
                    "UPDATE knowledge_preferences
                     SET status = 'declined', updated_at = ?1
                     WHERE project_id = ?2 AND preference_id = ?3",
                    params![now, project_id, preference_id],
                )?;
            }
            tx.commit()?;
            return Ok(PromotionOutcome {
                project_id: project_id.to_string(),
                request_id: request_id.to_string(),
                status: "declined".to_string(),
                approved: false,
                global_knowledge_id: None,
                global_record: None,
                label: "global_promotion_declined",
            });
        }
        let approval = approval_ref
            .filter(|value| is_knowledge_token(value, MAX_KNOWLEDGE_APPROVAL_REF_CHARS))
            .ok_or(StorageError::Knowledge(
                "knowledge_global_promotion_requires_approval",
            ))?;
        let source = load_record_row(&tx, project_id, &request.knowledge_id)?
            .ok_or(StorageError::Knowledge("knowledge_not_found"))?;
        if source.memory_kind == MemoryKind::TemporaryInstruction {
            return Err(StorageError::Knowledge("knowledge_temporary_instruction"));
        }
        let global = KnowledgeRecord {
            project_id: "global".to_string(),
            knowledge_id: request.target_knowledge_id.clone(),
            layer: KnowledgeLayer::GlobalMemory,
            scope_id: "global".to_string(),
            origin: source.origin,
            memory_kind: source.memory_kind,
            title: source.title.clone(),
            content: source.content.clone(),
            verification: source.verification,
            confidence_percent: source.confidence_percent,
            sensitivity: source.sensitivity,
            retention: RetentionClass::Persistent,
            revision: 1,
            sources: if source.memory_kind == MemoryKind::Experience {
                Vec::new()
            } else {
                source.sources.clone()
            },
            experience: source.experience.clone(),
            user_authored: source.user_authored,
            created_at: now,
            updated_at: now,
            expires_at: None,
        };
        validate_knowledge_record(&global)
            .map_err(|_| StorageError::Knowledge("knowledge_input"))?;
        let payload = json!({
            "project_id": "global",
            "knowledge_id": global.knowledge_id,
            "layer": global.layer.as_str(),
            "scope_id": "global",
            "origin": global.origin.as_str(),
            "memory_kind": global.memory_kind.as_str(),
            "title": global.title,
            "content": global.content,
            "verification": global.verification.as_str(),
            "confidence_percent": global.confidence_percent,
            "sensitivity": global.sensitivity.as_str(),
            "retention": global.retention.as_str(),
            "revision": global.revision,
            "sources": global.sources,
            "user_authored": global.user_authored,
            "created_at": global.created_at,
            "updated_at": global.updated_at,
            "expires_at": global.expires_at,
            "approval_ref": approval,
            "request_id": request_id,
            "source_project_id": project_id,
        });
        redact_unchanged(redactor, &payload, "knowledge_redaction")?;
        let stored = write_knowledge_record_tx(&tx, &global, authorized_change, now)?;
        tx.execute(
            "UPDATE knowledge_promotion_requests
             SET status = 'approved', approval_ref = ?1, decided_at = ?2
             WHERE project_id = ?3 AND request_id = ?4",
            params![approval, now, project_id, request_id],
        )?;
        if let Some(preference_id) = &request.preference_id {
            tx.execute(
                "UPDATE knowledge_preferences
                 SET status = 'saved_globally', updated_at = ?1
                 WHERE project_id = ?2 AND preference_id = ?3",
                params![now, project_id, preference_id],
            )?;
        }
        tx.commit()?;
        Ok(PromotionOutcome {
            project_id: project_id.to_string(),
            request_id: request_id.to_string(),
            status: "approved".to_string(),
            approved: true,
            global_knowledge_id: Some(stored.knowledge_id.clone()),
            global_record: Some(stored),
            label: "global_promotion_approved",
        })
    }

    /// Requests a pending review for a sensitive/restricted entry or a
    /// misplaced global-memory row. Ordinary records fail with
    /// `knowledge_review_not_required`.
    pub fn request_knowledge_review(
        &mut self,
        project_id: &str,
        knowledge_id: &str,
        clock: &dyn Clock,
    ) -> Result<ReviewRequestRow, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_knowledge_identity(project_id, knowledge_id)?;
        let record = load_record_row(&self.conn, project_id, knowledge_id)?
            .ok_or(StorageError::Knowledge("knowledge_not_found"))?;
        let misplaced = record.layer == KnowledgeLayer::GlobalMemory
            && (record.project_id != "global" || record.scope_id != "global");
        let (target_kind, reason) = if misplaced {
            ("quarantined_record", "misplaced_project_data")
        } else {
            match record.sensitivity {
                Sensitivity::Sensitive => ("sensitive_entry", "sensitivity_sensitive"),
                Sensitivity::Restricted => ("sensitive_entry", "sensitivity_restricted"),
                _ => return Err(StorageError::Knowledge("knowledge_review_not_required")),
            }
        };
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        upsert_review_request_tx(
            &tx,
            project_id,
            knowledge_id,
            target_kind,
            knowledge_id,
            reason,
            now,
        )?;
        tx.commit()?;
        load_review_row(&self.conn, project_id, knowledge_id)?
            .ok_or(StorageError::Knowledge("knowledge_review_not_found"))
    }

    pub fn list_knowledge_reviews(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ReviewRequestRow>, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
        if !(1..=MAX_KNOWLEDGE_LIST).contains(&limit) {
            return Err(StorageError::Knowledge("knowledge_input"));
        }
        let mut stmt = self.conn.prepare(
            "SELECT project_id, review_id, target_kind, knowledge_id, reason,
                    status, decision, actor, created_at, decided_at
             FROM knowledge_review_requests
             WHERE project_id = ?1
             ORDER BY review_id ASC
             LIMIT ?2",
        )?;
        let rows: Vec<ReviewDbRow> = stmt
            .query_map(params![project_id, i64::from(limit)], |row| {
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
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows.into_iter().map(decode_review_row).collect())
    }

    pub fn list_quarantined_knowledge(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<QuarantinedRecord>, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
        if !(1..=MAX_KNOWLEDGE_LIST).contains(&limit) {
            return Err(StorageError::Knowledge("knowledge_input"));
        }
        let mut stmt = self.conn.prepare(
            "SELECT project_id, knowledge_id, layer, scope_id, origin, title, content,
                    verification, confidence_percent, sensitivity, retention, revision,
                    sources, user_authored, created_at, updated_at, expires_at, memory_kind,
                    experience_outcome, experience_root_cause, experience_max_age_seconds
             FROM knowledge_records
             WHERE project_id = ?1
               AND layer = 'global_memory'
               AND (project_id <> 'global' OR scope_id <> 'global')
             ORDER BY knowledge_id ASC
             LIMIT ?2",
        )?;
        let rows: Vec<KnowledgeRow> = stmt
            .query_map(params![project_id, i64::from(limit)], |row| {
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
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|row| {
                Ok(QuarantinedRecord {
                    record: decode_record_row(row)?,
                    reason: "misplaced_project_data",
                })
            })
            .collect()
    }

    /// Resolves one pending review request. Reclassification and deletion of
    /// user-authored knowledge require authorization; every action closes the
    /// review and mutates the record and deletion log in one transaction.
    pub fn resolve_knowledge_review(
        &mut self,
        resolution: &KnowledgeReviewResolution<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ReviewOutcome, StorageError> {
        let KnowledgeReviewResolution {
            project_id,
            review_id,
            decision,
            actor,
            authorized,
        } = *resolution;
        require_knowledge_schema(&self.conn)?;
        validate_knowledge_identity(project_id, review_id)?;
        validate_identity_token("knowledge_identity", actor, MAX_KNOWLEDGE_ACTOR_CHARS)?;
        let known = [
            "keep_restricted",
            "reclassify_internal",
            "delete_entry",
            "confirmed_misplaced",
            "deleted_misplaced",
        ];
        if !known.contains(&decision) {
            return Err(StorageError::Knowledge("knowledge_input"));
        }
        let identity = json!({
            "project_id": project_id,
            "review_id": review_id,
            "decision": decision,
            "actor": actor,
        });
        redact_unchanged(redactor, &identity, "knowledge_redaction")?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let review = load_review_row(&tx, project_id, review_id)?
            .ok_or(StorageError::Knowledge("knowledge_review_not_found"))?;
        if review.status != "pending" {
            return Err(StorageError::Knowledge("knowledge_review_already_resolved"));
        }
        let compatible = matches!(
            (review.target_kind.as_str(), decision),
            (
                "sensitive_entry",
                "keep_restricted" | "reclassify_internal" | "delete_entry"
            ) | (
                "quarantined_record",
                "confirmed_misplaced" | "deleted_misplaced"
            )
        );
        if !compatible {
            return Err(StorageError::Knowledge(
                "knowledge_review_decision_mismatch",
            ));
        }
        let record = load_record_row(&tx, project_id, &review.knowledge_id)?
            .ok_or(StorageError::Knowledge("knowledge_not_found"))?;
        let mut updated_record: Option<KnowledgeRecord> = None;
        let mut deletion: Option<KnowledgeDeletion> = None;
        let mut record_deleted = false;
        match decision {
            "reclassify_internal" => {
                if record.user_authored && !authorized {
                    return Err(StorageError::Knowledge(
                        "knowledge_change_authorization_required",
                    ));
                }
                let next_revision = i64::try_from(record.revision)
                    .ok()
                    .and_then(|value| value.checked_add(1))
                    .ok_or(StorageError::Knowledge("knowledge_input"))?;
                let updated = KnowledgeRecord {
                    sensitivity: Sensitivity::Internal,
                    revision: u64::try_from(next_revision)
                        .map_err(|_| StorageError::Knowledge("knowledge_stored"))?,
                    updated_at: now,
                    ..record.clone()
                };
                validate_knowledge_record(&updated)
                    .map_err(|_| StorageError::Knowledge("knowledge_input"))?;
                let payload = json!({
                    "project_id": updated.project_id,
                    "knowledge_id": updated.knowledge_id,
                    "layer": updated.layer.as_str(),
                    "scope_id": updated.scope_id,
                    "origin": updated.origin.as_str(),
                    "memory_kind": updated.memory_kind.as_str(),
                    "title": updated.title,
                    "content": updated.content,
                    "verification": updated.verification.as_str(),
                    "confidence_percent": updated.confidence_percent,
                    "sensitivity": updated.sensitivity.as_str(),
                    "retention": updated.retention.as_str(),
                    "revision": updated.revision,
                    "sources": updated.sources,
                    "user_authored": updated.user_authored,
                    "created_at": updated.created_at,
                    "updated_at": updated.updated_at,
                    "expires_at": updated.expires_at,
                });
                redact_unchanged(redactor, &payload, "knowledge_redaction")?;
                tx.execute(
                    "UPDATE knowledge_records
                     SET sensitivity = 'internal', revision = ?1, updated_at = ?2
                     WHERE project_id = ?3 AND knowledge_id = ?4",
                    params![next_revision, now, project_id, review.knowledge_id],
                )?;
                updated_record = Some(updated);
            }
            "delete_entry" | "deleted_misplaced" => {
                if record.user_authored && !authorized {
                    return Err(StorageError::Knowledge(
                        "knowledge_delete_authorization_required",
                    ));
                }
                tx.execute(
                    "DELETE FROM knowledge_records WHERE project_id = ?1 AND knowledge_id = ?2",
                    params![project_id, review.knowledge_id],
                )?;
                tx.execute(
                    "INSERT INTO knowledge_deletion_log
                        (project_id, knowledge_id, layer, actor, authorized, deleted_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        project_id,
                        review.knowledge_id,
                        record.layer.as_str(),
                        actor,
                        i64::from(authorized),
                        now
                    ],
                )?;
                deletion = Some(KnowledgeDeletion {
                    project_id: project_id.to_string(),
                    knowledge_id: review.knowledge_id.clone(),
                    layer: record.layer,
                    actor: actor.to_string(),
                    authorized,
                    deleted_at: now,
                });
                record_deleted = true;
            }
            _ => {}
        }
        tx.execute(
            "UPDATE knowledge_review_requests
             SET status = 'closed', decision = ?1, actor = ?2, decided_at = ?3
             WHERE project_id = ?4 AND review_id = ?5",
            params![decision, actor, now, project_id, review_id],
        )?;
        tx.commit()?;
        Ok(ReviewOutcome {
            project_id: project_id.to_string(),
            review_id: review_id.to_string(),
            target_kind: review.target_kind,
            decision: decision.to_string(),
            status: "closed".to_string(),
            record_deleted,
            record: updated_record,
            deletion,
        })
    }
}
