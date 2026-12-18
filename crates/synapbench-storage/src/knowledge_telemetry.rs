//! WP08 slice 5: append-only project-scoped index and retrieval telemetry
//! observations for WP10, bounded listings, an uncapped checked summary,
//! explicit pruning and the fixed semantic-backend status probe.
//!
//! Every API is an explicit trusted-host call, is schema-25 gated (failing
//! closed with `knowledge_schema` on older, partial or drifted schemas) and
//! never calls a provider, model, worker, embedding, vector or network. Stored
//! rows carry counts, labels and flags only: no query text, excerpts, titles,
//! content, paths or sources.

use rusqlite::{TransactionBehavior, params};
use serde_json::{Value, json};
use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_knowledge::{
    IndexTelemetryDraft, IndexTelemetryRecord, KnowledgeError, KnowledgeTelemetrySummary,
    MAX_KNOWLEDGE_TELEMETRY_LIST, MAX_KNOWLEDGE_TOKEN_CHARS, RETRIEVAL_KIND_ORDER,
    RetrievalSemanticState, RetrievalTelemetryDraft, RetrievalTelemetryRecord,
    SemanticBackendStatus, normalized_retrieval_kinds, semantic_backend_status,
    summarize_knowledge_telemetry, validate_index_telemetry_draft,
    validate_retrieval_telemetry_draft,
};

use crate::db::Database;
use crate::error::StorageError;
use crate::knowledge::{redact_unchanged, require_knowledge_schema, validate_identity_token};

pub const MAX_TELEMETRY_ACTOR_CHARS: usize = 128;

fn input_error() -> StorageError {
    StorageError::Knowledge("knowledge_input")
}

fn limit_error() -> StorageError {
    StorageError::Knowledge("knowledge_telemetry_limit")
}

fn payload_error() -> StorageError {
    StorageError::Knowledge("knowledge_telemetry_payload")
}

fn validate_project_scope(project_id: &str) -> Result<(), StorageError> {
    validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
    if project_id == "global" {
        return Err(StorageError::Knowledge("knowledge_identity"));
    }
    Ok(())
}

fn validate_actor(actor: &str) -> Result<(), StorageError> {
    validate_identity_token("knowledge_identity", actor, MAX_TELEMETRY_ACTOR_CHARS)
}

