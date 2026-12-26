//! WP06 slice 5: labelled quota and cost telemetry evidence emitted into the
//! existing event stream for WP10. No new table or migration is needed; every
//! API is an explicit trusted-host call, never invokes a provider, model,
//! worker or network, and stores no prompt or raw-output body.

use std::collections::BTreeMap;

use impkeeper_core::clock::Clock;
use impkeeper_core::event::EventType;
use impkeeper_core::quota::{
    MAX_QUOTA_TOKEN_CHARS, MAX_TELEMETRY_COST_MICROS, MAX_TELEMETRY_NOTE_CHARS, MAX_TELEMETRY_PAGE,
    MAX_TELEMETRY_PRICING_VERSION_CHARS, MAX_TELEMETRY_RATE_MICROS, TelemetryLabel,
    TelemetryPricingRates, TelemetryTokens, calculate_telemetry_cost_micros,
    validate_telemetry_tokens,
};
use impkeeper_core::redaction::PayloadRedactor;
use rusqlite::{TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::db::{Database, insert_event_row_tx, load_task};
use crate::error::StorageError;
use crate::quota::validate_token;

pub const TELEMETRY_LABEL_ORDER: [TelemetryLabel; 5] = [
    TelemetryLabel::Measured,
    TelemetryLabel::ProviderReported,
    TelemetryLabel::Calculated,
    TelemetryLabel::Estimated,
    TelemetryLabel::Unknown,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PricingSnapshotDraft<'a> {
    pub version: &'a str,
    pub currency: &'a str,
    pub rates: TelemetryPricingRates,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CostEvidenceDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub token_label: TelemetryLabel,
    pub tokens: TelemetryTokens,
    pub cost_label: TelemetryLabel,
    pub cost_micros: Option<u64>,
    pub pricing: Option<PricingSnapshotDraft<'a>>,
    pub note: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostEvidenceRecord {
    pub seq: i64,
    pub project_id: String,
    pub task_id: String,
    pub state_version: u32,
    pub recorded_at: i64,
    pub token_label: TelemetryLabel,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub uncached_tokens: Option<u64>,
    pub cost_label: TelemetryLabel,
    pub cost_micros: Option<u64>,
    pub pricing_snapshot_version: Option<String>,
    pub pricing_currency: Option<String>,
    pub pricing_input_micros_per_million: Option<u64>,
    pub pricing_output_micros_per_million: Option<u64>,
    pub pricing_cache_read_micros_per_million: Option<u64>,
    pub pricing_cache_write_micros_per_million: Option<u64>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CostEvidencePayload {
    pub(crate) token_label: TelemetryLabel,
    pub(crate) input_tokens: Option<u64>,
    pub(crate) output_tokens: Option<u64>,
    pub(crate) reasoning_tokens: Option<u64>,
    pub(crate) cache_read_tokens: Option<u64>,
    pub(crate) cache_write_tokens: Option<u64>,
    pub(crate) uncached_tokens: Option<u64>,
    pub(crate) cost_label: TelemetryLabel,
    pub(crate) cost_micros: Option<u64>,
    pub(crate) pricing_snapshot_version: Option<String>,
    pub(crate) pricing_currency: Option<String>,
    pub(crate) pricing_input_micros_per_million: Option<u64>,
    pub(crate) pricing_output_micros_per_million: Option<u64>,
    pub(crate) pricing_cache_read_micros_per_million: Option<u64>,
    pub(crate) pricing_cache_write_micros_per_million: Option<u64>,
    pub(crate) note: Option<String>,
}

impl CostEvidencePayload {
    fn into_record(
        self,
        seq: i64,
        project_id: String,
        task_id: String,
        state_version: u32,
        recorded_at: i64,
    ) -> CostEvidenceRecord {
        CostEvidenceRecord {
            seq,
            project_id,
            task_id,
            state_version,
            recorded_at,
            token_label: self.token_label,
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            reasoning_tokens: self.reasoning_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_write_tokens: self.cache_write_tokens,
            uncached_tokens: self.uncached_tokens,
            cost_label: self.cost_label,
            cost_micros: self.cost_micros,
            pricing_snapshot_version: self.pricing_snapshot_version,
            pricing_currency: self.pricing_currency,
            pricing_input_micros_per_million: self.pricing_input_micros_per_million,
            pricing_output_micros_per_million: self.pricing_output_micros_per_million,
            pricing_cache_read_micros_per_million: self.pricing_cache_read_micros_per_million,
            pricing_cache_write_micros_per_million: self.pricing_cache_write_micros_per_million,
            note: self.note,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LabelCount {
    pub label: TelemetryLabel,
    pub records: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenLabelTotals {
    pub label: TelemetryLabel,
    pub records: u64,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub uncached_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurrencyCostTotals {
    pub currency: String,
    pub measured_micros: u64,
    pub provider_reported_micros: u64,
    pub calculated_micros: u64,
    pub estimated_micros: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostEvidenceSummary {
    pub records: u64,
    pub token_label_records: Vec<LabelCount>,
    pub token_totals: Vec<TokenLabelTotals>,
    pub cost_label_records: Vec<LabelCount>,
    pub currency_totals: Vec<CurrencyCostTotals>,
    pub unknown_cost_records: u64,
}

fn validate_currency(currency: &str) -> Result<(), StorageError> {
    if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(StorageError::Quota("telemetry_pricing"));
    }
    Ok(())
}

fn validate_pricing(pricing: PricingSnapshotDraft<'_>) -> Result<(), StorageError> {
    if pricing.version.is_empty()
        || pricing.version.chars().count() > MAX_TELEMETRY_PRICING_VERSION_CHARS
        || !pricing
            .version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
    {
        return Err(StorageError::Quota("telemetry_pricing"));
    }
    validate_currency(pricing.currency)?;
    for rate in [
        pricing.rates.input_micros_per_million,
        pricing.rates.output_micros_per_million,
        pricing.rates.cache_read_micros_per_million,
        pricing.rates.cache_write_micros_per_million,
    ] {
        if rate > MAX_TELEMETRY_RATE_MICROS {
            return Err(StorageError::Quota("telemetry_pricing"));
        }
    }
    Ok(())
}

fn validate_telemetry_label(token_label: TelemetryLabel) -> Result<(), StorageError> {
    if token_label == TelemetryLabel::Calculated {
        return Err(StorageError::Quota("telemetry_label"));
    }
    Ok(())
}

fn validate_note(note: &str) -> Result<(), StorageError> {
    if note.is_empty()
        || note.chars().count() > MAX_TELEMETRY_NOTE_CHARS
        || note.chars().any(char::is_control)
    {
        return Err(StorageError::Quota("telemetry_note"));
    }
    Ok(())
}

fn label_index(label: TelemetryLabel) -> usize {
    TELEMETRY_LABEL_ORDER
        .iter()
        .position(|candidate| *candidate == label)
        .unwrap_or(TELEMETRY_LABEL_ORDER.len() - 1)
}

const PAYLOAD_KEYS: [&str; 16] = [
    "token_label",
    "input_tokens",
    "output_tokens",
    "reasoning_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "uncached_tokens",
    "cost_label",
    "cost_micros",
    "pricing_snapshot_version",
    "pricing_currency",
    "pricing_input_micros_per_million",
    "pricing_output_micros_per_million",
    "pricing_cache_read_micros_per_million",
    "pricing_cache_write_micros_per_million",
    "note",
];

pub(crate) fn parse_payload(payload_json: &str) -> Result<CostEvidencePayload, StorageError> {
    let value: serde_json::Value =
        serde_json::from_str(payload_json).map_err(|_| StorageError::Quota("telemetry_payload"))?;
    let object = value
        .as_object()
        .ok_or(StorageError::Quota("telemetry_payload"))?;
    if object.len() != PAYLOAD_KEYS.len()
        || !PAYLOAD_KEYS.iter().all(|key| object.contains_key(*key))
    {
        return Err(StorageError::Quota("telemetry_payload"));
    }
    let payload: CostEvidencePayload =
        serde_json::from_value(value).map_err(|_| StorageError::Quota("telemetry_payload"))?;
    if payload.token_label == TelemetryLabel::Calculated {
        return Err(StorageError::Quota("telemetry_payload"));
    }
    let tokens = TelemetryTokens {
        input_tokens: payload.input_tokens,
        output_tokens: payload.output_tokens,
        reasoning_tokens: payload.reasoning_tokens,
        cache_read_tokens: payload.cache_read_tokens,
        cache_write_tokens: payload.cache_write_tokens,
        uncached_tokens: payload.uncached_tokens,
    };
    if payload.token_label == TelemetryLabel::Unknown {
        if !tokens.is_empty() {
            return Err(StorageError::Quota("telemetry_payload"));
        }
    } else if tokens.is_empty() {
        return Err(StorageError::Quota("telemetry_payload"));
    }
    let derived =
        validate_telemetry_tokens(&tokens).map_err(|_| StorageError::Quota("telemetry_payload"))?;
    if derived != payload.uncached_tokens {
        return Err(StorageError::Quota("telemetry_payload"));
    }
    let pricing_none = payload.pricing_snapshot_version.is_none()
        && payload.pricing_currency.is_none()
        && payload.pricing_input_micros_per_million.is_none()
        && payload.pricing_output_micros_per_million.is_none()
        && payload.pricing_cache_read_micros_per_million.is_none()
        && payload.pricing_cache_write_micros_per_million.is_none();
    match payload.cost_label {
        TelemetryLabel::Unknown => {
            if payload.cost_micros.is_some() || !pricing_none {
                return Err(StorageError::Quota("telemetry_payload"));
            }
        }
        label => {
            let Some(cost) = payload.cost_micros else {
                return Err(StorageError::Quota("telemetry_payload"));
            };
            if cost > MAX_TELEMETRY_COST_MICROS {
                return Err(StorageError::Quota("telemetry_payload"));
            }
            if pricing_none {
                return Err(StorageError::Quota("telemetry_payload"));
            }
            let (Some(version), Some(currency), Some(input_rate), Some(output_rate)) = (
                payload.pricing_snapshot_version.as_deref(),
                payload.pricing_currency.as_deref(),
                payload.pricing_input_micros_per_million,
                payload.pricing_output_micros_per_million,
            ) else {
                return Err(StorageError::Quota("telemetry_payload"));
            };
            let (Some(cache_read_rate), Some(cache_write_rate)) = (
                payload.pricing_cache_read_micros_per_million,
                payload.pricing_cache_write_micros_per_million,
            ) else {
                return Err(StorageError::Quota("telemetry_payload"));
            };
            let rates = TelemetryPricingRates {
                input_micros_per_million: input_rate,
                output_micros_per_million: output_rate,
                cache_read_micros_per_million: cache_read_rate,
                cache_write_micros_per_million: cache_write_rate,
            };
            validate_pricing(PricingSnapshotDraft {
                version,
                currency,
                rates,
            })
            .map_err(|_| StorageError::Quota("telemetry_payload"))?;
            if label == TelemetryLabel::Calculated {
                let computed = calculate_telemetry_cost_micros(&tokens, derived, &rates)
                    .map_err(|_| StorageError::Quota("telemetry_payload"))?;
                if computed != cost {
                    return Err(StorageError::Quota("telemetry_payload"));
                }
            }
        }
    }
    if let Some(note) = &payload.note {
        validate_note(note).map_err(|_| StorageError::Quota("telemetry_payload"))?;
    }
    Ok(payload)
}

fn checked_add_total(total: &mut u64, value: u64) -> Result<(), StorageError> {
    *total = total
        .checked_add(value)
        .ok_or(StorageError::Quota("telemetry_overflow"))?;
    Ok(())
}

impl Database {
    /// Appends one validated `cost_evidence_recorded` event with the injected
    /// clock. Changes no task status, version, lease, approval, grant, budget
    /// or authority; a canary-shaped identity, pricing or note token fails
    /// closed with no event.
    pub fn record_cost_evidence(
        &mut self,
        draft: CostEvidenceDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CostEvidenceRecord, StorageError> {
        validate_token(
            "telemetry_identity",
            draft.project_id,
            MAX_QUOTA_TOKEN_CHARS,
        )?;
        validate_token("telemetry_identity", draft.task_id, MAX_QUOTA_TOKEN_CHARS)?;
        for identity in [draft.project_id, draft.task_id] {
            let value = serde_json::Value::String(identity.to_string());
            let redacted = redactor
                .redact(&value)
                .map_err(|_| StorageError::Quota("telemetry_redaction"))?;
            if redacted != value {
                return Err(StorageError::Quota("telemetry_redaction"));
            }
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // The raw clock, as for the neighbouring task events: a timestamp taken
        // from an ahead watermark would make the event stream non-monotonic for
        // the telemetry report. Evidence gates nothing, so it does not advance
        // the watermark either.
        let now = clock.now_unix_seconds();
        let task = load_task(&tx, draft.project_id, draft.task_id)?;

        validate_telemetry_label(draft.token_label)?;
        if draft.token_label == TelemetryLabel::Unknown {
            if !draft.tokens.is_empty() {
                return Err(StorageError::Quota("telemetry_tokens"));
            }
        } else if draft.tokens.is_empty() {
            return Err(StorageError::Quota("telemetry_tokens"));
        }
        let derived_uncached =
            validate_telemetry_tokens(&draft.tokens).map_err(StorageError::Quota)?;

        let mut pricing_fields: Option<(String, String, TelemetryPricingRates)> = None;
        if let Some(pricing) = draft.pricing {
            validate_pricing(pricing)?;
            pricing_fields = Some((
                pricing.version.to_string(),
                pricing.currency.to_string(),
                pricing.rates,
            ));
        }

        let stored_cost_micros = match draft.cost_label {
            TelemetryLabel::Unknown => {
                if draft.cost_micros.is_some() || pricing_fields.is_some() {
                    return Err(StorageError::Quota("telemetry_cost"));
                }
                None
            }
            TelemetryLabel::Calculated => {
                let Some((_, _, rates)) = &pricing_fields else {
                    return Err(StorageError::Quota("telemetry_cost"));
                };
                let computed =
                    calculate_telemetry_cost_micros(&draft.tokens, derived_uncached, rates)
                        .map_err(StorageError::Quota)?;
                if let Some(supplied) = draft.cost_micros
                    && supplied != computed
                {
                    return Err(StorageError::Quota("telemetry_cost"));
                }
                Some(computed)
            }
            TelemetryLabel::Measured
            | TelemetryLabel::ProviderReported
            | TelemetryLabel::Estimated => {
                if pricing_fields.is_none() {
                    return Err(StorageError::Quota("telemetry_cost"));
                }
                let Some(cost) = draft.cost_micros else {
                    return Err(StorageError::Quota("telemetry_cost"));
                };
                if cost > MAX_TELEMETRY_COST_MICROS {
                    return Err(StorageError::Quota("telemetry_cost"));
                }
                Some(cost)
            }
        };

        let note = match draft.note {
            Some(note) => {
                validate_note(note)?;
                Some(note.to_string())
            }
            None => None,
        };

        let stored_tokens = TelemetryTokens {
            uncached_tokens: derived_uncached,
            ..draft.tokens
        };
        let (version, currency, rates) = match pricing_fields {
            Some((version, currency, rates)) => (Some(version), Some(currency), Some(rates)),
            None => (None, None, None),
        };
        let payload = CostEvidencePayload {
            token_label: draft.token_label,
            input_tokens: stored_tokens.input_tokens,
            output_tokens: stored_tokens.output_tokens,
            reasoning_tokens: stored_tokens.reasoning_tokens,
            cache_read_tokens: stored_tokens.cache_read_tokens,
            cache_write_tokens: stored_tokens.cache_write_tokens,
            uncached_tokens: stored_tokens.uncached_tokens,
            cost_label: draft.cost_label,
            cost_micros: stored_cost_micros,
            pricing_snapshot_version: version,
            pricing_currency: currency,
            pricing_input_micros_per_million: rates.map(|r| r.input_micros_per_million),
            pricing_output_micros_per_million: rates.map(|r| r.output_micros_per_million),
            pricing_cache_read_micros_per_million: rates.map(|r| r.cache_read_micros_per_million),
            pricing_cache_write_micros_per_million: rates.map(|r| r.cache_write_micros_per_million),
            note,
        };
        let value = serde_json::to_value(&payload)?;
        let redacted = redactor
            .redact(&value)
            .map_err(|_| StorageError::Quota("telemetry_redaction"))?;
        if redacted != value {
            return Err(StorageError::Quota("telemetry_redaction"));
        }
        let payload_json = serde_json::to_string(&payload)?;
        let envelope = insert_event_row_tx(
            &tx,
            draft.project_id,
            draft.task_id,
            EventType::CostEvidenceRecorded,
            value,
            &payload_json,
            task.version,
            now,
        )?;
        tx.commit()?;
        Ok(payload.into_record(
            envelope.seq,
            envelope.project_id,
            envelope.task_id,
            envelope.state_version,
            envelope.created_at,
        ))
    }

    /// Deterministic bounded project-scoped listing page ordered by event seq.
    pub fn list_cost_evidence(
        &self,
        project_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<CostEvidenceRecord>, StorageError> {
        validate_token("telemetry_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
        if limit == 0 || limit > MAX_TELEMETRY_PAGE || after_seq < 0 {
            return Err(StorageError::Quota("telemetry_limit"));
        }
        let mut stmt = self.conn.prepare(
            "SELECT seq, project_id, task_id, state_version, created_at, payload_json
             FROM events
             WHERE project_id = ?1 AND type = ?2 AND seq > ?3
             ORDER BY seq ASC
             LIMIT ?4",
        )?;
        let rows = stmt.query_map(
            params![
                project_id,
                EventType::CostEvidenceRecorded.as_str(),
                after_seq,
                i64::from(limit)
            ],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, String>(5)?,
                ))
            },
        )?;
        let mut records = Vec::new();
        for row in rows {
            let (seq, project, task, state_version, created_at, payload_json) = row?;
            let payload = parse_payload(&payload_json)?;
            let state_version = u32::try_from(state_version)
                .map_err(|_| StorageError::Quota("telemetry_payload"))?;
            records.push(payload.into_record(seq, project, task, state_version, created_at));
        }
        Ok(records)
    }

    /// Deterministic all-history project-scoped aggregation without the listing
    /// cap. Unknown values are counted but never summed or rendered as zero;
    /// checked totals fail closed with `telemetry_overflow`.
    pub fn cost_evidence_summary(
        &self,
        project_id: &str,
    ) -> Result<CostEvidenceSummary, StorageError> {
        validate_token("telemetry_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
        let mut stmt = self.conn.prepare(
            "SELECT payload_json FROM events
             WHERE project_id = ?1 AND type = ?2
             ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map(
            params![project_id, EventType::CostEvidenceRecorded.as_str()],
            |row| row.get::<_, String>(0),
        )?;

        let mut records: u64 = 0;
        let mut token_counts = [0u64; 5];
        let mut cost_counts = [0u64; 5];
        let mut token_totals: Vec<TokenLabelTotals> = TELEMETRY_LABEL_ORDER
            .iter()
            .map(|label| TokenLabelTotals {
                label: *label,
                records: 0,
                input_tokens: None,
                output_tokens: None,
                reasoning_tokens: None,
                cache_read_tokens: None,
                cache_write_tokens: None,
                uncached_tokens: None,
            })
            .collect();
        let mut currency_totals: BTreeMap<String, CurrencyCostTotals> = BTreeMap::new();
        let mut unknown_cost_records: u64 = 0;

        let add = |target: &mut Option<u64>, value: Option<u64>| -> Result<(), StorageError> {
            if let Some(value) = value {
                *target = Some(match *target {
                    Some(current) => current
                        .checked_add(value)
                        .ok_or(StorageError::Quota("telemetry_overflow"))?,
                    None => value,
                });
            }
            Ok(())
        };

        for row in rows {
            let payload_json = row?;
            let payload = parse_payload(&payload_json)?;
            records = records
                .checked_add(1)
                .ok_or(StorageError::Quota("telemetry_overflow"))?;
            let token_index = label_index(payload.token_label);
            token_counts[token_index] = token_counts[token_index]
                .checked_add(1)
                .ok_or(StorageError::Quota("telemetry_overflow"))?;
            let totals = &mut token_totals[token_index];
            totals.records = totals
                .records
                .checked_add(1)
                .ok_or(StorageError::Quota("telemetry_overflow"))?;
            add(&mut totals.input_tokens, payload.input_tokens)?;
            add(&mut totals.output_tokens, payload.output_tokens)?;
            add(&mut totals.reasoning_tokens, payload.reasoning_tokens)?;
            add(&mut totals.cache_read_tokens, payload.cache_read_tokens)?;
            add(&mut totals.cache_write_tokens, payload.cache_write_tokens)?;
            add(&mut totals.uncached_tokens, payload.uncached_tokens)?;

            let cost_index = label_index(payload.cost_label);
            cost_counts[cost_index] = cost_counts[cost_index]
                .checked_add(1)
                .ok_or(StorageError::Quota("telemetry_overflow"))?;

            match payload.cost_label {
                TelemetryLabel::Unknown => {
                    unknown_cost_records = unknown_cost_records
                        .checked_add(1)
                        .ok_or(StorageError::Quota("telemetry_overflow"))?;
                }
                label => {
                    let currency = payload
                        .pricing_currency
                        .ok_or(StorageError::Quota("telemetry_payload"))?;
                    let cost = payload
                        .cost_micros
                        .ok_or(StorageError::Quota("telemetry_payload"))?;
                    let entry = currency_totals.entry(currency.clone()).or_insert_with(|| {
                        CurrencyCostTotals {
                            currency,
                            measured_micros: 0,
                            provider_reported_micros: 0,
                            calculated_micros: 0,
                            estimated_micros: 0,
                        }
                    });
                    let target = match label {
                        TelemetryLabel::Measured => &mut entry.measured_micros,
                        TelemetryLabel::ProviderReported => &mut entry.provider_reported_micros,
                        TelemetryLabel::Calculated => &mut entry.calculated_micros,
                        TelemetryLabel::Estimated => &mut entry.estimated_micros,
                        TelemetryLabel::Unknown => unreachable!("handled above"),
                    };
                    checked_add_total(target, cost)?;
                }
            }
        }

        Ok(CostEvidenceSummary {
            records,
            token_label_records: TELEMETRY_LABEL_ORDER
                .iter()
                .enumerate()
                .map(|(index, label)| LabelCount {
                    label: *label,
                    records: token_counts[index],
                })
                .collect(),
            token_totals,
            cost_label_records: TELEMETRY_LABEL_ORDER
                .iter()
                .enumerate()
                .map(|(index, label)| LabelCount {
                    label: *label,
                    records: cost_counts[index],
                })
                .collect(),
            currency_totals: currency_totals.into_values().collect(),
            unknown_cost_records,
        })
    }
}

#[cfg(test)]
mod tests {
    use impkeeper_core::quota::MAX_TELEMETRY_TOKEN_COUNT;
    use serde_json::json;

    use super::*;

    fn unknown_payload() -> serde_json::Value {
        json!({
            "token_label": "unknown",
            "input_tokens": null,
            "output_tokens": null,
            "reasoning_tokens": null,
            "cache_read_tokens": null,
            "cache_write_tokens": null,
            "uncached_tokens": null,
            "cost_label": "unknown",
            "cost_micros": null,
            "pricing_snapshot_version": null,
            "pricing_currency": null,
            "pricing_input_micros_per_million": null,
            "pricing_output_micros_per_million": null,
            "pricing_cache_read_micros_per_million": null,
            "pricing_cache_write_micros_per_million": null,
            "note": null
        })
    }

    fn known_payload() -> serde_json::Value {
        json!({
            "token_label": "provider_reported",
            "input_tokens": 1000,
            "output_tokens": 10,
            "reasoning_tokens": 5,
            "cache_read_tokens": 200,
            "cache_write_tokens": 0,
            "uncached_tokens": 800,
            "cost_label": "provider_reported",
            "cost_micros": 7,
            "pricing_snapshot_version": "pricing-1",
            "pricing_currency": "EUR",
            "pricing_input_micros_per_million": 1,
            "pricing_output_micros_per_million": 1,
            "pricing_cache_read_micros_per_million": 1,
            "pricing_cache_write_micros_per_million": 1,
            "note": null
        })
    }

    fn parse_value(value: &serde_json::Value) -> Result<CostEvidencePayload, StorageError> {
        parse_payload(&value.to_string())
    }

    #[test]
    fn checked_totals_fail_closed_on_overflow() {
        let mut total = u64::MAX;
        assert!(matches!(
            checked_add_total(&mut total, 1),
            Err(StorageError::Quota("telemetry_overflow"))
        ));
        assert_eq!(total, u64::MAX);
        checked_add_total(&mut total, 0).expect("zero addition");
    }

    #[test]
    fn payload_parse_rejects_missing_extra_and_inconsistent_records() {
        parse_value(&unknown_payload()).expect("valid unknown payload");
        parse_value(&known_payload()).expect("valid known payload");

        let mut unknown_with_tokens = unknown_payload();
        unknown_with_tokens["input_tokens"] = json!(1);
        assert!(matches!(
            parse_value(&unknown_with_tokens),
            Err(StorageError::Quota("telemetry_payload"))
        ));
        let mut unknown_with_cost = unknown_payload();
        unknown_with_cost["cost_micros"] = json!(1);
        assert!(matches!(
            parse_value(&unknown_with_cost),
            Err(StorageError::Quota("telemetry_payload"))
        ));
        let mut extra_field = unknown_payload();
        extra_field["prompt"] = json!("x");
        assert!(matches!(
            parse_value(&extra_field),
            Err(StorageError::Quota("telemetry_payload"))
        ));
        let mut missing_field = unknown_payload();
        missing_field
            .as_object_mut()
            .expect("object")
            .remove("note");
        assert!(matches!(
            parse_value(&missing_field),
            Err(StorageError::Quota("telemetry_payload"))
        ));
        let mut tokens_out_of_bounds = known_payload();
        tokens_out_of_bounds["input_tokens"] = json!(MAX_TELEMETRY_TOKEN_COUNT + 1);
        assert!(matches!(
            parse_value(&tokens_out_of_bounds),
            Err(StorageError::Quota("telemetry_payload"))
        ));
        let mut bad_cache = known_payload();
        bad_cache["cache_read_tokens"] = json!(1001);
        assert!(matches!(
            parse_value(&bad_cache),
            Err(StorageError::Quota("telemetry_payload"))
        ));
        let mut bad_reasoning = known_payload();
        bad_reasoning["reasoning_tokens"] = json!(11);
        assert!(matches!(
            parse_value(&bad_reasoning),
            Err(StorageError::Quota("telemetry_payload"))
        ));
        let mut bad_uncached = known_payload();
        bad_uncached["uncached_tokens"] = json!(799);
        assert!(matches!(
            parse_value(&bad_uncached),
            Err(StorageError::Quota("telemetry_payload"))
        ));
        let mut bad_currency = known_payload();
        bad_currency["pricing_currency"] = json!("eur");
        assert!(matches!(
            parse_value(&bad_currency),
            Err(StorageError::Quota("telemetry_payload"))
        ));
        let mut bad_rate = known_payload();
        bad_rate["pricing_input_micros_per_million"] = json!(MAX_TELEMETRY_RATE_MICROS + 1);
        assert!(matches!(
            parse_value(&bad_rate),
            Err(StorageError::Quota("telemetry_payload"))
        ));
        let mut bad_cost_bound = known_payload();
        bad_cost_bound["cost_micros"] = json!(MAX_TELEMETRY_COST_MICROS + 1);
        assert!(matches!(
            parse_value(&bad_cost_bound),
            Err(StorageError::Quota("telemetry_payload"))
        ));
        let mut bad_note = unknown_payload();
        bad_note["note"] = json!("");
        assert!(matches!(
            parse_value(&bad_note),
            Err(StorageError::Quota("telemetry_payload"))
        ));
        let mut calculated = known_payload();
        calculated["cost_label"] = json!("calculated");
        calculated["cost_micros"] = json!(7);
        assert!(matches!(
            parse_value(&calculated),
            Err(StorageError::Quota("telemetry_payload"))
        ));
        // 800 * 1 + 10 * 1 + 200 * 1 + 0 * 1 = 1010 micros per million units.
        calculated["cost_micros"] = json!(1);
        parse_value(&calculated).expect("consistent calculated payload");
    }
}
