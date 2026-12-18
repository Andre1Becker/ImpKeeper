//! WP08 slice 4: retention evaluation, export eligibility, aggregate counting
//! and boundary consent rules. Pure and deterministic: no clock read, no
//! sleep, no provider, model, embedding, vector or network call.

use serde::{Deserialize, Serialize};

use crate::KnowledgeError;
use crate::model::{
    KNOWLEDGE_LAYER_ORDER, KnowledgeLayer, KnowledgeRecord, RetentionClass, Sensitivity,
    VerificationStatus,
};

pub const MIN_RETENTION_TTL_SECONDS: u32 = 1;
pub const MAX_RETENTION_TTL_SECONDS: u32 = 31_536_000;
pub const MIN_AGGREGATE_GROUP_SIZE: u32 = 1;
pub const MAX_AGGREGATE_GROUP_SIZE: u32 = 32;
pub const MAX_AGGREGATE_PROJECTS: usize = 32;

pub const RETENTION_EXPIRY_ORDER: [&str; 4] = [
    "explicit_expiry",
    "retention_session_expired",
    "retention_task_expired",
    "retention_project_expired",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetentionPolicy {
    pub session_ttl_seconds: u32,
    pub task_ttl_seconds: u32,
    pub project_ttl_seconds: u32,
}

impl RetentionPolicy {
    /// Every TTL is a positive number of seconds bounded to one year.
    pub fn validate(&self) -> Result<(), KnowledgeError> {
        let valid =
            |ttl: u32| (MIN_RETENTION_TTL_SECONDS..=MAX_RETENTION_TTL_SECONDS).contains(&ttl);
        if valid(self.session_ttl_seconds)
            && valid(self.task_ttl_seconds)
            && valid(self.project_ttl_seconds)
        {
            Ok(())
        } else {
            Err(KnowledgeError::Rule("knowledge_input"))
        }
    }
}

/// Deterministic retention expiry for one record at `now`. Precedence: an
/// explicit `expires_at <= now` wins as `explicit_expiry`; otherwise the
/// stored policy TTL for the record's retention class applies from
/// `created_at` (`session`, `task`, `project`). `persistent` records never
/// expire through retention TTLs, and without a policy only explicit expiry
/// applies.
pub fn retention_expiry(
    record: &KnowledgeRecord,
    policy: Option<&RetentionPolicy>,
    now: i64,
) -> Option<&'static str> {
    if let Some(expires_at) = record.expires_at
        && expires_at <= now
    {
        return Some("explicit_expiry");
    }
    let policy = policy?;
    let (ttl, label) = match record.retention {
        RetentionClass::Session => (policy.session_ttl_seconds, "retention_session_expired"),
        RetentionClass::Task => (policy.task_ttl_seconds, "retention_task_expired"),
        RetentionClass::Project => (policy.project_ttl_seconds, "retention_project_expired"),
        RetentionClass::Persistent => return None,
    };
    if record.created_at.saturating_add(i64::from(ttl)) <= now {
        Some(label)
    } else {
        None
    }
}

/// Deterministic export eligibility for one record of a project-scoped export
/// at `now`. Precedence: misplaced/quarantined rows, explicit expiry at the
/// clock, `restricted` sensitivity, `sensitive` without explicit opt-in, then
/// `included`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ExportDecision {
    Included,
    ExcludedQuarantined,
    ExcludedExpired,
    ExcludedSensitive,
    ExcludedRestricted,
}

impl ExportDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Included => "included",
            Self::ExcludedQuarantined => "excluded_quarantined",
            Self::ExcludedExpired => "excluded_expired",
            Self::ExcludedSensitive => "excluded_sensitive",
            Self::ExcludedRestricted => "excluded_restricted",
        }
    }
}

pub fn export_decision(
    record: &KnowledgeRecord,
    project_id: &str,
    authorized_sensitive: bool,
    now: i64,
) -> ExportDecision {
    let misplaced_global = record.layer == KnowledgeLayer::GlobalMemory
        && (record.project_id != "global" || record.scope_id != "global");
    if record.project_id != project_id || misplaced_global {
        return ExportDecision::ExcludedQuarantined;
    }
    if let Some(expires_at) = record.expires_at
        && expires_at <= now
    {
        return ExportDecision::ExcludedExpired;
    }
    if record.sensitivity == Sensitivity::Restricted {
        return ExportDecision::ExcludedRestricted;
    }
    if record.sensitivity == Sensitivity::Sensitive && !authorized_sensitive {
        return ExportDecision::ExcludedSensitive;
    }
    ExportDecision::Included
}

/// A project's data may be shared with the analytics/aggregation boundary only
/// when it has opted in and is not opted out. Absent settings default to both
/// false, so one-sided consent never enables sharing.
pub fn analytics_sharing_enabled(opted_out: bool, analytics_consent: bool) -> bool {
    analytics_consent && !opted_out
}

/// Export-eligible aggregate counts for one contributing project: never any
/// record content, identifier, path or source, only per-layer and verification
/// totals in fixed order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AggregateCounts {
    pub total_records: u64,
    pub by_layer: [u64; 6],
    pub verified_records: u64,
    pub unverified_records: u64,
    pub stale_records: u64,
    pub contradicted_records: u64,
}

impl AggregateCounts {
    pub fn add(&mut self, other: &AggregateCounts) {
        self.total_records = self.total_records.saturating_add(other.total_records);
        for (slot, value) in self.by_layer.iter_mut().zip(other.by_layer) {
            *slot = slot.saturating_add(value);
        }
        self.verified_records = self.verified_records.saturating_add(other.verified_records);
        self.unverified_records = self
            .unverified_records
            .saturating_add(other.unverified_records);
        self.stale_records = self.stale_records.saturating_add(other.stale_records);
        self.contradicted_records = self
            .contradicted_records
            .saturating_add(other.contradicted_records);
    }

    pub fn is_zero(&self) -> bool {
        self.total_records == 0
            && self.by_layer.iter().all(|count| *count == 0)
            && self.verified_records == 0
            && self.unverified_records == 0
            && self.stale_records == 0
            && self.contradicted_records == 0
    }
}

fn layer_index(layer: KnowledgeLayer) -> usize {
    KNOWLEDGE_LAYER_ORDER
        .iter()
        .position(|candidate| *candidate == layer)
        .unwrap_or(0)
}

/// Counts export-eligible records of one contributing project with the same
/// eligibility rules as a project export without sensitive opt-in
/// (`authorized_sensitive = false`).
pub fn count_aggregate_records(
    records: &[KnowledgeRecord],
    project_id: &str,
    now: i64,
) -> AggregateCounts {
    let mut counts = AggregateCounts::default();
    for record in records {
        if export_decision(record, project_id, false, now) != ExportDecision::Included {
            continue;
        }
        counts.total_records = counts.total_records.saturating_add(1);
        counts.by_layer[layer_index(record.layer)] =
            counts.by_layer[layer_index(record.layer)].saturating_add(1);
        match record.verification {
            VerificationStatus::Verified => {
                counts.verified_records = counts.verified_records.saturating_add(1);
            }
            VerificationStatus::Unverified => {
                counts.unverified_records = counts.unverified_records.saturating_add(1);
            }
            VerificationStatus::Stale => {
                counts.stale_records = counts.stale_records.saturating_add(1);
            }
            VerificationStatus::Contradicted => {
                counts.contradicted_records = counts.contradicted_records.saturating_add(1);
            }
        }
    }
    counts
}