fn validate_optional_task_token(task_id: Option<&str>) -> Result<(), StorageError> {
    if let Some(task_id) = task_id {
        validate_identity_token("knowledge_identity", task_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
    }
    Ok(())
}

fn validate_reference(value: &str) -> Result<(), StorageError> {
    if value.is_empty()
        || value.chars().count() > synapbench_knowledge::MAX_TELEMETRY_REF_CHARS
        || !synapbench_knowledge::is_index_reference_token(
            value,
            synapbench_knowledge::MAX_TELEMETRY_REF_CHARS,
        )
    {
        return Err(input_error());
    }
    Ok(())
}

fn storage_knowledge_error(error: KnowledgeError) -> StorageError {
    StorageError::Knowledge(error.label())
}

fn exact_keys(value: &Value, expected: &[&str]) -> bool {
    let Some(map) = value.as_object() else {
        return false;
    };
    map.len() == expected.len() && expected.iter().all(|key| map.contains_key(*key))
}

fn stored_count_u32(value: i64) -> Result<u32, StorageError> {
    u32::try_from(value).map_err(|_| payload_error())
}

fn stored_bool(value: i64) -> Result<bool, StorageError> {
    match value {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(payload_error()),
    }
}

type IndexTelemetryRow = (
    i64,
    String,
    Option<String>,
    String,
    String,
    String,
    i64,
    i64,
    i64,
    i64,
    i64,
    Option<i64>,
    i64,
);

type RetrievalTelemetryRow = (
    i64,            // seq
    String,         // project_id
    Option<String>, // task_id
    i64,            // query_length
    String,         // kinds JSON
    i64,            // returned_count
    i64,            // estimated_tokens
    i64,            // token_budget
    i64,            // max_results
    i64,            // skipped_quarantined_count
    i64,            // skipped_global_count
    i64,            // skipped_expired_count
    i64,            // skipped_sensitive_count
    i64,            // skipped_restricted_count
    i64,            // deduplicated_count
    i64,            // budget_exhausted
    i64,            // result_limit_reached
    i64,            // authorized_sensitive
    String,         // semantic_state
    i64,            // external_requests_issued
    i64,            // created_at
);

const INDEX_TELEMETRY_KEYS: [&str; 13] = [
    "seq",
    "project_id",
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
    "recorded_at",
];

const RETRIEVAL_TELEMETRY_KEYS: [&str; 21] = [
    "seq",
    "project_id",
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
    "recorded_at",
];

fn decode_index_row(row: IndexTelemetryRow) -> Result<IndexTelemetryRecord, StorageError> {
    let (
        seq,
        project_id,
        task_id,
        branch,
        worktree,
        action_label,
        entry_count,
        file_count,
        symbol_count,
        exclusion_count,
        invalidation_count,
        fresh,
        created_at,
    ) = row;
    let fresh = match fresh {
        Some(value) => Some(stored_bool(value)?),
        None => None,
    };
    let payload = json!({
        "seq": seq,
        "project_id": project_id,
        "task_id": task_id,
        "branch": branch,
        "worktree": worktree,
        "action": action_label,
        "entry_count": stored_count_u32(entry_count)?,
        "file_count": stored_count_u32(file_count)?,
        "symbol_count": stored_count_u32(symbol_count)?,
        "exclusion_count": stored_count_u32(exclusion_count)?,
        "invalidation_count": stored_count_u32(invalidation_count)?,
        "fresh": fresh,
        "recorded_at": created_at,
    });
    if !exact_keys(&payload, &INDEX_TELEMETRY_KEYS) {
        return Err(payload_error());
    }
    let record: IndexTelemetryRecord =
        serde_json::from_value(payload).map_err(|_| payload_error())?;
    if record.seq < 1 {
        return Err(payload_error());
    }
    let draft = IndexTelemetryDraft {
        project_id: record.project_id.clone(),
        task_id: record.task_id.clone(),
        branch: record.branch.clone(),
        worktree: record.worktree.clone(),
        action: record.action,
        entry_count: record.entry_count,
        file_count: record.file_count,
        symbol_count: record.symbol_count,
        exclusion_count: record.exclusion_count,
        invalidation_count: record.invalidation_count,
        fresh: record.fresh,
    };
    validate_index_telemetry_draft(&draft).map_err(|_| payload_error())?;
    Ok(record)
}

fn decode_retrieval_row(
    row: RetrievalTelemetryRow,
) -> Result<RetrievalTelemetryRecord, StorageError> {
    let (
        seq,
        project_id,
        task_id,
        query_length,
        kinds_json,
        returned_count,
        estimated_tokens,
        token_budget,
        max_results,
        skipped_quarantined_count,
        skipped_global_count,
        skipped_expired_count,
        skipped_sensitive_count,
        skipped_restricted_count,
        deduplicated_count,
        budget_exhausted,
        result_limit_reached,
        authorized_sensitive,
        semantic_state_label,
        external_requests_issued,
        created_at,
    ) = row;
    let kinds_value: Value = serde_json::from_str(&kinds_json).map_err(|_| payload_error())?;
    let labels = kinds_value.as_array().ok_or_else(payload_error)?;
    let mut kinds = Vec::with_capacity(labels.len());
    for label in labels {
        let text = label.as_str().ok_or_else(payload_error)?;
        let kind = RETRIEVAL_KIND_ORDER
            .iter()
            .copied()
            .find(|kind| kind.as_str() == text)
            .ok_or_else(payload_error)?;
        kinds.push(kind);
    }
    if normalized_retrieval_kinds(&kinds) != kinds {
        return Err(payload_error());
    }
    let semantic_state =
        RetrievalSemanticState::from_label(&semantic_state_label).ok_or_else(payload_error)?;
    let payload = json!({
        "seq": seq,
        "project_id": project_id,
        "task_id": task_id,
        "query_length": stored_count_u32(query_length)?,
        "kinds": kinds.iter().map(|kind| kind.as_str()).collect::<Vec<_>>(),
        "returned_count": stored_count_u32(returned_count)?,
        "estimated_tokens": stored_count_u32(estimated_tokens)?,
        "token_budget": stored_count_u32(token_budget)?,
        "max_results": stored_count_u32(max_results)?,
        "skipped_quarantined_count": stored_count_u32(skipped_quarantined_count)?,
        "skipped_global_count": stored_count_u32(skipped_global_count)?,
        "skipped_expired_count": stored_count_u32(skipped_expired_count)?,
        "skipped_sensitive_count": stored_count_u32(skipped_sensitive_count)?,
        "skipped_restricted_count": stored_count_u32(skipped_restricted_count)?,
        "deduplicated_count": stored_count_u32(deduplicated_count)?,
        "budget_exhausted": stored_bool(budget_exhausted)?,
        "result_limit_reached": stored_bool(result_limit_reached)?,
        "authorized_sensitive": stored_bool(authorized_sensitive)?,
        "semantic_state": semantic_state.as_str(),
        "external_requests_issued": stored_count_u32(external_requests_issued)?,
        "recorded_at": created_at,
    });
    if !exact_keys(&payload, &RETRIEVAL_TELEMETRY_KEYS) {
        return Err(payload_error());
    }
    let record: RetrievalTelemetryRecord =
        serde_json::from_value(payload).map_err(|_| payload_error())?;
    if record.seq < 1 {
        return Err(payload_error());
    }
    let draft = RetrievalTelemetryDraft {
        project_id: record.project_id.clone(),
        task_id: record.task_id.clone(),
        query_length: record.query_length,
        kinds: record.kinds.clone(),
        returned_count: record.returned_count,
        estimated_tokens: record.estimated_tokens,
        token_budget: record.token_budget,
        max_results: record.max_results,
        skipped_quarantined_count: record.skipped_quarantined_count,
        skipped_global_count: record.skipped_global_count,
        skipped_expired_count: record.skipped_expired_count,
        skipped_sensitive_count: record.skipped_sensitive_count,
        skipped_restricted_count: record.skipped_restricted_count,
        deduplicated_count: record.deduplicated_count,
        budget_exhausted: record.budget_exhausted,
        result_limit_reached: record.result_limit_reached,
        authorized_sensitive: record.authorized_sensitive,
        semantic_state: record.semantic_state,
        external_requests_issued: record.external_requests_issued,
    };
    validate_retrieval_telemetry_draft(&draft).map_err(|_| payload_error())?;
    Ok(record)
}

pub struct TelemetryPruneDraft<'a> {
    pub project_id: &'a str,
    pub before_unix_seconds: i64,
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelemetryPruneOutcome {
    pub project_id: String,
    pub removed_index_telemetry: usize,
    pub removed_retrieval_telemetry: usize,
    pub pruned_at: i64,
}

impl Database {
    /// Appends one immutable project-scoped index telemetry observation after
    /// schema, identity, draft-shape and fail-closed redaction validation.
    pub fn record_index_telemetry(
        &mut self,
        draft: &IndexTelemetryDraft,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<IndexTelemetryRecord, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_project_scope(&draft.project_id)?;
        validate_optional_task_token(draft.task_id.as_deref())?;
        validate_reference(&draft.branch)?;
        validate_reference(&draft.worktree)?;
        validate_index_telemetry_draft(draft).map_err(storage_knowledge_error)?;
        let payload = json!({
            "project_id": draft.project_id,
            "task_id": draft.task_id,
            "branch": draft.branch,
            "worktree": draft.worktree,
            "action": draft.action.as_str(),
            "entry_count": draft.entry_count,
            "file_count": draft.file_count,
            "symbol_count": draft.symbol_count,
            "exclusion_count": draft.exclusion_count,
            "invalidation_count": draft.invalidation_count,
            "fresh": draft.fresh,
        });
        redact_unchanged(redactor, &payload, "knowledge_redaction")?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO knowledge_index_telemetry
                (project_id, task_id, branch, worktree, action, entry_count, file_count,
                 symbol_count, exclusion_count, invalidation_count, fresh, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                draft.project_id,
                draft.task_id,
                draft.branch,
                draft.worktree,
                draft.action.as_str(),
                i64::from(draft.entry_count),
                i64::from(draft.file_count),
                i64::from(draft.symbol_count),
                i64::from(draft.exclusion_count),
                i64::from(draft.invalidation_count),
                draft.fresh.map(i64::from),
                now,
            ],
        )?;
        let seq = tx.last_insert_rowid();
        tx.commit()?;
        Ok(IndexTelemetryRecord {
            seq,
            project_id: draft.project_id.clone(),
            task_id: draft.task_id.clone(),
            branch: draft.branch.clone(),
            worktree: draft.worktree.clone(),
            action: draft.action,
            entry_count: draft.entry_count,
            file_count: draft.file_count,
            symbol_count: draft.symbol_count,
            exclusion_count: draft.exclusion_count,
            invalidation_count: draft.invalidation_count,
            fresh: draft.fresh,
            recorded_at: now,
        })
    }

    /// Appends one immutable project-scoped retrieval telemetry observation
    /// after schema, identity, draft-shape and fail-closed redaction validation.
    pub fn record_retrieval_telemetry(
        &mut self,
        draft: &RetrievalTelemetryDraft,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<RetrievalTelemetryRecord, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_project_scope(&draft.project_id)?;
        validate_optional_task_token(draft.task_id.as_deref())?;
        validate_retrieval_telemetry_draft(draft).map_err(storage_knowledge_error)?;
        let kinds = normalized_retrieval_kinds(&draft.kinds);
        let kind_labels: Vec<&str> = kinds.iter().map(|kind| kind.as_str()).collect();
        let payload = json!({
            "project_id": draft.project_id,
            "task_id": draft.task_id,
            "query_length": draft.query_length,
            "kinds": kind_labels,
            "returned_count": draft.returned_count,
            "estimated_tokens": draft.estimated_tokens,
            "token_budget": draft.token_budget,
            "max_results": draft.max_results,
            "skipped_quarantined_count": draft.skipped_quarantined_count,
            "skipped_global_count": draft.skipped_global_count,
            "skipped_expired_count": draft.skipped_expired_count,
            "skipped_sensitive_count": draft.skipped_sensitive_count,
            "skipped_restricted_count": draft.skipped_restricted_count,
            "deduplicated_count": draft.deduplicated_count,
            "budget_exhausted": draft.budget_exhausted,
            "result_limit_reached": draft.result_limit_reached,
            "authorized_sensitive": draft.authorized_sensitive,
            "semantic_state": draft.semantic_state.as_str(),
            "external_requests_issued": draft.external_requests_issued,
        });
        redact_unchanged(redactor, &payload, "knowledge_redaction")?;
        let kinds_json = serde_json::to_string(&kind_labels)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO knowledge_retrieval_telemetry
                (project_id, task_id, query_length, kinds, returned_count, estimated_tokens,
                 token_budget, max_results, skipped_quarantined_count, skipped_global_count,
                 skipped_expired_count, skipped_sensitive_count, skipped_restricted_count,
                 deduplicated_count, budget_exhausted, result_limit_reached, authorized_sensitive,
                 semantic_state, external_requests_issued, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                     ?18, ?19, ?20)",
            params![
                draft.project_id,
                draft.task_id,
                i64::from(draft.query_length),
                kinds_json,
                i64::from(draft.returned_count),
                i64::from(draft.estimated_tokens),
                i64::from(draft.token_budget),
                i64::from(draft.max_results),
                i64::from(draft.skipped_quarantined_count),
                i64::from(draft.skipped_global_count),
                i64::from(draft.skipped_expired_count),
                i64::from(draft.skipped_sensitive_count),
                i64::from(draft.skipped_restricted_count),
                i64::from(draft.deduplicated_count),
                i64::from(draft.budget_exhausted),
                i64::from(draft.result_limit_reached),
                i64::from(draft.authorized_sensitive),
                draft.semantic_state.as_str(),
                i64::from(draft.external_requests_issued),
                now,
            ],
        )?;
        let seq = tx.last_insert_rowid();
        tx.commit()?;
        Ok(RetrievalTelemetryRecord {
            seq,
            project_id: draft.project_id.clone(),
            task_id: draft.task_id.clone(),
            query_length: draft.query_length,
            kinds,
            returned_count: draft.returned_count,
            estimated_tokens: draft.estimated_tokens,
            token_budget: draft.token_budget,
            max_results: draft.max_results,
            skipped_quarantined_count: draft.skipped_quarantined_count,
            skipped_global_count: draft.skipped_global_count,
            skipped_expired_count: draft.skipped_expired_count,
            skipped_sensitive_count: draft.skipped_sensitive_count,
            skipped_restricted_count: draft.skipped_restricted_count,
            deduplicated_count: draft.deduplicated_count,
            budget_exhausted: draft.budget_exhausted,
            result_limit_reached: draft.result_limit_reached,
            authorized_sensitive: draft.authorized_sensitive,
            semantic_state: draft.semantic_state,
            external_requests_issued: draft.external_requests_issued,
            recorded_at: now,
        })
    }

    /// Returns a bounded ascending page of the project's index telemetry rows.
    pub fn list_knowledge_index_telemetry(
        &self,
        project_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<IndexTelemetryRecord>, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_project_scope(project_id)?;
        if after_seq < 0 || limit == 0 || limit > MAX_KNOWLEDGE_TELEMETRY_LIST {
            return Err(limit_error());
        }
        let mut stmt = self.conn.prepare(
            "SELECT seq, project_id, task_id, branch, worktree, action, entry_count,
                    file_count, symbol_count, exclusion_count, invalidation_count, fresh,
                    created_at
             FROM knowledge_index_telemetry
             WHERE project_id = ?1 AND seq > ?2
             ORDER BY seq ASC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![project_id, after_seq, i64::from(limit)], |row| {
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
            ))
        })?;
        let mut records = Vec::new();
        for row in rows {
            records.push(decode_index_row(row?)?);
        }
        Ok(records)
    }

    /// Returns a bounded ascending page of the project's retrieval telemetry rows.
    pub fn list_knowledge_retrieval_telemetry(
        &self,
        project_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<RetrievalTelemetryRecord>, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_project_scope(project_id)?;
        if after_seq < 0 || limit == 0 || limit > MAX_KNOWLEDGE_TELEMETRY_LIST {
            return Err(limit_error());
        }
        let mut stmt = self.conn.prepare(
            "SELECT seq, project_id, task_id, query_length, kinds, returned_count,
                    estimated_tokens, token_budget, max_results, skipped_quarantined_count,
                    skipped_global_count, skipped_expired_count, skipped_sensitive_count,
                    skipped_restricted_count, deduplicated_count, budget_exhausted,
                    result_limit_reached, authorized_sensitive, semantic_state,
                    external_requests_issued, created_at
             FROM knowledge_retrieval_telemetry
             WHERE project_id = ?1 AND seq > ?2
             ORDER BY seq ASC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![project_id, after_seq, i64::from(limit)], |row| {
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
            records.push(decode_retrieval_row(row?)?);
        }
        Ok(records)
    }

    /// Aggregates all of the project's telemetry rows without the listing cap.
    pub fn knowledge_telemetry_summary(
        &self,
        project_id: &str,
    ) -> Result<KnowledgeTelemetrySummary, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_project_scope(project_id)?;
        let tx = self.conn.unchecked_transaction()?;
        let mut index_stmt = tx.prepare(
            "SELECT seq, project_id, task_id, branch, worktree, action, entry_count,
                    file_count, symbol_count, exclusion_count, invalidation_count, fresh,
                    created_at
             FROM knowledge_index_telemetry
             WHERE project_id = ?1
             ORDER BY seq ASC",
        )?;
        let index_rows = index_stmt.query_map(params![project_id], |row| {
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
            ))
        })?;
        let mut index_records = Vec::new();
        for row in index_rows {
            index_records.push(decode_index_row(row?)?);
        }
        drop(index_stmt);
        let mut retrieval_stmt = tx.prepare(
            "SELECT seq, project_id, task_id, query_length, kinds, returned_count,
                    estimated_tokens, token_budget, max_results, skipped_quarantined_count,
                    skipped_global_count, skipped_expired_count, skipped_sensitive_count,
                    skipped_restricted_count, deduplicated_count, budget_exhausted,
                    result_limit_reached, authorized_sensitive, semantic_state,
                    external_requests_issued, created_at
             FROM knowledge_retrieval_telemetry
             WHERE project_id = ?1
             ORDER BY seq ASC",
        )?;
        let retrieval_rows = retrieval_stmt.query_map(params![project_id], |row| {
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
        let mut retrieval_records = Vec::new();
        for row in retrieval_rows {
            retrieval_records.push(decode_retrieval_row(row?)?);
        }
        drop(retrieval_stmt);
        let summary = summarize_knowledge_telemetry(project_id, &index_records, &retrieval_records)
            .map_err(storage_knowledge_error)?;
        tx.commit()?;
        Ok(summary)
    }

    /// Deletes the project's telemetry observations created before the cutoff
    /// in one immediate transaction. Newer rows and other projects stay.
    pub fn prune_knowledge_telemetry(
        &mut self,
        draft: &TelemetryPruneDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<TelemetryPruneOutcome, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_project_scope(draft.project_id)?;
        validate_actor(draft.actor)?;
        if draft.before_unix_seconds <= 0 {
            return Err(input_error());
        }
        let payload = json!({
            "project_id": draft.project_id,
            "actor": draft.actor,
            "before_unix_seconds": draft.before_unix_seconds,
        });
        redact_unchanged(redactor, &payload, "knowledge_redaction")?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed_index_telemetry = tx.execute(
            "DELETE FROM knowledge_index_telemetry
             WHERE project_id = ?1 AND created_at < ?2",
            params![draft.project_id, draft.before_unix_seconds],
        )?;
        let removed_retrieval_telemetry = tx.execute(
            "DELETE FROM knowledge_retrieval_telemetry
             WHERE project_id = ?1 AND created_at < ?2",
            params![draft.project_id, draft.before_unix_seconds],
        )?;
        tx.commit()?;
        Ok(TelemetryPruneOutcome {
            project_id: draft.project_id.to_string(),
            removed_index_telemetry,
            removed_retrieval_telemetry,
            pruned_at: now,
        })
    }

    /// Reports the fixed semantic-backend status after the schema gate.
    pub fn semantic_backend_status(&self) -> Result<SemanticBackendStatus, StorageError> {
        require_knowledge_schema(&self.conn)?;
        Ok(semantic_backend_status())
    }
}

#[cfg(test)]
mod tests {
    use super::exact_keys;
    use serde_json::json;

    #[test]
    fn exact_payload_key_set_rejects_missing_and_unknown_keys() {
        let payload = json!({"seq": 1, "project_id": "p"});
        assert!(exact_keys(&payload, &["seq", "project_id"]));
        assert!(!exact_keys(&payload, &["seq"]));
        assert!(!exact_keys(&payload, &["seq", "project_id", "extra"]));
        assert!(!exact_keys(&json!("text"), &["seq"]));
        // Stored column lists are additionally enforced by the `knowledge_schema`
        // gate before any row is decoded.
    }
}
