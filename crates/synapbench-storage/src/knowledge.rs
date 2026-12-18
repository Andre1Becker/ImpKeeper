//! WP08 slice 2: project-scoped knowledge records, scope-keyed derived project
//! index storage (branch/worktree), on-demand freshness, scope listing and
//! pruning.
//!
//! Every API is an explicit trusted-host call, is schema-22 gated (failing
//! closed with `knowledge_schema` on older, partial or drifted schemas) and
//! never calls a provider, model, embedding, vector or network. Search is
//! read-only; derived index entries are always rebuilt from authoritative
//! project sources and never modify user-authored knowledge records.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_knowledge::{
    ExclusionReason, IndexEntry, IndexEntryKind, IndexExclusion, InvalidationRecord,
    KnowledgeError, KnowledgeFlagRecord, KnowledgeLayer, KnowledgeOrigin, KnowledgeRecord,
    KnowledgeSource, MAX_KNOWLEDGE_TOKEN_CHARS, ProjectSnapshot, RetentionClass, SearchRequest,
    SearchResponse, SemanticScorer, Sensitivity, VerificationStatus, build_project_index,
    compute_invalidation, detect_knowledge_flags, is_index_reference_token,
    search_knowledge_with_scorer, validate_knowledge_record, validate_project_snapshot,
};

use crate::db::Database;
use crate::error::StorageError;
use crate::orchestrator::table_exists;
use crate::quota::validate_token;

