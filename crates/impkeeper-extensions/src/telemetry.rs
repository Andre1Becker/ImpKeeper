//! WP10 extension telemetry data contract: explicit, redacted, default-off
//! measurement records with fixed kinds, outcomes and measurement labels.
//!
//! Records carry counts, labels and flags only, never bodies, prompts, raw
//! output or secrets; body collection and external requests are checked to be
//! zero. No background collection, exporter or provider call exists here.

use crate::manifest::{SemVer, is_extension_id, is_host_token};
use crate::{ExtensionError, rule};

pub const EXTENSION_TELEMETRY_KIND_ORDER: [&str; 13] = [
    "install",
    "review",
    "activation",
    "load",
    "catalog",
    "exposure",
    "worker",
    "mcp",
    "hook",
    "workflow",
    "lockfile",
    "registry",
    "dev_validation",
];

pub const EXTENSION_TELEMETRY_OUTCOME_ORDER: [&str; 7] = [
    "ok",
    "refused",
    "denied",
    "timeout",
    "cancelled",
    "failed",
    "waiting",
];

pub const EXTENSION_TELEMETRY_LABEL_ORDER: [&str; 3] = ["measured", "calculated", "estimated"];

pub const MAX_EXTENSION_TELEMETRY_TASK_CHARS: usize = 64;
pub const MAX_EXTENSION_TELEMETRY_PROJECT_CHARS: usize = 64;
pub const MAX_EXTENSION_TELEMETRY_ITEM_COUNT: u32 = 1_000_000;
pub const MAX_EXTENSION_TELEMETRY_CONTEXT_TOKENS: u32 = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtensionTelemetryDraft<'a> {
    pub project_id: &'a str,
    pub task_id: Option<&'a str>,
    pub kind: &'a str,
    pub outcome: &'a str,
    pub extension_id: Option<&'a str>,
    pub version: Option<&'a str>,
    pub item_count: u32,
    pub estimated_context_tokens: u32,
    pub label: &'a str,
    pub body_collected: bool,
    pub external_requests_issued: u32,
}

