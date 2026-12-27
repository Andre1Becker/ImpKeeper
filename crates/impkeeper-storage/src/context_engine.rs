//! WP07 slice 1: project-scoped retained context artifacts with redaction,
//! integrity, expiry and range/diagnostic/field/comparison retrieval, plus
//! durable semantic-compression counters and append-only rotation records.
//!
//! Every API is an explicit trusted-host call, is schema-18 gated (failing
//! closed on schema 17 or a partial schema) and never calls a provider, model,
//! worker or network.

use impkeeper_context::{
    CompressionDecision, ContextError, FilterCategory, MAX_FILTER_BYTES, RotationReason,
    RotationResource, diagnostic_lines, evaluate_compression_request,
};
use impkeeper_core::clock::Clock;
use impkeeper_core::event::EventType;
use impkeeper_core::quota::MAX_QUOTA_TOKEN_CHARS;
use impkeeper_core::redaction::PayloadRedactor;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::compression_signals::{
    compression_suppressed, require_compression_signal_schema, validate_signal_token,
};
use crate::db::{Database, insert_event_row_tx, load_task};
use crate::error::StorageError;
use crate::orchestrator::table_exists;
use crate::quota::validate_token;

pub const CONTEXT_ENGINE_SCHEMA_REASON: &str = "context_schema";
const CONTEXT_TABLES: [&str; 3] = [
    "context_artifacts",
    "context_rotation_state",
    "context_rotations",
];
pub const MAX_CONTEXT_ARTIFACT_ID_CHARS: usize = 128;
pub const MAX_CONTEXT_ARTIFACT_BYTES: usize = MAX_FILTER_BYTES;
pub const MAX_CONTEXT_ARTIFACT_LIST: u32 = 64;
pub const MAX_CONTEXT_ARTIFACT_RETENTION_SECONDS: i64 = 30 * 24 * 3600;
pub const MAX_CONTEXT_ROTATION_ACTOR_CHARS: usize = 128;
pub const MAX_CONTEXT_ROTATION_NOTE_CHARS: usize = 256;
pub const MAX_CONTEXT_ARTIFACT_FIELD_CHARS: usize = 64;
pub const MAX_CONTEXT_ROTATIONS: usize = 64;
const AUTO_ROTATION_ACTOR: &str = "context_engine";

pub(crate) fn has_context_engine_schema(conn: &Connection) -> Result<bool, StorageError> {
    let mut present = 0usize;
    for table in CONTEXT_TABLES {
        if table_exists(conn, table)? {
            present += 1;
        }
    }
    match present {
        0 => Ok(false),
        3 => Ok(true),
        // A partially present schema is a corrupted/partial migration: fail
        // closed instead of silently continuing.
        _ => Err(StorageError::Context(CONTEXT_ENGINE_SCHEMA_REASON)),
    }
}

pub(crate) fn require_context_engine_schema(conn: &Connection) -> Result<(), StorageError> {
    if !has_context_engine_schema(conn)? {
        return Err(StorageError::Context(CONTEXT_ENGINE_SCHEMA_REASON));
    }
    Ok(())
}

fn validate_identity_token(
    label: &'static str,
    value: &str,
    max: usize,
) -> Result<(), StorageError> {
    validate_token(label, value, max).map_err(|_| StorageError::Context(label))
}

