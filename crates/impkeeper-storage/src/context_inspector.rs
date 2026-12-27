//! WP07 slice 4: append-only labelled cache observations and the authorized
//! read-only context inspector.
//!
//! Every API is an explicit trusted-host call, fails closed on schema 19, a
//! missing table or a drifted column list with `context_cache_schema`,
//! validates identities, shapes and redaction before any write or return, and
//! never calls a provider, model, worker or network.

use impkeeper_context::{
    CacheMeasurementInput, CacheMeasurementLabel, ContextError, ContextProfileName,
    INSPECTOR_SECTION_KINDS, InspectorSectionKind, MAX_INSPECTOR_SECTIONS, OrderedContext,
    ProfileSettings, RotationReason, estimate_tokens, measure_cache_usage,
    validate_inspector_section_input,
};
use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::compression_signals::{
    CompressionSaturation, CompressionSignal, list_active_saturations, list_active_signals,
    require_compression_signal_schema,
};
use crate::context_engine::{require_context_engine_schema, validate_context_identity};
use crate::context_profiles::{require_context_profile_schema, resolve_profile_record};
use crate::db::{Database, load_task};
use crate::error::StorageError;
use crate::orchestrator::table_exists;
use crate::quota::validate_token;

pub const CONTEXT_CACHE_SCHEMA_REASON: &str = "context_cache_schema";
pub const CONTEXT_CACHE_TABLES: [&str; 1] = ["context_cache_observations"];
pub const MAX_CACHE_OBSERVATIONS: usize = 64;
const MAX_CACHE_ACTOR_CHARS: usize = 128;
const CONTEXT_CACHE_COLUMNS: [&str; 12] = [
    "project_id",
    "task_id",
    "observation_seq",
    "label",
    "cache_read_tokens",
    "cache_write_tokens",
    "uncached_input_tokens",
    "estimated_input_tokens",
    "cache_hit_rate_percent",
    "prefix_sha256",
    "actor",
    "created_at",
];

pub(crate) fn has_context_cache_schema(conn: &Connection) -> Result<bool, StorageError> {
    if !table_exists(conn, CONTEXT_CACHE_TABLES[0])? {
        return Ok(false);
    }
    let mut stmt = conn.prepare("PRAGMA table_info(context_cache_observations)")?;
    let columns: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    if columns != CONTEXT_CACHE_COLUMNS {
        return Err(StorageError::Context(CONTEXT_CACHE_SCHEMA_REASON));
    }
    Ok(true)
}