/// Validates a telemetry draft fail-closed; the first violation wins with a
/// fixed `extension_telemetry_*` label.
pub fn validate_extension_telemetry_draft(
    draft: &ExtensionTelemetryDraft<'_>,
) -> Result<(), ExtensionError> {
    if !is_host_token(draft.project_id, MAX_EXTENSION_TELEMETRY_PROJECT_CHARS)
        || draft.project_id == "global"
    {
        return Err(rule("extension_telemetry_input"));
    }
    if let Some(task_id) = draft.task_id
        && !is_host_token(task_id, MAX_EXTENSION_TELEMETRY_TASK_CHARS)
    {
        return Err(rule("extension_telemetry_input"));
    }
    if !EXTENSION_TELEMETRY_KIND_ORDER.contains(&draft.kind) {
        return Err(rule("extension_telemetry_kind"));
    }
    if !EXTENSION_TELEMETRY_OUTCOME_ORDER.contains(&draft.outcome) {
        return Err(rule("extension_telemetry_outcome"));
    }
    match (draft.extension_id, draft.version) {
        (None, None) => {}
        (Some(extension_id), Some(version)) => {
            if !is_extension_id(extension_id) {
                return Err(rule("extension_telemetry_identity"));
            }
            match SemVer::parse(version) {
                Ok(parsed) if parsed.to_string() == version => {}
                _ => return Err(rule("extension_telemetry_identity")),
            }
        }
        _ => return Err(rule("extension_telemetry_identity")),
    }
    if draft.item_count > MAX_EXTENSION_TELEMETRY_ITEM_COUNT
        || draft.estimated_context_tokens > MAX_EXTENSION_TELEMETRY_CONTEXT_TOKENS
    {
        return Err(rule("extension_telemetry_limit"));
    }
    if !EXTENSION_TELEMETRY_LABEL_ORDER.contains(&draft.label) {
        return Err(rule("extension_telemetry_label"));
    }
    if draft.body_collected {
        return Err(rule("extension_telemetry_body"));
    }
    if draft.external_requests_issued != 0 {
        return Err(rule("extension_telemetry_external"));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionTelemetrySummary {
    pub observation_count: u64,
    pub item_count_total: u64,
    pub estimated_context_tokens_total: u64,
    /// Fixed-order counts for every telemetry kind.
    pub kind_counts: Vec<(String, u64)>,
    /// Fixed-order counts for every telemetry outcome.
    pub outcome_counts: Vec<(String, u64)>,
    /// Fixed-order counts for every measurement label.
    pub label_counts: Vec<(String, u64)>,
}

impl ExtensionTelemetrySummary {
    pub fn empty() -> Self {
        Self {
            observation_count: 0,
            item_count_total: 0,
            estimated_context_tokens_total: 0,
            kind_counts: EXTENSION_TELEMETRY_KIND_ORDER
                .iter()
                .map(|kind| (kind.to_string(), 0))
                .collect(),
            outcome_counts: EXTENSION_TELEMETRY_OUTCOME_ORDER
                .iter()
                .map(|outcome| (outcome.to_string(), 0))
                .collect(),
            label_counts: EXTENSION_TELEMETRY_LABEL_ORDER
                .iter()
                .map(|label| (label.to_string(), 0))
                .collect(),
        }
    }

    fn find_index(counts: &[(String, u64)], name: &str) -> Result<usize, ExtensionError> {
        counts
            .iter()
            .position(|(label, _)| label == name)
            .ok_or_else(|| rule("extension_telemetry_payload"))
    }

    pub fn add_row(
        &mut self,
        kind: &str,
        outcome: &str,
        label: &str,
        item_count: u64,
        estimated_context_tokens: u64,
    ) -> Result<(), ExtensionError> {
        let kind_index = Self::find_index(&self.kind_counts, kind)?;
        let outcome_index = Self::find_index(&self.outcome_counts, outcome)?;
        let label_index = Self::find_index(&self.label_counts, label)?;
        let observation_count = self
            .observation_count
            .checked_add(1)
            .ok_or_else(|| rule("extension_telemetry_overflow"))?;
        let item_count_total = self
            .item_count_total
            .checked_add(item_count)
            .ok_or_else(|| rule("extension_telemetry_overflow"))?;
        let tokens_total = self
            .estimated_context_tokens_total
            .checked_add(estimated_context_tokens)
            .ok_or_else(|| rule("extension_telemetry_overflow"))?;
        let kind_count = self.kind_counts[kind_index]
            .1
            .checked_add(1)
            .ok_or_else(|| rule("extension_telemetry_overflow"))?;
        let outcome_count = self.outcome_counts[outcome_index]
            .1
            .checked_add(1)
            .ok_or_else(|| rule("extension_telemetry_overflow"))?;
        let label_count = self.label_counts[label_index]
            .1
            .checked_add(1)
            .ok_or_else(|| rule("extension_telemetry_overflow"))?;
        self.observation_count = observation_count;
        self.item_count_total = item_count_total;
        self.estimated_context_tokens_total = tokens_total;
        self.kind_counts[kind_index].1 = kind_count;
        self.outcome_counts[outcome_index].1 = outcome_count;
        self.label_counts[label_index].1 = label_count;
        Ok(())
    }
}

/// Fixed default-off telemetry boundary probe for WP10.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionTelemetryStatus {
    pub default_enabled: bool,
    pub collects_bodies: bool,
    pub stores_raw_output: bool,
    pub background_collection: bool,
    pub external_requests_issued: u32,
    pub kinds: &'static [&'static str],
    pub outcomes: &'static [&'static str],
    pub measurement_labels: &'static [&'static str],
}

pub fn extension_telemetry_status() -> ExtensionTelemetryStatus {
    ExtensionTelemetryStatus {
        default_enabled: false,
        collects_bodies: false,
        stores_raw_output: false,
        background_collection: false,
        external_requests_issued: 0,
        kinds: &EXTENSION_TELEMETRY_KIND_ORDER,
        outcomes: &EXTENSION_TELEMETRY_OUTCOME_ORDER,
        measurement_labels: &EXTENSION_TELEMETRY_LABEL_ORDER,
    }
}