pub(crate) fn validate_context_identity(
    project_id: &str,
    task_id: &str,
) -> Result<(), StorageError> {
    validate_identity_token("context_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
    validate_identity_token("context_identity", task_id, MAX_QUOTA_TOKEN_CHARS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactAvailability {
    Available,
    Expired,
}

impl ArtifactAvailability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Expired => "expired",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "available" => Some(Self::Available),
            "expired" => Some(Self::Expired),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextArtifact {
    pub project_id: String,
    pub task_id: String,
    pub artifact_id: String,
    pub category: FilterCategory,
    pub representation: String,
    pub sha256: String,
    pub byte_len: u64,
    pub availability: ArtifactAvailability,
    pub created_at: i64,
    pub expires_at: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct ContextArtifactDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub artifact_id: &'a str,
    pub category: FilterCategory,
    pub representation: &'a str,
    pub content: &'a str,
    pub expires_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetrievedArtifact {
    pub artifact: ContextArtifact,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactRange {
    pub artifact_id: String,
    pub start: usize,
    pub end: usize,
    pub total_bytes: usize,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactDiagnostics {
    pub artifact_id: String,
    pub matched: usize,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactField {
    pub artifact_id: String,
    pub field: String,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactComparison {
    pub left_artifact_id: String,
    pub right_artifact_id: String,
    pub left_lines: u64,
    pub right_lines: u64,
    pub changed_lines: u64,
    pub first_difference_line: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextRotation {
    pub project_id: String,
    pub task_id: String,
    pub rotation_seq: u32,
    pub reason: RotationReason,
    pub compression_requests: u32,
    pub tokens_before: u64,
    pub tokens_after: u64,
    pub actor: String,
    pub note: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct RotationDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub reason: RotationReason,
    pub actor: &'a str,
    pub note: Option<&'a str>,
    pub resource: RotationResource,
}

#[derive(Debug, Clone, Copy)]
pub struct CompressionRequestDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    /// Model and action the compression would serve (Round 26).
    pub model: &'a str,
    pub action: &'a str,
    pub resource: RotationResource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CompressionResult {
    Allowed {
        requests_used: u32,
        remaining_before_rotation: u32,
    },
    RotationRequired {
        rotation: ContextRotation,
    },
    /// An active compatibility signal or saturation marker applies: nothing is compressed, counted
    /// or rotated.
    Suppressed,
}

fn sha256_hex(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}

pub(crate) fn identity_redaction_unchecked(
    redactor: &dyn PayloadRedactor,
    project_id: &str,
    task_id: &str,
    extra: &[(&str, &str)],
) -> Result<(), StorageError> {
    let mut value = serde_json::Map::new();
    value.insert(
        "project_id".to_string(),
        Value::String(project_id.to_string()),
    );
    value.insert("task_id".to_string(), Value::String(task_id.to_string()));
    for (key, item) in extra {
        value.insert((*key).to_string(), Value::String((*item).to_string()));
    }
    let original = Value::Object(value);
    let redacted = redactor
        .redact(&original)
        .map_err(|_| StorageError::Context("context_redaction"))?;
    if redacted != original {
        return Err(StorageError::Context("context_redaction"));
    }
    Ok(())
}

fn validate_redacted_content(content: &str) -> Result<(), StorageError> {
    if content.is_empty() || content.len() > MAX_CONTEXT_ARTIFACT_BYTES || content.contains('\0') {
        return Err(StorageError::Context("context_redaction"));
    }
    Ok(())
}

fn parse_reason(value: &str) -> Result<RotationReason, StorageError> {
    RotationReason::parse(value).ok_or(StorageError::Context("context_rotation"))
}

pub(crate) fn context_error_label(error: ContextError) -> StorageError {
    match error {
        ContextError::Rule(label) => StorageError::Context(label),
    }
}

fn redact_rotation_payload(
    redactor: &dyn PayloadRedactor,
    rotation_seq: u32,
    reason: RotationReason,
    compression_requests: u32,
    resource: RotationResource,
    actor: &str,
    note: Option<&str>,
) -> Result<(Value, Option<String>), StorageError> {
    let raw = serde_json::json!({
        "rotation_seq": i64::from(rotation_seq),
        "reason": reason.as_str(),
        "compression_requests": i64::from(compression_requests),
        "tokens_before": resource.tokens_before as i64,
        "tokens_after": resource.tokens_after as i64,
        "actor": actor,
        "note": note,
    });
    let redacted = redactor
        .redact(&raw)
        .map_err(|_| StorageError::Context("context_redaction"))?;
    let object = redacted
        .as_object()
        .ok_or(StorageError::Context("context_redaction"))?;
    const ROTATION_KEYS: [&str; 7] = [
        "rotation_seq",
        "reason",
        "compression_requests",
        "tokens_before",
        "tokens_after",
        "actor",
        "note",
    ];
    if object.len() != ROTATION_KEYS.len()
        || !ROTATION_KEYS.iter().all(|key| object.contains_key(*key))
    {
        return Err(StorageError::Context("context_redaction"));
    }
    for (key, expected) in [
        ("rotation_seq", Value::from(i64::from(rotation_seq))),
        ("reason", Value::String(reason.as_str().to_string())),
        (
            "compression_requests",
            Value::from(i64::from(compression_requests)),
        ),
        ("tokens_before", Value::from(resource.tokens_before as i64)),
        ("tokens_after", Value::from(resource.tokens_after as i64)),
        ("actor", Value::String(actor.to_string())),
    ] {
        if object.get(key) != Some(&expected) {
            return Err(StorageError::Context("context_redaction"));
        }
    }
    let redacted_note = match object.get("note") {
        Some(Value::Null) => None,
        Some(Value::String(text)) => {
            if text.is_empty()
                || text.chars().count() > MAX_CONTEXT_ROTATION_NOTE_CHARS
                || text.chars().any(char::is_control)
            {
                return Err(StorageError::Context("context_redaction"));
            }
            Some(text.clone())
        }
        _ => return Err(StorageError::Context("context_redaction")),
    };
    Ok((redacted, redacted_note))
}

fn map_artifact(row: &rusqlite::Row<'_>) -> rusqlite::Result<ContextArtifact> {
    let category_text: String = row.get(3)?;
    let category = FilterCategory::parse(&category_text).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::other("unknown artifact category")),
        )
    })?;
    let availability_text: String = row.get(7)?;
    let availability = ArtifactAvailability::parse(&availability_text).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            7,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::other("unknown artifact availability")),
        )
    })?;
    Ok(ContextArtifact {
        project_id: row.get(0)?,
        task_id: row.get(1)?,
        artifact_id: row.get(2)?,
        category,
        representation: row.get(4)?,
        sha256: row.get(5)?,
        byte_len: row.get::<_, i64>(6)? as u64,
        availability,
        created_at: row.get(8)?,
        expires_at: row.get(9)?,
    })
}

fn load_artifact_row(
    conn: &Connection,
    project_id: &str,
    artifact_id: &str,
) -> Result<(ContextArtifact, Option<String>), StorageError> {
    let row = conn
        .query_row(
            "SELECT project_id, task_id, artifact_id, category, representation,
                    sha256, byte_len, availability, created_at, expires_at, content
             FROM context_artifacts
             WHERE project_id = ?1 AND artifact_id = ?2",
            params![project_id, artifact_id],
            |row| {
                let artifact = map_artifact(row)?;
                let content: Option<String> = row.get(10)?;
                Ok((artifact, content))
            },
        )
        .optional()?;
    row.ok_or(StorageError::Context("context_artifact_missing"))
}

fn load_live_content(
    conn: &Connection,
    project_id: &str,
    artifact_id: &str,
    clock: &dyn Clock,
) -> Result<(ContextArtifact, String), StorageError> {
    let (artifact, content) = load_artifact_row(conn, project_id, artifact_id)?;
    let now = clock.now_unix_seconds();
    if artifact.availability != ArtifactAvailability::Available || artifact.expires_at <= now {
        return Err(StorageError::Context("context_artifact_expired"));
    }
    let Some(content) = content else {
        return Err(StorageError::Context("context_artifact_expired"));
    };
    if content.len() as u64 != artifact.byte_len || sha256_hex(&content) != artifact.sha256 {
        return Err(StorageError::Context("context_artifact_corrupt"));
    }
    Ok((artifact, content))
}

impl Database {
    pub fn has_context_engine_schema(&self) -> Result<bool, StorageError> {
        has_context_engine_schema(&self.conn)
    }

    /// Retains a redacted project-scoped original with identity, type,
    /// representation, integrity and availability metadata.
    pub fn retain_context_artifact(
        &mut self,
        draft: ContextArtifactDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ContextArtifact, StorageError> {
        require_context_engine_schema(&self.conn)?;
        validate_identity_token("context_identity", draft.project_id, MAX_QUOTA_TOKEN_CHARS)?;
        validate_identity_token("context_identity", draft.task_id, MAX_QUOTA_TOKEN_CHARS)?;
        validate_identity_token(
            "context_identity",
            draft.artifact_id,
            MAX_CONTEXT_ARTIFACT_ID_CHARS,
        )?;
        identity_redaction_unchecked(
            redactor,
            draft.project_id,
            draft.task_id,
            &[("artifact_id", draft.artifact_id)],
        )?;
        load_task(&self.conn, draft.project_id, draft.task_id)?;
        if draft.representation != "text" && draft.representation != "json" {
            return Err(StorageError::Context("context_artifact"));
        }
        if draft.content.is_empty()
            || draft.content.len() > MAX_CONTEXT_ARTIFACT_BYTES
            || draft.content.contains('\0')
        {
            return Err(StorageError::Context("context_artifact_content"));
        }
        let now = clock.now_unix_seconds();
        if draft.expires_at <= now
            || draft.expires_at - now > MAX_CONTEXT_ARTIFACT_RETENTION_SECONDS
        {
            return Err(StorageError::Context("context_artifact_expiry"));
        }
        let payload = serde_json::json!({
            "project_id": draft.project_id,
            "task_id": draft.task_id,
            "artifact_id": draft.artifact_id,
            "category": draft.category.as_str(),
            "representation": draft.representation,
            "content": draft.content,
        });
        let redacted = redactor
            .redact(&payload)
            .map_err(|_| StorageError::Context("context_redaction"))?;
        let object = redacted
            .as_object()
            .ok_or(StorageError::Context("context_redaction"))?;
        const ARTIFACT_KEYS: [&str; 6] = [
            "project_id",
            "task_id",
            "artifact_id",
            "category",
            "representation",
            "content",
        ];
        if object.len() != ARTIFACT_KEYS.len()
            || !ARTIFACT_KEYS.iter().all(|key| object.contains_key(*key))
        {
            return Err(StorageError::Context("context_redaction"));
        }
        for (key, expected) in [
            ("project_id", Value::String(draft.project_id.to_string())),
            ("task_id", Value::String(draft.task_id.to_string())),
            ("artifact_id", Value::String(draft.artifact_id.to_string())),
            (
                "category",
                Value::String(draft.category.as_str().to_string()),
            ),
            (
                "representation",
                Value::String(draft.representation.to_string()),
            ),
        ] {
            if object.get(key) != Some(&expected) {
                return Err(StorageError::Context("context_redaction"));
            }
        }
        let content = object
            .get("content")
            .and_then(Value::as_str)
            .ok_or(StorageError::Context("context_redaction"))?
            .to_string();
        validate_redacted_content(&content)?;
        let sha256 = sha256_hex(&content);
        let byte_len = content.len() as u64;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM context_artifacts WHERE project_id = ?1 AND artifact_id = ?2)",
            params![draft.project_id, draft.artifact_id],
            |row| row.get(0),
        )?;
        if exists {
            return Err(StorageError::Context("context_artifact_exists"));
        }
        tx.execute(
            "INSERT INTO context_artifacts
                (project_id, artifact_id, task_id, category, representation,
                 content, sha256, byte_len, availability, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'available', ?9, ?10)",
            params![
                draft.project_id,
                draft.artifact_id,
                draft.task_id,
                draft.category.as_str(),
                draft.representation,
                content,
                sha256,
                byte_len as i64,
                now,
                draft.expires_at
            ],
        )?;
        tx.commit()?;
        Ok(ContextArtifact {
            project_id: draft.project_id.to_string(),
            task_id: draft.task_id.to_string(),
            artifact_id: draft.artifact_id.to_string(),
            category: draft.category,
            representation: draft.representation.to_string(),
            sha256,
            byte_len,
            availability: ArtifactAvailability::Available,
            created_at: now,
            expires_at: draft.expires_at,
        })
    }

    pub fn context_artifact_metadata(
        &self,
        project_id: &str,
        artifact_id: &str,
    ) -> Result<ContextArtifact, StorageError> {
        require_context_engine_schema(&self.conn)?;
        validate_identity_token("context_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
        validate_identity_token(
            "context_identity",
            artifact_id,
            MAX_CONTEXT_ARTIFACT_ID_CHARS,
        )?;
        let (artifact, _) = load_artifact_row(&self.conn, project_id, artifact_id)?;
        Ok(artifact)
    }

    pub fn list_context_artifacts(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ContextArtifact>, StorageError> {
        require_context_engine_schema(&self.conn)?;
        validate_identity_token("context_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
        if limit == 0 || limit > MAX_CONTEXT_ARTIFACT_LIST {
            return Err(StorageError::Context("context_artifact_limit"));
        }
        let mut stmt = self.conn.prepare(
            "SELECT project_id, task_id, artifact_id, category, representation,
                    sha256, byte_len, availability, created_at, expires_at
             FROM context_artifacts
             WHERE project_id = ?1
             ORDER BY created_at ASC, artifact_id ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![project_id, i64::from(limit)], map_artifact)?;
        let artifacts = rows.collect::<Result<Vec<_>, _>>()?;
        Ok(artifacts)
    }

    pub fn retrieve_context_artifact(
        &self,
        project_id: &str,
        artifact_id: &str,
        clock: &dyn Clock,
    ) -> Result<RetrievedArtifact, StorageError> {
        require_context_engine_schema(&self.conn)?;
        validate_identity_token("context_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
        validate_identity_token(
            "context_identity",
            artifact_id,
            MAX_CONTEXT_ARTIFACT_ID_CHARS,
        )?;
        let (artifact, content) = load_live_content(&self.conn, project_id, artifact_id, clock)?;
        Ok(RetrievedArtifact { artifact, content })
    }

    pub fn retrieve_context_artifact_range(
        &self,
        project_id: &str,
        artifact_id: &str,
        start: usize,
        end: usize,
        clock: &dyn Clock,
    ) -> Result<ArtifactRange, StorageError> {
        require_context_engine_schema(&self.conn)?;
        validate_identity_token("context_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
        validate_identity_token(
            "context_identity",
            artifact_id,
            MAX_CONTEXT_ARTIFACT_ID_CHARS,
        )?;
        let (_, content) = load_live_content(&self.conn, project_id, artifact_id, clock)?;
        if start >= end
            || end > content.len()
            || !content.is_char_boundary(start)
            || !content.is_char_boundary(end)
        {
            return Err(StorageError::Context("context_artifact_range"));
        }
        Ok(ArtifactRange {
            artifact_id: artifact_id.to_string(),
            start,
            end,
            total_bytes: content.len(),
            content: content[start..end].to_string(),
        })
    }

    pub fn context_artifact_diagnostics(
        &self,
        project_id: &str,
        artifact_id: &str,
        clock: &dyn Clock,
    ) -> Result<ArtifactDiagnostics, StorageError> {
        require_context_engine_schema(&self.conn)?;
        validate_identity_token("context_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
        validate_identity_token(
            "context_identity",
            artifact_id,
            MAX_CONTEXT_ARTIFACT_ID_CHARS,
        )?;
        let (_, content) = load_live_content(&self.conn, project_id, artifact_id, clock)?;
        let lines: Vec<String> = diagnostic_lines(&content)
            .into_iter()
            .map(str::to_string)
            .collect();
        Ok(ArtifactDiagnostics {
            artifact_id: artifact_id.to_string(),
            matched: lines.len(),
            lines,
        })
    }

    pub fn context_artifact_field(
        &self,
        project_id: &str,
        artifact_id: &str,
        field: &str,
        clock: &dyn Clock,
    ) -> Result<ArtifactField, StorageError> {
        require_context_engine_schema(&self.conn)?;
        validate_identity_token("context_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
        validate_identity_token(
            "context_identity",
            artifact_id,
            MAX_CONTEXT_ARTIFACT_ID_CHARS,
        )?;
        validate_identity_token(
            "context_artifact_field",
            field,
            MAX_CONTEXT_ARTIFACT_FIELD_CHARS,
        )?;
        let (artifact, content) = load_live_content(&self.conn, project_id, artifact_id, clock)?;
        if artifact.representation != "json" {
            return Err(StorageError::Context("context_artifact_field"));
        }
        let parsed: Value = serde_json::from_str(&content)
            .map_err(|_| StorageError::Context("context_artifact_field"))?;
        let value = parsed
            .as_object()
            .and_then(|object| object.get(field))
            .cloned()
            .ok_or(StorageError::Context("context_artifact_field"))?;
        Ok(ArtifactField {
            artifact_id: artifact_id.to_string(),
            field: field.to_string(),
            value,
        })
    }

    pub fn compare_context_artifacts(
        &self,
        project_id: &str,
        left_artifact_id: &str,
        right_artifact_id: &str,
        clock: &dyn Clock,
    ) -> Result<ArtifactComparison, StorageError> {
        require_context_engine_schema(&self.conn)?;
        validate_identity_token("context_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
        validate_identity_token(
            "context_identity",
            left_artifact_id,
            MAX_CONTEXT_ARTIFACT_ID_CHARS,
        )?;
        validate_identity_token(
            "context_identity",
            right_artifact_id,
            MAX_CONTEXT_ARTIFACT_ID_CHARS,
        )?;
        let (_, left) = load_live_content(&self.conn, project_id, left_artifact_id, clock)?;
        let (_, right) = load_live_content(&self.conn, project_id, right_artifact_id, clock)?;
        let left_lines: Vec<&str> = left.split('\n').collect();
        let right_lines: Vec<&str> = right.split('\n').collect();
        let max_len = left_lines.len().max(right_lines.len());
        let mut changed_lines = 0u64;
        let mut first_difference_line = None;
        for index in 0..max_len {
            let differs = left_lines.get(index) != right_lines.get(index);
            if differs {
                changed_lines += 1;
                if first_difference_line.is_none() {
                    first_difference_line = Some(index as u64 + 1);
                }
            }
        }
        Ok(ArtifactComparison {
            left_artifact_id: left_artifact_id.to_string(),
            right_artifact_id: right_artifact_id.to_string(),
            left_lines: left_lines.len() as u64,
            right_lines: right_lines.len() as u64,
            changed_lines,
            first_difference_line,
        })
    }

    /// Marks expired artifacts unavailable and clears their content while
    /// keeping identity, type, representation and integrity metadata.
    pub fn prune_expired_context_artifacts(
        &mut self,
        project_id: &str,
        clock: &dyn Clock,
    ) -> Result<u64, StorageError> {
        require_context_engine_schema(&self.conn)?;
        validate_identity_token("context_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE context_artifacts
             SET availability = 'expired', content = NULL
             WHERE project_id = ?1 AND availability = 'available' AND expires_at <= ?2",
            params![project_id, now],
        )?;
        tx.commit()?;
        Ok(changed as u64)
    }

    pub(crate) fn compression_count(
        conn: &Connection,
        project_id: &str,
        task_id: &str,
    ) -> Result<u32, StorageError> {
        let count: Option<i64> = conn
            .query_row(
                "SELECT compression_requests FROM context_rotation_state
                 WHERE project_id = ?1 AND task_id = ?2",
                params![project_id, task_id],
                |row| row.get(0),
            )
            .optional()?;
        let count = count.unwrap_or(0);
        u32::try_from(count).map_err(|_| StorageError::Context("context_compression"))
    }

    /// Records one semantic compression request. The first three requests are
    /// allowed; a request when three are already recorded returns a rotation
    /// decision (recording the rotation and resetting the counter) instead of
    /// performing compression. No task status, version or authority changes.
    pub fn request_semantic_compression(
        &mut self,
        draft: CompressionRequestDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CompressionResult, StorageError> {
        require_context_engine_schema(&self.conn)?;
        validate_context_identity(draft.project_id, draft.task_id)?;
        require_compression_signal_schema(&self.conn)?;
        validate_signal_token(draft.model)?;
        validate_signal_token(draft.action)?;
        identity_redaction_unchecked(redactor, draft.project_id, draft.task_id, &[])?;
        let task = load_task(&self.conn, draft.project_id, draft.task_id)?;
        draft.resource.validate().map_err(context_error_label)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if compression_suppressed(
            &tx,
            draft.project_id,
            draft.task_id,
            draft.model,
            draft.action,
        )? {
            return Ok(CompressionResult::Suppressed);
        }
        let previous = Self::compression_count(&tx, draft.project_id, draft.task_id)?;
        let decision = evaluate_compression_request(previous).map_err(context_error_label)?;
        match decision {
            CompressionDecision::Allowed {
                requests_used,
                remaining_before_rotation,
            } => {
                tx.execute(
                    "INSERT INTO context_rotation_state
                        (project_id, task_id, compression_requests, updated_at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(project_id, task_id) DO UPDATE SET
                        compression_requests = excluded.compression_requests,
                        updated_at = excluded.updated_at",
                    params![draft.project_id, draft.task_id, requests_used, now],
                )?;
                tx.commit()?;
                Ok(CompressionResult::Allowed {
                    requests_used,
                    remaining_before_rotation,
                })
            }
            CompressionDecision::RotationRequired {
                requests_used,
                reason,
            } => {
                let next_seq: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(rotation_seq), 0) + 1 FROM context_rotations
                     WHERE project_id = ?1 AND task_id = ?2",
                    params![draft.project_id, draft.task_id],
                    |row| row.get(0),
                )?;
                let rotation_seq = u32::try_from(next_seq)
                    .map_err(|_| StorageError::Context("context_rotation"))?;
                let (payload, redacted_note) = redact_rotation_payload(
                    redactor,
                    rotation_seq,
                    reason,
                    requests_used,
                    draft.resource,
                    AUTO_ROTATION_ACTOR,
                    None,
                )?;
                tx.execute(
                    "INSERT INTO context_rotations
                        (project_id, task_id, rotation_seq, reason, compression_requests,
                         tokens_before, tokens_after, actor, note, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        draft.project_id,
                        draft.task_id,
                        i64::from(rotation_seq),
                        reason.as_str(),
                        i64::from(requests_used),
                        draft.resource.tokens_before as i64,
                        draft.resource.tokens_after as i64,
                        AUTO_ROTATION_ACTOR,
                        redacted_note,
                        now
                    ],
                )?;
                tx.execute(
                    "INSERT INTO context_rotation_state
                        (project_id, task_id, compression_requests, updated_at)
                     VALUES (?1, ?2, 0, ?3)
                     ON CONFLICT(project_id, task_id) DO UPDATE SET
                        compression_requests = 0,
                        updated_at = excluded.updated_at",
                    params![draft.project_id, draft.task_id, now],
                )?;
                let payload_json = serde_json::to_string(&payload)?;
                insert_event_row_tx(
                    &tx,
                    draft.project_id,
                    draft.task_id,
                    EventType::ContextRotated,
                    payload,
                    &payload_json,
                    task.version,
                    now,
                )?;
                tx.commit()?;
                Ok(CompressionResult::RotationRequired {
                    rotation: ContextRotation {
                        project_id: draft.project_id.to_string(),
                        task_id: draft.task_id.to_string(),
                        rotation_seq,
                        reason,
                        compression_requests: requests_used,
                        tokens_before: draft.resource.tokens_before,
                        tokens_after: draft.resource.tokens_after,
                        actor: AUTO_ROTATION_ACTOR.to_string(),
                        note: redacted_note,
                        created_at: now,
                    },
                })
            }
        }
    }

    pub fn compression_request_state(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<u32, StorageError> {
        require_context_engine_schema(&self.conn)?;
        validate_context_identity(project_id, task_id)?;
        load_task(&self.conn, project_id, task_id)?;
        Self::compression_count(&self.conn, project_id, task_id)
    }

    /// Records a caller-supplied rotation (manual or a recorded earlier-rotation
    /// reason), resets the compression counter and appends the `context_rotated`
    /// event in one transaction. The fourth-request reason is reserved for the
    /// counter path. No task status, version, lease or authority changes.
    pub fn rotate_context(
        &mut self,
        draft: RotationDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ContextRotation, StorageError> {
        require_context_engine_schema(&self.conn)?;
        validate_context_identity(draft.project_id, draft.task_id)?;
        validate_identity_token(
            "context_identity",
            draft.actor,
            MAX_CONTEXT_ROTATION_ACTOR_CHARS,
        )?;
        identity_redaction_unchecked(
            redactor,
            draft.project_id,
            draft.task_id,
            &[("actor", draft.actor)],
        )?;
        let task = load_task(&self.conn, draft.project_id, draft.task_id)?;
        if !draft.reason.is_caller_supplied() {
            return Err(StorageError::Context("context_rotation_reason"));
        }
        if let Some(note) = draft.note
            && (note.is_empty()
                || note.chars().count() > MAX_CONTEXT_ROTATION_NOTE_CHARS
                || note.chars().any(char::is_control))
        {
            return Err(StorageError::Context("context_rotation_note"));
        }
        draft.resource.validate().map_err(context_error_label)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous = Self::compression_count(&tx, draft.project_id, draft.task_id)?;
        let next_seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(rotation_seq), 0) + 1 FROM context_rotations
             WHERE project_id = ?1 AND task_id = ?2",
            params![draft.project_id, draft.task_id],
            |row| row.get(0),
        )?;
        let rotation_seq =
            u32::try_from(next_seq).map_err(|_| StorageError::Context("context_rotation"))?;
        let (payload, redacted_note) = redact_rotation_payload(
            redactor,
            rotation_seq,
            draft.reason,
            previous,
            draft.resource,
            draft.actor,
            draft.note,
        )?;
        tx.execute(
            "INSERT INTO context_rotations
                (project_id, task_id, rotation_seq, reason, compression_requests,
                 tokens_before, tokens_after, actor, note, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                draft.project_id,
                draft.task_id,
                i64::from(rotation_seq),
                draft.reason.as_str(),
                i64::from(previous),
                draft.resource.tokens_before as i64,
                draft.resource.tokens_after as i64,
                draft.actor,
                redacted_note,
                now
            ],
        )?;
        tx.execute(
            "INSERT INTO context_rotation_state
                (project_id, task_id, compression_requests, updated_at)
             VALUES (?1, ?2, 0, ?3)
             ON CONFLICT(project_id, task_id) DO UPDATE SET
                compression_requests = 0,
                updated_at = excluded.updated_at",
            params![draft.project_id, draft.task_id, now],
        )?;
        let payload_json = serde_json::to_string(&payload)?;
        insert_event_row_tx(
            &tx,
            draft.project_id,
            draft.task_id,
            EventType::ContextRotated,
            payload,
            &payload_json,
            task.version,
            now,
        )?;
        tx.commit()?;
        Ok(ContextRotation {
            project_id: draft.project_id.to_string(),
            task_id: draft.task_id.to_string(),
            rotation_seq,
            reason: draft.reason,
            compression_requests: previous,
            tokens_before: draft.resource.tokens_before,
            tokens_after: draft.resource.tokens_after,
            actor: draft.actor.to_string(),
            note: redacted_note,
            created_at: now,
        })
    }

    /// Deterministic bounded listing of the latest 64 rotations in ascending
    /// rotation-sequence order.
    pub fn list_context_rotations(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<ContextRotation>, StorageError> {
        require_context_engine_schema(&self.conn)?;
        validate_context_identity(project_id, task_id)?;
        load_task(&self.conn, project_id, task_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT project_id, task_id, rotation_seq, reason, compression_requests,
                    tokens_before, tokens_after, actor, note, created_at
             FROM (
                SELECT project_id, task_id, rotation_seq, reason, compression_requests,
                       tokens_before, tokens_after, actor, note, created_at
                FROM context_rotations
                WHERE project_id = ?1 AND task_id = ?2
                ORDER BY rotation_seq DESC
                LIMIT ?3
             )
             ORDER BY rotation_seq ASC",
        )?;
        let rows = stmt.query_map(
            params![project_id, task_id, MAX_CONTEXT_ROTATIONS as i64],
            |row| {
                let reason_text: String = row.get(3)?;
                let reason = RotationReason::parse(&reason_text).ok_or_else(|| {
                    rusqlite::Error::FromSqlConversionFailure(
                        3,
                        rusqlite::types::Type::Text,
                        Box::new(std::io::Error::other("unknown rotation reason")),
                    )
                })?;
                Ok(ContextRotation {
                    project_id: row.get(0)?,
                    task_id: row.get(1)?,
                    rotation_seq: row.get(2)?,
                    reason,
                    compression_requests: row.get(4)?,
                    tokens_before: row.get::<_, i64>(5)? as u64,
                    tokens_after: row.get::<_, i64>(6)? as u64,
                    actor: row.get(7)?,
                    note: row.get(8)?,
                    created_at: row.get(9)?,
                })
            },
        )?;
        let mut rotations = rows.collect::<Result<Vec<_>, _>>()?;
        rotations.sort_by_key(|rotation| rotation.rotation_seq);
        Ok(rotations)
    }
}

/// Parses a stored rotation reason with the fixed failure label.
pub fn parse_rotation_reason(value: &str) -> Result<RotationReason, StorageError> {
    parse_reason(value)
}