pub const KNOWLEDGE_SCHEMA_REASON: &str = "knowledge_schema";
pub const KNOWLEDGE_TABLES: [&str; 5] = [
    "knowledge_records",
    "project_index_entries",
    "project_index_state",
    "knowledge_exclusions",
    "knowledge_deletion_log",
];
const KNOWLEDGE_RECORD_COLUMNS: [&str; 17] = [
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
    if version < 22 {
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
    let expected: [(&str, &[&str]); 5] = [
        (KNOWLEDGE_TABLES[0], &KNOWLEDGE_RECORD_COLUMNS),
        (KNOWLEDGE_TABLES[1], &INDEX_ENTRY_COLUMNS),
        (KNOWLEDGE_TABLES[2], &INDEX_STATE_COLUMNS),
        (KNOWLEDGE_TABLES[3], &EXCLUSION_COLUMNS),
        (KNOWLEDGE_TABLES[4], &DELETION_LOG_COLUMNS),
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

fn validate_identity_token(
    label: &'static str,
    value: &str,
    max: usize,
) -> Result<(), StorageError> {
    validate_token(label, value, max).map_err(|_| StorageError::Knowledge(label))
}

fn validate_knowledge_identity(project_id: &str, knowledge_id: &str) -> Result<(), StorageError> {
    validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
    validate_identity_token(
        "knowledge_identity",
        knowledge_id,
        MAX_KNOWLEDGE_TOKEN_CHARS,
    )
}

fn redact_unchanged(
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
    pub title: &'a str,
    pub content: &'a str,
    pub verification: VerificationStatus,
    pub confidence_percent: u8,
    pub sensitivity: Sensitivity,
    pub retention: RetentionClass,
    pub sources: Vec<KnowledgeSource>,
    pub user_authored: bool,
    pub expires_at: Option<i64>,
    pub authorized_change: bool,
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

fn load_record_row(
    conn: &Connection,
    project_id: &str,
    knowledge_id: &str,
) -> Result<Option<KnowledgeRecord>, StorageError> {
    let row: Option<KnowledgeRow> = conn
        .query_row(
            "SELECT project_id, knowledge_id, layer, scope_id, origin, title, content,
                    verification, confidence_percent, sensitivity, retention, revision,
                    sources, user_authored, created_at, updated_at, expires_at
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
                ))
            },
        )
        .optional()?;
    row.map(decode_record_row).transpose()
}

fn decode_record_row(row: KnowledgeRow) -> Result<KnowledgeRecord, StorageError> {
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
    let record = KnowledgeRecord {
        project_id: row.0,
        knowledge_id: row.1,
        layer,
        scope_id: row.3,
        origin,
        title: row.5,
        content: row.6,
        verification,
        confidence_percent,
        sensitivity,
        retention,
        revision,
        sources,
        user_authored: row.13 != 0,
        created_at: row.14,
        updated_at: row.15,
        expires_at: row.16,
    };
    validate_knowledge_record(&record).map_err(|_| StorageError::Knowledge("knowledge_stored"))?;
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

fn load_all_records(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<KnowledgeRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT project_id, knowledge_id, layer, scope_id, origin, title, content,
                verification, confidence_percent, sensitivity, retention, revision,
                sources, user_authored, created_at, updated_at, expires_at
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
            title: draft.title.to_string(),
            content: draft.content.to_string(),
            verification: draft.verification,
            confidence_percent: draft.confidence_percent,
            sensitivity: draft.sensitivity,
            retention: draft.retention,
            revision: 1,
            sources: draft.sources.clone(),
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
        validate_knowledge_record(&candidate).map_err(knowledge_error)?;
        let payload = json!({
            "project_id": candidate.project_id,
            "knowledge_id": candidate.knowledge_id,
            "layer": candidate.layer.as_str(),
            "scope_id": candidate.scope_id,
            "origin": candidate.origin.as_str(),
            "verification": candidate.verification.as_str(),
            "sensitivity": candidate.sensitivity.as_str(),
            "retention": candidate.retention.as_str(),
            "user_authored": candidate.user_authored,
            "confidence_percent": candidate.confidence_percent,
            "revision": candidate.revision,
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
            "layer",
            "scope_id",
            "origin",
            "verification",
            "sensitivity",
            "retention",
            "user_authored",
            "confidence_percent",
            "revision",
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
        let sources_text = serde_json::to_string(&final_record.sources)
            .map_err(|_| StorageError::Knowledge("knowledge_input"))?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = load_record_row(&tx, draft.project_id, draft.knowledge_id)?;
        if let Some(existing) = &existing
            && existing.user_authored
            && !draft.authorized_change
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
        tx.execute(
            "INSERT INTO knowledge_records
                (project_id, knowledge_id, layer, scope_id, origin, title, content,
                 verification, confidence_percent, sensitivity, retention, revision,
                 sources, user_authored, created_at, updated_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT(project_id, knowledge_id) DO UPDATE SET
                layer = excluded.layer,
                scope_id = excluded.scope_id,
                origin = excluded.origin,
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
                expires_at = excluded.expires_at",
            params![
                final_record.project_id,
                final_record.knowledge_id,
                final_record.layer.as_str(),
                final_record.scope_id,
                final_record.origin.as_str(),
                final_record.title,
                final_record.content,
                final_record.verification.as_str(),
                i64::from(final_record.confidence_percent),
                final_record.sensitivity.as_str(),
                final_record.retention.as_str(),
                revision,
                sources_text,
                i64::from(final_record.user_authored),
                created_at,
                now,
                final_record.expires_at,
            ],
        )?;
        tx.commit()?;
        Ok(KnowledgeRecord {
            revision: u64::try_from(revision)
                .map_err(|_| StorageError::Knowledge("knowledge_stored"))?,
            created_at,
            updated_at: now,
            ..final_record
        })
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
                    sources, user_authored, created_at, updated_at, expires_at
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
        synapbench_knowledge::check_knowledge_change_authorized(&record, authorized)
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
        let mut stmt = self.conn.prepare(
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
            let entry_count =
                count_scope_rows(&self.conn, "project_index_entries", &id, &branch, &worktree)?;
            let mut stmt = self.conn.prepare(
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
                count_scope_rows(&self.conn, "knowledge_exclusions", &id, &branch, &worktree)?;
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
        let Some((branch, worktree)) = active_index_scope(&self.conn, project_id)? else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare(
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
}