pub(crate) fn require_context_cache_schema(conn: &Connection) -> Result<(), StorageError> {
    if !has_context_cache_schema(conn)? {
        return Err(StorageError::Context(CONTEXT_CACHE_SCHEMA_REASON));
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

fn context_error(error: ContextError) -> StorageError {
    match error {
        ContextError::Rule(label) => StorageError::Context(label),
    }
}

fn validate_prefix_digest(value: &str) -> Result<(), StorageError> {
    if value.len() != 64
        || !value
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    {
        return Err(StorageError::Context("context_cache_input"));
    }
    Ok(())
}

fn redact_checked(
    redactor: &dyn PayloadRedactor,
    payload: &Value,
    label: &'static str,
) -> Result<(), StorageError> {
    let redacted = redactor
        .redact(payload)
        .map_err(|_| StorageError::Context(label))?;
    if &redacted != payload {
        return Err(StorageError::Context(label));
    }
    Ok(())
}

fn option_u64(value: Option<i64>, label: &'static str) -> Result<Option<u64>, StorageError> {
    match value {
        Some(value) => Ok(Some(
            u64::try_from(value).map_err(|_| StorageError::Context(label))?,
        )),
        None => Ok(None),
    }
}

fn parse_measurement_label(value: &str) -> Result<CacheMeasurementLabel, StorageError> {
    match value {
        "provider_reported" => Ok(CacheMeasurementLabel::ProviderReported),
        "estimated" => Ok(CacheMeasurementLabel::Estimated),
        _ => Err(StorageError::Context("context_cache_input")),
    }
}

/// Stable SHA-256 hex digest over the serialized stable prefix (instructions
/// and tool definitions) of an ordered context. Fails closed with
/// `context_cache_input` when the recorded boundary exceeds the serialized
/// length.
pub fn context_stable_prefix_sha256(ordered: &OrderedContext) -> Result<String, StorageError> {
    let prefix = ordered
        .serialized
        .as_bytes()
        .get(..ordered.stable_prefix_bytes)
        .ok_or(StorageError::Context("context_cache_input"))?;
    let mut hasher = Sha256::new();
    hasher.update(prefix);
    Ok(hex::encode(hasher.finalize()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheObservationDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub actor: &'a str,
    pub prefix_sha256: &'a str,
    pub measurement: CacheMeasurementInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CacheObservation {
    pub project_id: String,
    pub task_id: String,
    pub observation_seq: u32,
    pub label: CacheMeasurementLabel,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub uncached_input_tokens: Option<u64>,
    pub estimated_input_tokens: Option<u64>,
    pub cache_hit_rate_percent: Option<u64>,
    pub prefix_sha256: String,
    pub actor: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InspectorSectionDraft<'a> {
    pub kind: InspectorSectionKind,
    pub name: &'a str,
    pub detail: &'a str,
    pub token_estimate: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextInspectorDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub sections: &'a [InspectorSectionDraft<'a>],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InspectorCompositionEntry {
    pub layer: String,
    pub token_estimate: u64,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InspectorSection {
    pub kind: InspectorSectionKind,
    pub name: String,
    pub detail: String,
    pub token_estimate: Option<u64>,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InspectorRotationReason {
    pub rotation_seq: u32,
    pub reason: RotationReason,
    pub actor: String,
    pub tokens_before: u64,
    pub tokens_after: u64,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InspectorUsage {
    pub estimated_input_tokens: Option<u64>,
    pub estimate_label: String,
    pub provider_reported_input_tokens: Option<u64>,
    pub provider_reported_count: u64,
    pub report_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InspectorCacheSummary {
    pub observation_count: u64,
    pub provider_reported_count: u64,
    pub estimated_count: u64,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub uncached_input_tokens: Option<u64>,
    pub estimated_input_tokens: Option<u64>,
    pub cache_hit_rate_percent: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InspectorSavings {
    pub estimated_tokens_saved: Option<u64>,
    pub label: String,
    pub fixture_only: bool,
    pub production_savings_claim: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextInspector {
    pub project_id: String,
    pub task_id: String,
    pub contract_version: u32,
    pub composition: Vec<InspectorCompositionEntry>,
    pub sections: Vec<InspectorSection>,
    pub profile: ContextProfileName,
    pub profile_settings: ProfileSettings,
    pub compression_requests_used: u32,
    pub rotation_reasons: Vec<InspectorRotationReason>,
    pub usage: InspectorUsage,
    pub cache: InspectorCacheSummary,
    pub estimated_savings: InspectorSavings,
    pub manual_rotation_supported: bool,
    /// Active signals of the project (Round 26); recorded evidence only.
    pub compression_signals: Vec<CompressionSignal>,
    /// Active markers that suppress all compression for this task.
    pub compression_saturations: Vec<CompressionSaturation>,
}

impl Database {
    pub fn has_context_cache_schema(&self) -> Result<bool, StorageError> {
        has_context_cache_schema(&self.conn)
    }

    /// Records one labelled cache observation after schema, identity, actor,
    /// prefix-digest, measurement and fail-closed redaction validation in one
    /// immediate transaction. No task row, status, version or event changes.
    pub fn record_cache_observation(
        &mut self,
        draft: CacheObservationDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CacheObservation, StorageError> {
        require_context_cache_schema(&self.conn)?;
        validate_context_identity(draft.project_id, draft.task_id)?;
        validate_identity_token("context_identity", draft.actor, MAX_CACHE_ACTOR_CHARS)?;
        validate_prefix_digest(draft.prefix_sha256)?;
        let measurement = measure_cache_usage(&draft.measurement).map_err(context_error)?;
        load_task(&self.conn, draft.project_id, draft.task_id)?;
        let identity_payload = json!({
            "project_id": draft.project_id,
            "task_id": draft.task_id,
            "actor": draft.actor,
            "prefix_sha256": draft.prefix_sha256,
        });
        redact_checked(redactor, &identity_payload, "context_cache_redaction")?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let next_seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(observation_seq), 0) + 1 FROM context_cache_observations
             WHERE project_id = ?1 AND task_id = ?2",
            params![draft.project_id, draft.task_id],
            |row| row.get(0),
        )?;
        let observation_seq =
            u32::try_from(next_seq).map_err(|_| StorageError::Context("context_cache_input"))?;
        tx.execute(
            "INSERT INTO context_cache_observations
                (project_id, task_id, observation_seq, label, cache_read_tokens,
                 cache_write_tokens, uncached_input_tokens, estimated_input_tokens,
                 cache_hit_rate_percent, prefix_sha256, actor, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                draft.project_id,
                draft.task_id,
                i64::from(observation_seq),
                measurement.label.as_str(),
                measurement.cache_read_tokens.map(|value| value as i64),
                measurement.cache_write_tokens.map(|value| value as i64),
                measurement.uncached_input_tokens.map(|value| value as i64),
                measurement.estimated_input_tokens.map(|value| value as i64),
                measurement.cache_hit_rate_percent.map(|value| value as i64),
                draft.prefix_sha256,
                draft.actor,
                now,
            ],
        )?;
        tx.commit()?;
        Ok(CacheObservation {
            project_id: draft.project_id.to_string(),
            task_id: draft.task_id.to_string(),
            observation_seq,
            label: measurement.label,
            cache_read_tokens: measurement.cache_read_tokens,
            cache_write_tokens: measurement.cache_write_tokens,
            uncached_input_tokens: measurement.uncached_input_tokens,
            estimated_input_tokens: measurement.estimated_input_tokens,
            cache_hit_rate_percent: measurement.cache_hit_rate_percent,
            prefix_sha256: draft.prefix_sha256.to_string(),
            actor: draft.actor.to_string(),
            created_at: now,
        })
    }

    /// Deterministic bounded listing of the latest 64 cache observations in
    /// ascending observation-sequence order.
    pub fn list_cache_observations(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<CacheObservation>, StorageError> {
        require_context_cache_schema(&self.conn)?;
        validate_context_identity(project_id, task_id)?;
        load_task(&self.conn, project_id, task_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT project_id, task_id, observation_seq, label, cache_read_tokens,
                    cache_write_tokens, uncached_input_tokens, estimated_input_tokens,
                    cache_hit_rate_percent, prefix_sha256, actor, created_at
             FROM (
                SELECT project_id, task_id, observation_seq, label, cache_read_tokens,
                       cache_write_tokens, uncached_input_tokens, estimated_input_tokens,
                       cache_hit_rate_percent, prefix_sha256, actor, created_at
                FROM context_cache_observations
                WHERE project_id = ?1 AND task_id = ?2
                ORDER BY observation_seq DESC
                LIMIT ?3
             )
             ORDER BY observation_seq ASC",
        )?;
        let rows = stmt.query_map(
            params![project_id, task_id, MAX_CACHE_OBSERVATIONS as i64],
            |row| {
                let label_text: String = row.get(3)?;
                let label = parse_measurement_label(&label_text).map_err(|_| {
                    rusqlite::Error::FromSqlConversionFailure(
                        3,
                        rusqlite::types::Type::Text,
                        Box::new(std::io::Error::other("unknown cache label")),
                    )
                })?;
                Ok(CacheObservation {
                    project_id: row.get(0)?,
                    task_id: row.get(1)?,
                    observation_seq: row.get(2)?,
                    label,
                    cache_read_tokens: option_u64(row.get(4)?, "context_cache_input")
                        .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(4, 0))?,
                    cache_write_tokens: option_u64(row.get(5)?, "context_cache_input")
                        .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(5, 0))?,
                    uncached_input_tokens: option_u64(row.get(6)?, "context_cache_input")
                        .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(6, 0))?,
                    estimated_input_tokens: option_u64(row.get(7)?, "context_cache_input")
                        .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(7, 0))?,
                    cache_hit_rate_percent: option_u64(row.get(8)?, "context_cache_input")
                        .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(8, 0))?,
                    prefix_sha256: row.get(9)?,
                    actor: row.get(10)?,
                    created_at: row.get(11)?,
                })
            },
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Read-only authorized context inspector over stored engine state and
    /// host-declared authorized source sections. Fails closed on schema 17/18/19
    /// gates, identity, section shape, missing task and any redactor change on
    /// the complete returned payload. Excludes secrets, protected internals,
    /// hidden reasoning and provider session/cache/reasoning handles.
    pub fn context_inspector(
        &self,
        draft: ContextInspectorDraft<'_>,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ContextInspector, StorageError> {
        require_context_engine_schema(&self.conn)?;
        require_context_profile_schema(&self.conn)?;
        require_context_cache_schema(&self.conn)?;
        require_compression_signal_schema(&self.conn)?;
        validate_context_identity(draft.project_id, draft.task_id)?;
        if draft.sections.len() > MAX_INSPECTOR_SECTIONS {
            return Err(StorageError::Context("context_inspector_input"));
        }
        let mut seen: Vec<(InspectorSectionKind, &str)> = Vec::with_capacity(draft.sections.len());
        for section in draft.sections {
            validate_inspector_section_input(section.name, section.detail, section.token_estimate)
                .map_err(context_error)?;
            if seen
                .iter()
                .any(|(kind, name)| *kind == section.kind && *name == section.name)
            {
                return Err(StorageError::Context("context_inspector_input"));
            }
            seen.push((section.kind, section.name));
        }
        load_task(&self.conn, draft.project_id, draft.task_id)?;
        let resolved = resolve_profile_record(&self.conn, draft.project_id, draft.task_id, None)?;
        let compression_requests_used =
            Database::compression_count(&self.conn, draft.project_id, draft.task_id)?;
        let rotations = self.list_context_rotations(draft.project_id, draft.task_id)?;
        let rotation_reasons = rotations
            .into_iter()
            .map(|rotation| InspectorRotationReason {
                rotation_seq: rotation.rotation_seq,
                reason: rotation.reason,
                actor: rotation.actor,
                tokens_before: rotation.tokens_before,
                tokens_after: rotation.tokens_after,
                created_at: rotation.created_at,
            })
            .collect::<Vec<_>>();

        let (artifact_count, artifact_bytes): (i64, i64) = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(byte_len), 0)
             FROM context_artifacts
             WHERE project_id = ?1 AND task_id = ?2 AND availability = 'available'",
            params![draft.project_id, draft.task_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let artifact_tokens = if artifact_count > 0 {
            Some(estimate_tokens(artifact_bytes.max(0) as usize))
        } else {
            None
        };

        let cache_row = self.conn.query_row(
            "SELECT COUNT(*),
                    COALESCE(SUM(CASE WHEN label = 'provider_reported' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN label = 'estimated' THEN 1 ELSE 0 END), 0),
                    SUM(cache_read_tokens), SUM(cache_write_tokens),
                    SUM(uncached_input_tokens), SUM(estimated_input_tokens)
             FROM context_cache_observations
             WHERE project_id = ?1 AND task_id = ?2",
            params![draft.project_id, draft.task_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                ))
            },
        )?;
        let cache = InspectorCacheSummary {
            observation_count: u64::try_from(cache_row.0)
                .map_err(|_| StorageError::Context("context_cache_input"))?,
            provider_reported_count: u64::try_from(cache_row.1)
                .map_err(|_| StorageError::Context("context_cache_input"))?,
            estimated_count: u64::try_from(cache_row.2)
                .map_err(|_| StorageError::Context("context_cache_input"))?,
            cache_read_tokens: option_u64(cache_row.3, "context_cache_input")?,
            cache_write_tokens: option_u64(cache_row.4, "context_cache_input")?,
            uncached_input_tokens: option_u64(cache_row.5, "context_cache_input")?,
            estimated_input_tokens: option_u64(cache_row.6, "context_cache_input")?,
            cache_hit_rate_percent: None,
        };
        let provider_input = match (
            cache.cache_read_tokens,
            cache.cache_write_tokens,
            cache.uncached_input_tokens,
        ) {
            (Some(read), Some(write), Some(uncached)) if cache.provider_reported_count > 0 => Some(
                read.checked_add(write)
                    .and_then(|value| value.checked_add(uncached))
                    .filter(|value| *value > 0)
                    .ok_or(StorageError::Context("context_cache_input"))?,
            ),
            (Some(_), Some(_), Some(_)) => None,
            _ => None,
        };
        let hit_rate = match (
            provider_input,
            cache.cache_read_tokens,
            cache.provider_reported_count,
        ) {
            (Some(total), Some(read), count) if count > 0 => Some(
                read.checked_mul(100)
                    .ok_or(StorageError::Context("context_cache_input"))?
                    / total,
            ),
            _ => None,
        };
        let cache = InspectorCacheSummary {
            cache_hit_rate_percent: hit_rate,
            ..cache
        };

        let mut sections: Vec<InspectorSection> = draft
            .sections
            .iter()
            .map(|section| InspectorSection {
                kind: section.kind,
                name: section.name.to_string(),
                detail: section.detail.to_string(),
                token_estimate: section.token_estimate,
                label: "estimate".to_string(),
            })
            .collect();
        sections.sort_by(|left, right| {
            (left.kind.order(), left.name.as_str()).cmp(&(right.kind.order(), right.name.as_str()))
        });

        let mut composition = Vec::new();
        let mut estimated_input_tokens: Option<u64> = None;
        for kind in INSPECTOR_SECTION_KINDS {
            let mut sum: Option<u64> = None;
            for section in sections.iter().filter(|section| section.kind == kind) {
                if let Some(estimate) = section.token_estimate {
                    sum = Some(
                        sum.unwrap_or(0)
                            .checked_add(estimate)
                            .ok_or(StorageError::Context("context_inspector_input"))?,
                    );
                }
            }
            if let Some(token_estimate) = sum {
                composition.push(InspectorCompositionEntry {
                    layer: kind.as_str().to_string(),
                    token_estimate,
                    label: "estimate".to_string(),
                });
                estimated_input_tokens = Some(
                    estimated_input_tokens
                        .unwrap_or(0)
                        .checked_add(token_estimate)
                        .ok_or(StorageError::Context("context_inspector_input"))?,
                );
            }
        }
        if let Some(token_estimate) = artifact_tokens {
            composition.push(InspectorCompositionEntry {
                layer: "retained_artifacts".to_string(),
                token_estimate,
                label: "estimate".to_string(),
            });
            estimated_input_tokens = Some(
                estimated_input_tokens
                    .unwrap_or(0)
                    .checked_add(token_estimate)
                    .ok_or(StorageError::Context("context_inspector_input"))?,
            );
        }

        let mut estimated_tokens_saved: Option<u64> = None;
        for section in sections
            .iter()
            .filter(|section| section.kind == InspectorSectionKind::Savings)
        {
            if let Some(estimate) = section.token_estimate {
                estimated_tokens_saved = Some(
                    estimated_tokens_saved
                        .unwrap_or(0)
                        .checked_add(estimate)
                        .ok_or(StorageError::Context("context_inspector_input"))?,
                );
            }
        }

        let inspector = ContextInspector {
            project_id: draft.project_id.to_string(),
            task_id: draft.task_id.to_string(),
            contract_version: impkeeper_core::CONTEXT_ENGINE_CONTRACT_VERSION,
            composition,
            sections,
            profile: resolved.profile,
            profile_settings: resolved.settings,
            compression_requests_used,
            rotation_reasons,
            usage: InspectorUsage {
                estimated_input_tokens,
                estimate_label: "estimate".to_string(),
                provider_reported_input_tokens: provider_input,
                provider_reported_count: cache.provider_reported_count,
                report_label: "provider_reported".to_string(),
            },
            cache,
            estimated_savings: InspectorSavings {
                estimated_tokens_saved,
                label: "fixture_estimate".to_string(),
                fixture_only: true,
                production_savings_claim: false,
            },
            manual_rotation_supported: true,
            compression_signals: list_active_signals(&self.conn, draft.project_id)?,
            compression_saturations: list_active_saturations(
                &self.conn,
                draft.project_id,
                draft.task_id,
            )?,
        };
        let payload = serde_json::to_value(&inspector)?;
        redact_checked(redactor, &payload, "context_inspector_redaction")?;
        Ok(inspector)
    }
}
